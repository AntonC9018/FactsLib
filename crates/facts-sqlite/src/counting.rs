//! Works out which version of a fact counts, on every read.

use std::collections::{HashMap, HashSet};

use facts_core::{DatabaseError, KindId, Rule, RuleId, Schema};

use crate::error::{damaged, internal, refused};
use crate::schema_sql::{compared_columns, kind_facts_table, kind_versions_table};

/// More than real pipelines need. SQLite refuses a chain of 18, because the expression is too deep.
const MAX_PARTS: usize = 15;

fn outputs(rule: &Rule, kind: KindId) -> bool {
    rule.outputs.iter().any(|output| output.kind == kind)
}

/// Whether jobs output `kind`. Otherwise the host records it.
pub(crate) fn is_derived(schema: &Schema, kind: KindId) -> bool {
    schema.rules().iter().any(|rule| outputs(rule, kind))
}

/// Checks that `maker`, the rule that output a fact, outputs `kind`. [`place`] only knows such
/// rules, so it would take the outputs of any other rule for current.
pub(crate) fn check_maker(
    schema: &Schema,
    kind: KindId,
    fact_id: i64,
    maker: RuleId,
) -> Result<(), DatabaseError> {
    if schema.rule(maker).is_some_and(|rule| outputs(rule, kind)) {
        return Ok(());
    }
    Err(damaged(format!(
        "fact {fact_id} was output by rule {}, which does not output its kind",
        maker.0
    )))
}

/// Which version of a fact to join as `v` to the fact `f`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Joined {
    /// The one that counts.
    Counted,
    /// The one that counts among those of jobs.
    OfJobs,
    /// The one that the host recorded or the user entered.
    ByHand,
}

/// Returns the condition on which `v` is joined to `f`. The version that counts is worked out here, as
/// [`facts_core::Database`] describes.
pub(crate) fn join_condition(
    schema: &Schema,
    kind: KindId,
    joined: Joined,
) -> Result<String, DatabaseError> {
    if !is_derived(schema, kind) {
        return Ok("v.fact_id = f.fact_id AND v.is_current = 1".to_owned());
    }
    if joined == Joined::ByHand {
        return Ok(is_by_hand("v"));
    }
    let holder = format!(
        "(SELECT version_id FROM ({} LIMIT 1))",
        candidates(schema, kind, "f.fact_id")?
    );
    Ok(match joined {
        Joined::OfJobs => format!("v.version_id = {holder}"),
        Joined::Counted | Joined::ByHand => format!(
            "v.version_id = IFNULL((SELECT h.version_id FROM {} h WHERE {}), {holder})",
            kind_versions_table(kind),
            is_by_hand("h")
        ),
    })
}

/// Returns the condition on which `version` is what the user entered for the fact `f`, if `f` is
/// derived.
pub(crate) fn is_by_hand(version: &str) -> String {
    // Without the plus, SQLite reads all manual entries of the kind to find that of one fact.
    format!(
        "{version}.fact_id = f.fact_id AND {version}.is_current = 1
             AND +{version}.made_by_rule IS NULL"
    )
}

/// Returns a condition that a fact `f` meets if it is current. `v` must be [`Joined::Counted`]. A fact
/// without any version meets it too, so that reading it reports damage.
pub(crate) fn is_current(schema: &Schema, kind: KindId) -> String {
    let is_lost = is_lost(schema, kind);
    format!("((v.version_id IS NOT NULL AND v.retracted IS NOT 1) OR ({is_lost}))")
}

/// Returns a condition that a fact `f` meets if damage left it without a version. `v` must be
/// [`Joined::Counted`].
pub(crate) fn is_lost(schema: &Schema, kind: KindId) -> String {
    if is_derived(schema, kind) {
        // A fact can have no output and only a withdrawn manual entry.
        format!(
            "v.version_id IS NULL AND NOT EXISTS (
                 SELECT 1 FROM {} WHERE fact_id = f.fact_id
                     AND (is_current = 1 OR made_by_rule IS NULL)
             )",
            kind_versions_table(kind)
        )
    } else {
        "v.version_id IS NULL".to_owned()
    }
}

/// Returns a query of the live versions that jobs output of a fact, in the order in which they count,
/// with their jobs. `fact` is an expression for the id of the fact.
pub(crate) fn candidates(
    schema: &Schema,
    kind: KindId,
    fact: &str,
) -> Result<String, DatabaseError> {
    let mut order = vec!["place".to_owned(), "made_by_rule".to_owned()];
    for (anchor, rules) in rules_by_anchor(schema, kind) {
        let anchor_kind = schema
            .kind(anchor)
            .ok_or_else(|| internal(format!("unknown kind id: {}", anchor.0)))?;
        for (column, _, _) in compared_columns(anchor_kind.key_properties())? {
            order.push(format!(
                "CASE WHEN made_by_rule IN ({rules}) THEN (
                     SELECT {column} FROM {} WHERE fact_id = made_by_anchor_id
                 ) END",
                kind_facts_table(anchor)
            ));
        }
    }
    Ok(format!(
        "SELECT version_id, made_by_rule, made_by_anchor_id FROM (
              SELECT c.version_id, c.made_by_rule, c.made_by_anchor_id, {} AS place
              FROM {} c
              WHERE c.fact_id = {fact} AND c.is_current = 1
                  AND c.made_by_rule IS NOT NULL AND c.retracted IS NOT 1
          )
          WHERE place IS NOT NULL
          ORDER BY {}",
        place(schema, kind, "c"),
        kind_versions_table(kind),
        order.join(", ")
    ))
}

/// The rules that output `kind`, in a list for SQL, by the kind of their anchors. A rule without an
/// anchor is left out, because its job always exists.
fn rules_by_anchor(schema: &Schema, kind: KindId) -> Vec<(KindId, String)> {
    let mut lists: Vec<(KindId, Vec<String>)> = Vec::new();
    for (rule_id, rule) in schema.rules_with_ids() {
        if let Some((_, anchor)) = rule.anchor().filter(|_| outputs(rule, kind)) {
            let id = rule_id.0.to_string();
            match lists.iter_mut().find(|(other, _)| *other == anchor.kind) {
                Some((_, list)) => list.push(id),
                None => lists.push((anchor.kind, vec![id])),
            }
        }
    }
    lists
        .into_iter()
        .map(|(anchor, list)| (anchor, list.join(", ")))
        .collect()
}

/// Returns the place of a version of `kind` in the table `version`, which is current and not retracted.
/// It is NULL if the job that output it is orphaned.
///
/// It follows the anchors up to an input fact. If the way there is damaged, the version still has a
/// place, so that nothing disappears because of damage.
fn place(schema: &Schema, kind: KindId, version: &str) -> String {
    let anchors = rules_by_anchor(schema, kind);
    if anchors.is_empty() {
        return format!("{version}.joined");
    }
    // Rules with the same anchor kind share a case.
    let cases: Vec<String> = anchors
        .into_iter()
        .map(|(anchor, rules)| {
            format!(
                " WHEN {version}.made_by_rule IN ({rules}) THEN max({version}.joined, {})",
                place_of_anchor(schema, anchor, version)
            )
        })
        .collect();
    format!("CASE{} ELSE {version}.joined END", cases.concat())
}

/// Returns the place of the anchor fact, which is of `kind`, of the job that output `version`. It is
/// NULL if the fact is not current.
fn place_of_anchor(schema: &Schema, kind: KindId, version: &str) -> String {
    // The name is longer than the one it is made from, so that it never hides one further out.
    let above = format!("{version}_a");
    let table = kind_versions_table(kind);
    let case = if is_derived(schema, kind) {
        // Without a current version, the fact is gone if its manual entry was withdrawn. Otherwise it
        // is damaged.
        format!(
            "WHEN COUNT(*) = 0 THEN CASE WHEN NOT EXISTS (
                 SELECT 1 FROM {table}
                 WHERE fact_id = {version}.made_by_anchor_id AND +made_by_rule IS NULL
             ) THEN 0 END
             WHEN MAX({above}.made_by_rule IS NULL AND {above}.retracted IS 1) THEN NULL
             ELSE MIN(CASE WHEN {above}.retracted IS NOT 1 THEN {} END)",
            place(schema, kind, &above)
        )
    } else {
        format!(
            "WHEN COUNT(*) = 0 THEN 0
             WHEN MAX({above}.retracted IS 1) THEN NULL
             ELSE MIN({above}.joined)"
        )
    };
    format!(
        "(SELECT CASE {case} END FROM {table} {above}
          WHERE {above}.fact_id = {version}.made_by_anchor_id AND {above}.is_current = 1)"
    )
}

/// Refuses declarations for which [`place`] would be too long. It has a part for each way in
/// which a fact can be made from others, and their number can double with each kind in a chain.
pub(crate) fn check_size(schema: &Schema) -> Result<(), DatabaseError> {
    let mut anchors: HashSet<(KindId, KindId)> = HashSet::new();
    let mut parts: HashMap<KindId, usize> = HashMap::new();
    // All rules that output an anchor kind come before those that read it.
    for rule_id in schema.rules_in_order().map_err(internal)? {
        let rule = schema
            .rule(rule_id)
            .ok_or_else(|| internal(format!("unknown rule id: {}", rule_id.0)))?;
        let Some((_, anchor)) = rule.anchor() else {
            continue;
        };
        let above = parts.get(&anchor.kind).copied().unwrap_or(0);
        for output in &rule.outputs {
            if anchors.insert((output.kind, anchor.kind)) {
                let count = parts.entry(output.kind).or_default();
                *count = count.saturating_add(above).saturating_add(1);
                if *count > MAX_PARTS {
                    let name = schema.kind(output.kind).map_or("", |kind| &kind.name);
                    return Err(refused(&format!(
                        "facts of kind '{name}' can be made in too many ways: following the anchors \
                         of the rules above it takes more than {MAX_PARTS} steps"
                    )));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use facts_core::{Cardinality, Database, Keep, PartitionId, PropertyRole, PropertyType};
    use rusqlite::Connection;

    use super::*;
    use crate::schema_sql::{create_tables, read_schema};
    use crate::{OpenMode, OpenOptions, SqliteDatabase};

    /// Declares kinds of which each is made from those that are `distances` before it, by two rules
    /// each.
    fn chain(length: u32, distances: &[u32]) -> Result<Schema, Box<dyn Error>> {
        let mut schema = Schema::default();
        for number in 0..length {
            let kind = schema.add_kind(&format!("k{number}"))?;
            let key = facts_test_support::prop(
                "key",
                PropertyType::Integer,
                Keep::Value,
                PropertyRole::Key,
            );
            schema.add_property(kind, key)?;
            for distance in distances {
                let Some(anchor) = number.checked_sub(*distance) else {
                    continue;
                };
                for name in ["a", "b"] {
                    let rule = schema.add_rule(&format!("{name}{number}-{distance}"), 1)?;
                    schema.add_output(rule, kind, Cardinality::One)?;
                    schema.add_anchor(rule, "Above", KindId(anchor))?;
                }
            }
        }
        Ok(schema)
    }

    #[test]
    fn the_longest_allowed_chain_works() -> Result<(), Box<dyn Error>> {
        facts_test_support::init_sqlite()?;
        let length = u32::try_from(MAX_PARTS)?.saturating_add(1);
        let schema = chain(length, &[1])?;
        let mut database = SqliteDatabase::open(&OpenOptions {
            path: ":memory:",
            password: "",
            vfs: None,
            mode: OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        })?;
        database.create_tables(&schema)?;
        // This reads the columns of every view.
        assert!(database.read_schema()?.is_some());
        let partition = PartitionId(1);
        for (kind, _) in schema.kinds_with_ids() {
            let never = AtomicBool::new(false);
            let page = database.current_page(partition, kind, None, None, 1, &never)?;
            assert!(page.facts.is_empty());
            let page = database.collisions(partition, kind, None, None, 1, &never)?;
            assert_eq!(page.collisions, []);
            assert_eq!(database.jobs_versions(partition, kind, &[])?, []);
        }
        for (rule, _) in schema.rules_with_ids() {
            assert_eq!(database.jobs(partition, rule, None)?.len(), 0);
        }

        let too_long = chain(length.saturating_add(1), &[1])?;
        assert!(create_tables(&Connection::open_in_memory()?, &too_long).is_err());
        Ok(())
    }

    #[test]
    fn too_many_ways_to_make_a_fact_are_refused() -> Result<(), Box<dyn Error>> {
        facts_test_support::init_sqlite()?;
        let error = create_tables(&Connection::open_in_memory()?, &chain(100, &[1, 2])?)
            .err()
            .ok_or("nothing was refused")?;
        assert!(
            matches!(error, DatabaseError::Failed { code: 0, .. }),
            "{error}"
        );
        assert!(error.to_string().contains("too many ways"), "{error}");
        Ok(())
    }

    #[test]
    fn saved_declarations_that_are_too_long_are_damage() -> Result<(), Box<dyn Error>> {
        facts_test_support::init_sqlite()?;
        let conn = Connection::open_in_memory()?;
        let last_kind = u32::try_from(MAX_PARTS)?;
        create_tables(&conn, &chain(last_kind.saturating_add(1), &[1])?)?;
        // One more way to make the last kind, straight from the first.
        conn.execute_batch(&format!(
            "INSERT INTO facts_rules
             SELECT 1000, 'extra', implementation_version, declaration_version
             FROM facts_rules WHERE position = 0;
             UPDATE facts_rules SET position = (SELECT COUNT(*) - 1 FROM facts_rules)
             WHERE position = 1000;
             INSERT INTO facts_rule_outputs
             SELECT (SELECT MAX(position) FROM facts_rules), position, {last_kind}, cardinality
             FROM facts_rule_outputs WHERE rule_position = 0;
             INSERT INTO facts_rule_inputs
             SELECT (SELECT MAX(position) FROM facts_rules), position, name, 0, role, projection
             FROM facts_rule_inputs WHERE rule_position = 0;"
        ))?;
        let error = read_schema(&conn).err().ok_or("no damage was found")?;
        assert!(matches!(error, DatabaseError::Damaged { .. }), "{error}");
        assert!(error.to_string().contains("too many ways"), "{error}");
        Ok(())
    }
}
