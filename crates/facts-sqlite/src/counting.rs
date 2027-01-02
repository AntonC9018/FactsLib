//! Works out which version of a fact counts, on every read.

use std::collections::{HashMap, HashSet};

use facts_core::{DatabaseError, Kind, KindId, Rule, RuleId, Schema};

use crate::error::{damaged, internal, refused};
use crate::schema_sql::{compared_columns, kind_facts_table, kind_versions_table};
use crate::with::{Reads, With, nested};

/// More than real pipelines need. SQLite plans each part, and their number can double with each kind in
/// a chain.
const MAX_PARTS: usize = 15;

fn outputs(rule: &Rule, kind: KindId) -> bool {
    rule.outputs.iter().any(|output| output.kind == kind)
}

/// Whether jobs output `kind`. Otherwise the host records it.
pub(crate) fn is_derived(schema: &Schema, kind: KindId) -> bool {
    schema.rules().iter().any(|rule| outputs(rule, kind))
}

/// Checks that `maker`, the rule that output a fact, outputs `kind`. [`add_live_versions`] only knows such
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

/// The facts of a kind as `f`, with one version of each as `v`.
pub(crate) struct JoinedFacts {
    /// It goes in front of the query.
    pub(crate) with: With,
    /// What to select `f` from.
    facts: String,
    versions: String,
    /// The condition on which `v` is joined to `f`.
    condition: String,
}

impl JoinedFacts {
    /// The version that counts is worked out here, as [`facts_core::Database`] describes.
    pub(crate) fn new(
        schema: &Schema,
        kind: KindId,
        joined: Joined,
        reads: Reads,
    ) -> Result<Self, DatabaseError> {
        let facts = kind_facts_table(kind);
        let versions = kind_versions_table(kind);
        if !is_derived(schema, kind) {
            return Ok(Self {
                with: With::default(),
                facts,
                versions,
                condition: "v.fact_id = f.fact_id AND v.is_current = 1".to_owned(),
            });
        }
        let choice = match joined {
            Joined::Counted => "(c.is_removed OR c.place IS NOT NULL)",
            Joined::OfJobs => IS_CANDIDATE,
            Joined::ByHand => {
                return Ok(Self {
                    with: With::default(),
                    facts,
                    versions,
                    condition: format!("v.fact_id = f.fact_id AND {IS_BY_HAND}"),
                });
            }
        };
        let mut with = With::default();
        add_live_versions(schema, kind, reads, &mut with)?;
        let ranked = select_ranked(schema, kind, "c.version_id", "f.fact_id", choice)?;
        with.add(
            "counted",
            &format!(
                "SELECT f.*, (\n    {}\n    LIMIT 1\n) AS version_id\nFROM {facts} f",
                nested(&ranked, 4)
            ),
        );
        Ok(Self {
            with,
            facts: "counted".to_owned(),
            versions,
            // The ids of the versions are enough, but with an index that a host added to the versions,
            // SQLite would then look for each version among all facts.
            condition: "v.fact_id = f.fact_id AND v.version_id = f.version_id".to_owned(),
        })
    }

    /// Selects from the facts that have such a version.
    pub(crate) fn facts_with_version(&self) -> String {
        self.join_versions("JOIN")
    }

    /// Selects from the facts, also from those without such a version.
    pub(crate) fn facts_first(&self) -> String {
        self.join_versions("LEFT JOIN")
    }

    fn join_versions(&self, join: &str) -> String {
        let Self {
            facts,
            versions,
            condition,
            ..
        } = self;
        format!("FROM {facts} f\n{join} {versions} v ON {condition}")
    }

    /// Selects from the versions, for a query that finds them by an index of theirs.
    pub(crate) fn versions_first(&self) -> String {
        let Self {
            facts,
            versions,
            condition,
            ..
        } = self;
        format!("FROM {versions} v\nCROSS JOIN {facts} f ON {condition}")
    }
}

/// A condition that a current version `v` of a known fact meets if the host recorded or the user entered
/// it. Without the plus, SQLite reads all manual entries of the kind to find that of one fact.
pub(crate) const IS_BY_HAND: &str = "v.is_current = 1 AND +v.made_by_rule IS NULL";

/// Returns a condition that a fact `f` meets if it is current. `v` must be [`Joined::Counted`]. A fact
/// without any version meets it too, so that reading it reports damage.
pub(crate) fn is_current(schema: &Schema, kind: KindId) -> String {
    match has_no_version(schema, kind) {
        Some(has_none) => {
            format!("v.retracted IS NOT 1 AND (v.version_id IS NOT NULL OR {has_none})")
        }
        None => "v.retracted IS NOT 1".to_owned(),
    }
}

/// Returns a condition that a fact `f` meets if damage left it without a version. `v` must be
/// [`Joined::Counted`].
pub(crate) fn is_lost(schema: &Schema, kind: KindId) -> String {
    match has_no_version(schema, kind) {
        Some(has_none) => format!("v.version_id IS NULL AND {has_none}"),
        None => "v.version_id IS NULL".to_owned(),
    }
}

/// Returns a condition that tells a derived fact `f` without a version from one that is gone. An input
/// fact is never gone.
fn has_no_version(schema: &Schema, kind: KindId) -> Option<String> {
    // A fact can have no output and only a withdrawn manual entry.
    is_derived(schema, kind).then(|| {
        format!(
            "NOT EXISTS (
    SELECT 1 FROM {} m
    WHERE m.fact_id = f.fact_id AND (m.is_current = 1 OR m.made_by_rule IS NULL)
)",
            kind_versions_table(kind)
        )
    })
}

/// A condition that a row `c` of [`add_live_versions`] meets if it is a live output of a job.
pub(crate) const IS_CANDIDATE: &str = "c.made_by_rule IS NOT NULL AND c.place IS NOT NULL";

/// Selects `columns` of the versions `c` of a fact that meet `condition`, in the order in which they
/// count. It reads what [`add_live_versions`] adds. `fact` is an expression for the id of the fact.
pub(crate) fn select_ranked(
    schema: &Schema,
    kind: KindId,
    columns: &str,
    fact: &str,
    condition: &str,
) -> Result<String, DatabaseError> {
    let mut joins = Vec::new();
    let mut order = vec!["c.made_by_rule IS NOT NULL, c.place, c.made_by_rule".to_owned()];
    for (anchor, rules) in rules_by_anchor(schema, kind) {
        let anchor_kind = require_kind(schema, anchor)?;
        let alias = format!("a{}", anchor.0);
        joins.push(format!(
            "LEFT JOIN {} {alias}\n    \
             ON {alias}.fact_id = c.made_by_anchor_id AND c.made_by_rule IN ({rules})\n",
            kind_facts_table(anchor)
        ));
        for (column, _, _) in compared_columns(anchor_kind.key_properties())? {
            order.push(format!("{alias}.{column}"));
        }
    }
    Ok(format!(
        "SELECT {columns}\nFROM {} c\n{}WHERE c.fact_id = {fact} AND {condition}\nORDER BY {}",
        live_versions(schema, kind)?,
        joins.concat(),
        order.join(", ")
    ))
}

/// The rules that output `kind`, in a list for SQL, by the kind of their anchors. A rule without an
/// anchor is left out, because its job always exists.
fn rules_by_anchor(schema: &Schema, kind: KindId) -> Vec<(KindId, String)> {
    let mut lists: Vec<(KindId, Vec<String>)> = Vec::new();
    for (rule_id, rule) in schema.rules_with_ids() {
        if let Some((_, anchor)) = rule.anchor().filter(|_| outputs(rule, kind)) {
            let id = format!("{} /* {} */", rule_id.0, label(&rule.name));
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

fn require_kind(schema: &Schema, kind: KindId) -> Result<&Kind, DatabaseError> {
    schema
        .kind(kind)
        .ok_or_else(|| internal(format!("unknown kind id: {}", kind.0)))
}

/// The name of what [`add_live_versions`] adds for `kind`.
pub(crate) fn live_versions(schema: &Schema, kind: KindId) -> Result<String, DatabaseError> {
    // The number tells apart kinds with the same label.
    let label = label(&require_kind(schema, kind)?.name);
    Ok(format!("k{}_{label}", kind.0))
}

/// Returns a declared name in a form that can be a part of names and comments in SQL.
fn label(name: &str) -> String {
    name.replace(|c: char| !c.is_alphanumeric(), "_")
}

/// Adds a query of the versions of `kind` that are saved as current. One counts only if it has a place
/// in the order. It has none if it is a retraction, or if the anchor of its job is no longer current.
///
/// It reads such a query for each kind that the anchors above can have, up to an input kind. If the way
/// there is damaged, the version still has a place, so that nothing disappears because of damage.
pub(crate) fn add_live_versions(
    schema: &Schema,
    kind: KindId,
    reads: Reads,
    with: &mut With,
) -> Result<(), DatabaseError> {
    let name = live_versions(schema, kind)?;
    if with.has(&name) {
        return Ok(());
    }
    let mut cases = vec!["WHEN v.retracted IS 1 THEN NULL\n".to_owned()];
    for (anchor, rules) in rules_by_anchor(schema, kind) {
        add_live_versions(schema, anchor, reads, with)?;
        // Without a version, the anchor is gone if its manual entry was withdrawn. Otherwise it is
        // damaged.
        let was_not_withdrawn = if is_derived(schema, anchor) {
            format!(
                " AND NOT EXISTS (
            SELECT 1 FROM {} m
            WHERE m.fact_id = v.made_by_anchor_id AND +m.made_by_rule IS NULL
        )",
                kind_versions_table(anchor)
            )
        } else {
            String::new()
        };
        cases.push(format!(
            "WHEN v.made_by_rule IN ({rules}) THEN max(v.joined, (
    SELECT CASE
        WHEN COUNT(*) = 0{was_not_withdrawn} THEN 0
        WHEN MAX(a.is_removed) THEN NULL
        ELSE MIN(a.place)
    END
    FROM {} a
    WHERE a.fact_id = v.made_by_anchor_id
))
",
            live_versions(schema, anchor)?
        ));
    }
    let versions = kind_versions_table(kind);
    let from = match reads {
        Reads::Some => format!("FROM {versions} v\nWHERE v.is_current = 1"),
        Reads::Partition => format!(
            "FROM {} f\nJOIN {versions} v ON v.fact_id = f.fact_id AND v.is_current = 1\n\
             WHERE f.partition_id = ?1",
            kind_facts_table(kind)
        ),
    };
    with.add_shared(
        &name,
        reads,
        &format!(
            "SELECT
    v.fact_id,
    v.version_id,
    v.made_by_rule,
    v.made_by_anchor_id,
    v.made_by_rule IS NULL AND v.retracted IS 1 AS is_removed,
    CASE
        {}
        ELSE v.joined
    END AS place
{from}",
            nested(cases.concat().trim_end(), 8)
        ),
    );
    Ok(())
}

/// Refuses declarations for which [`add_live_versions`] would add too much. It has a part for each way in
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

    use facts_core::{
        Cardinality, Database, ImplementationVersion, Keep, PartitionId, PropertyRole,
        PropertyType, WhichJobs,
    };
    use rusqlite::Connection;

    use super::*;
    use crate::schema_sql::{create_tables, read_schema};
    use crate::{OpenMode, OpenOptions, SqliteDatabase};

    /// Declares kinds of which each is made from those that are `distances` before it, by two rules
    /// each.
    fn chain(length: u32, distances: &[u32]) -> Result<Schema, Box<dyn Error>> {
        named_chain(
            &(0..length).map(|it| format!("k{it}")).collect::<Vec<_>>(),
            distances,
        )
    }

    /// The same for kinds with `names`, which are also in the names of the rules.
    fn named_chain(names: &[String], distances: &[u32]) -> Result<Schema, Box<dyn Error>> {
        let mut schema = Schema::default();
        for (number, kind_name) in (0_u32..).zip(names) {
            let kind = schema.add_kind(kind_name)?;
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
                    let rule = schema.add_rule(
                        &format!("{name}{kind_name}-{distance}"),
                        ImplementationVersion(1),
                    )?;
                    schema.add_output(rule, kind, Cardinality::One)?;
                    schema.add_anchor(rule, "Above", KindId(anchor))?;
                }
            }
        }
        Ok(schema)
    }

    /// Runs the queries of all kinds and rules on an empty database.
    fn read_everything(schema: &Schema) -> Result<(), Box<dyn Error>> {
        facts_test_support::init_sqlite()?;
        let mut database = SqliteDatabase::open(&OpenOptions {
            path: ":memory:",
            password: "",
            vfs: None,
            mode: OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        })?;
        database.create_tables(schema)?;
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
            assert_eq!(database.jobs(partition, rule, WhichJobs::All)?.len(), 0);
        }
        Ok(())
    }

    #[test]
    fn names_can_have_any_characters() -> Result<(), Box<dyn Error>> {
        let names = [
            "counted",
            "a b",
            "a_b",
            "A_B",
            "*/ DROP TABLE facts_runs; --",
            "it's \"quoted\"",
            "two\nlines",
            "\u{1F600} \u{159}",
        ];
        read_everything(&named_chain(&names.map(str::to_owned), &[1])?)
    }

    #[test]
    fn reading_a_partition_works_out_each_step_once() -> Result<(), Box<dyn Error>> {
        facts_test_support::init_sqlite()?;
        let schema = chain(4, &[1, 2])?;
        let conn = Connection::open_in_memory()?;
        create_tables(&conn, &schema)?;
        let last = KindId(3);
        let source = JoinedFacts::new(&schema, last, Joined::Counted, Reads::Partition)?;
        let sql = format!(
            "EXPLAIN QUERY PLAN {}SELECT v.version_id\n{}",
            source.with,
            source.facts_first()
        );
        let plan: Vec<String> = conn
            .prepare(&sql)?
            .query_map([1], |row| row.get("detail"))?
            .collect::<Result<_, _>>()?;
        for (kind, _) in schema.kinds_with_ids() {
            let step = format!("MATERIALIZE {}", live_versions(&schema, kind)?);
            let count = plan.iter().filter(|line| **line == step).count();
            assert_eq!(count, 1, "{step} in {plan:?}");
        }
        Ok(())
    }

    #[test]
    fn the_longest_allowed_chain_works() -> Result<(), Box<dyn Error>> {
        let length = u32::try_from(MAX_PARTS)?.saturating_add(1);
        read_everything(&chain(length, &[1])?)?;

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
