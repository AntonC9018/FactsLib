//! Leaves the outputs of orphaned jobs out of queries.

use std::collections::{BTreeMap, HashMap, HashSet};

use facts_core::{DatabaseError, KindId, Rule, RuleId, Schema};

use crate::error::{damaged, internal, refused};
use crate::schema_sql::{kind_facts_table, kind_versions_table};

/// More than real pipelines need. SQLite refuses a chain of 24, because the expression is too deep.
const MAX_PARTS: usize = 20;

fn outputs(rule: &Rule, kind: KindId) -> bool {
    rule.outputs.iter().any(|output| output.kind == kind)
}

/// Checks that `maker`, the rule that output a fact, outputs `kind`. [`not_orphaned`] only looks at
/// such rules, so it would take the outputs of any other rule for current.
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

/// Returns a condition, after an `AND`, that a version of `kind` in the table `version` meets unless the
/// job that output it is orphaned. It is empty for an input fact.
///
/// It follows the anchors up to an input fact. Only a retraction that is found hides a version. If
/// the way there is damaged, the version stays, so that nothing disappears because of damage.
pub(crate) fn not_orphaned(schema: &Schema, kind: KindId, version: &str) -> String {
    let ways = ways_to_be_orphaned(schema, kind, version);
    if ways.is_empty() {
        return String::new();
    }
    format!(" AND NOT ({})", ways.join(" OR "))
}

/// Returns conditions of which a version meets one if the job that output it is orphaned. They are
/// never NULL.
fn ways_to_be_orphaned(schema: &Schema, kind: KindId, version: &str) -> Vec<String> {
    // Rules with the same anchor kind share a condition.
    let mut rules_by_anchor: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (rule_id, rule) in schema.rules_with_ids() {
        // A job without an anchor always exists.
        if let Some((_, anchor)) = rule.anchor().filter(|_| outputs(rule, kind)) {
            let rules = rules_by_anchor.entry(anchor.kind.0).or_default();
            rules.push(rule_id.0.to_string());
        }
    }
    // Each name is longer than the one it is made from, so that it never hides one further out.
    let fact = format!("{version}_f");
    let above = format!("{version}_v");
    let condition = |(anchor, rules): (u32, Vec<String>)| {
        let anchor = KindId(anchor);
        let mut ways = vec![format!("{above}.retracted IS 1")];
        ways.extend(ways_to_be_orphaned(schema, anchor, &above));
        format!(
            "EXISTS (
                 SELECT 1 FROM {} {fact}
                 JOIN {} {above} ON {above}.version_id = {fact}.current_version_id
                 WHERE {version}.made_by_rule IN ({})
                     AND {fact}.fact_id = {version}.made_by_anchor_id
                     AND ({})
             )",
            kind_facts_table(anchor),
            kind_versions_table(anchor),
            rules.join(", "),
            ways.join(" OR "),
        )
    };
    rules_by_anchor.into_iter().map(condition).collect()
}

/// Refuses declarations for which [`not_orphaned`] would be too long. It has a part for each way in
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
