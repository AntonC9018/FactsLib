//! Matches: which facts a set gets when each must belong to facts of earlier sets, and when a match
//! blocks a job.

use crate::lookup::MatchBlocks;
use crate::runs::StoredMatch;

/// What a match finds for one fact of its set, or for several with the same values.
#[derive(Debug)]
pub(crate) struct FoundFor<'a> {
    /// Whether one of the compared properties of the fact is null.
    pub(crate) has_null: bool,
    /// The other matches of the lookup may leave some of these out.
    pub(crate) facts: &'a [StoredMatch],
}

/// Returns `facts` by their ids, each once.
pub(crate) fn sorted(mut facts: Vec<StoredMatch>) -> Vec<StoredMatch> {
    facts.sort_unstable_by_key(|found| found.fact.0);
    facts.dedup_by_key(|found| found.fact);
    facts
}

/// Returns the facts that every match finds for some fact of its set, by their ids.
pub(crate) fn found_by_all(matches: &[Vec<FoundFor<'_>>]) -> Vec<StoredMatch> {
    let mut found_by_each = matches.iter().map(|found| {
        let facts = found.iter().flat_map(|found| found.facts).copied();
        sorted(facts.collect())
    });
    let mut left = found_by_each.next().unwrap_or_default();
    for found in found_by_each {
        left.retain(|fact| contains(&found, fact));
    }
    left
}

/// Whether `facts`, which are sorted by their ids, have this one.
fn contains(facts: &[StoredMatch], searched: &StoredMatch) -> bool {
    facts
        .binary_search_by_key(&searched.fact.0, |found| found.fact.0)
        .is_ok()
}

impl MatchBlocks {
    /// Whether a match blocks a job that gets the facts `read`, sorted by their ids. `found` has what the
    /// match finds for the facts of its set.
    pub(crate) fn blocks(self, found: &[FoundFor<'_>], read: &[StoredMatch]) -> bool {
        let is_unmatched =
            |found: &FoundFor<'_>| !found.facts.iter().any(|fact| contains(read, fact));
        match self {
            Self::Never => false,
            Self::IfUnmatched => found
                .iter()
                .any(|found| !found.has_null && is_unmatched(found)),
            Self::IfNullOrUnmatched => found
                .iter()
                .any(|found| found.has_null || is_unmatched(found)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{FactId, VersionId};

    fn facts(ids: &[i64]) -> Vec<StoredMatch> {
        let fact = |&id: &i64| StoredMatch {
            fact: FactId(id),
            version: VersionId(id),
            made_by: None,
            made_in: None,
        };
        ids.iter().map(fact).collect()
    }

    fn found(facts: &[StoredMatch], has_null: bool) -> FoundFor<'_> {
        FoundFor { has_null, facts }
    }

    #[test]
    fn a_fact_must_be_found_by_every_match_and_is_there_once() {
        let (first, second, third) = (facts(&[5, 1]), facts(&[1, 7]), facts(&[7, 1, 9]));
        let by_two = vec![found(&first, false), found(&second, false)];
        let by_one = vec![found(&third, false)];

        assert_eq!(found_by_all(&[by_two, by_one]), facts(&[1, 7]));
        assert_eq!(found_by_all(&[vec![found(&first, false)]]), facts(&[1, 5]));
        assert_eq!(
            found_by_all(&[vec![found(&first, false)], Vec::new()]),
            facts(&[])
        );
    }

    #[test]
    fn only_facts_that_the_job_gets_count_as_matches() {
        let (matched, left_out) = (facts(&[1, 2]), facts(&[3]));
        let read = facts(&[2]);
        for (has_null, if_unmatched, if_null_or_unmatched) in
            [(false, true, true), (true, false, true)]
        {
            let of_set = [found(&matched, false), found(&left_out, has_null)];
            assert!(!MatchBlocks::Never.blocks(&of_set, &read));
            assert_eq!(
                MatchBlocks::IfUnmatched.blocks(&of_set, &read),
                if_unmatched
            );
            assert_eq!(
                MatchBlocks::IfNullOrUnmatched.blocks(&of_set, &read),
                if_null_or_unmatched
            );
        }
    }

    #[test]
    fn nothing_is_unmatched_in_an_empty_set() {
        for blocks in [MatchBlocks::IfUnmatched, MatchBlocks::IfNullOrUnmatched] {
            assert!(!blocks.blocks(&[], &[]));
        }
    }

    #[test]
    fn a_null_that_has_a_match_blocks_only_if_nulls_do() {
        let matched = facts(&[1]);
        let of_set = [found(&matched, true)];
        assert!(!MatchBlocks::IfUnmatched.blocks(&of_set, &matched));
        assert!(MatchBlocks::IfNullOrUnmatched.blocks(&of_set, &matched));
    }
}
