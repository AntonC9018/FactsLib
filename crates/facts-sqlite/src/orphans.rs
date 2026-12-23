//! Leaves the outputs of orphaned jobs out of queries.

use facts_core::{KindId, Rule, RuleId, Schema};

use crate::schema_sql::{kind_facts_table, kind_versions_table};

pub(crate) fn outputs(rule: &Rule, kind: KindId) -> bool {
    rule.outputs.iter().any(|output| output.kind == kind)
}

/// Returns conditions, each after an `AND`, that a version of `kind` in the table `version` meets unless
/// the job that output it is orphaned. There are none for an input fact.
///
/// They follow the anchors up to an input fact. A version that is missing or has an invalid flag on
/// the way does not count as retracted, so that nothing disappears because of damage.
pub(crate) fn not_orphaned(schema: &Schema, kind: KindId, version: &str) -> String {
    let condition = |(rule_id, rule): (RuleId, &Rule)| {
        // A job without an anchor always exists.
        let (_, anchor) = rule.anchor().filter(|_| outputs(rule, kind))?;
        // Each name is longer than the one it is made from, so that it never hides one further out.
        let fact = format!("{version}_f");
        let above = format!("{version}_v");
        Some(format!(
            " AND ({version}.made_by_rule IS NOT {} OR EXISTS (
                 SELECT 1 FROM {} {fact}
                 LEFT JOIN {} {above} ON {above}.version_id = {fact}.current_version_id
                 WHERE {fact}.fact_id = {version}.made_by_anchor_id
                     AND {above}.retracted IS NOT 1{}
             ))",
            rule_id.0,
            kind_facts_table(anchor.kind),
            kind_versions_table(anchor.kind),
            not_orphaned(schema, anchor.kind, &above),
        ))
    };
    schema.rules_with_ids().filter_map(condition).collect()
}
