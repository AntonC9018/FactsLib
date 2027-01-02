//! Matches: which facts a set gets when each must belong to facts of earlier sets, and when a match
//! blocks a job.

use std::collections::HashSet;

use crate::lookup::MatchBlocks;
use crate::runs::StoredMatch;
use crate::value::Fingerprint;

/// The facts of a set that are equal in what a match compares with `==`, and the facts found by that.
#[derive(Debug)]
pub(crate) struct Group<'a> {
    pub(crate) of_set: HashSet<OfSet>,
    /// The other matches of the lookup may leave some of these out.
    pub(crate) candidates: &'a [Candidate],
}

/// A fact of the set, or several with the same values.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct OfSet {
    /// Whether one of its compared properties is null.
    pub(crate) has_null: bool,
    /// What the match compares with `!=`.
    pub(crate) must_differ: Vec<Option<Fingerprint>>,
}

/// A fact that belongs to each fact of a group from which it differs in all of `must_differ`.
#[derive(Debug)]
pub(crate) struct Candidate {
    pub(crate) found: StoredMatch,
    pub(crate) must_differ: Vec<Option<Fingerprint>>,
}

impl<'a> Group<'a> {
    pub(crate) fn of(candidates: &'a [Candidate]) -> Self {
        Self {
            of_set: HashSet::new(),
            candidates,
        }
    }

    /// Returns the facts that belong to some fact of the set.
    fn found(&self) -> impl Iterator<Item = StoredMatch> {
        self.candidates
            .iter()
            .filter(|candidate| self.of_set.iter().any(|fact| candidate.belongs_to(fact)))
            .map(|candidate| candidate.found)
    }

    /// Whether one of the facts of the set that `counts` has no match among `read`.
    fn has_unmatched(&self, read: &[StoredMatch], counts: impl Fn(&OfSet) -> bool) -> bool {
        let candidates: Vec<&Candidate> = self
            .candidates
            .iter()
            .filter(|candidate| contains(read, &candidate.found))
            .collect();
        self.of_set
            .iter()
            .filter(|&fact| counts(fact))
            .any(|fact| !candidates.iter().any(|it| it.belongs_to(fact)))
    }
}

impl Candidate {
    fn belongs_to(&self, fact: &OfSet) -> bool {
        let mut pairs = self.must_differ.iter().zip(&fact.must_differ);
        pairs.all(|(value, of_set)| value != of_set)
    }
}

/// Returns `facts` by their ids, each once.
pub(crate) fn sorted(mut facts: Vec<StoredMatch>) -> Vec<StoredMatch> {
    facts.sort_unstable_by_key(|found| found.fact.0);
    facts.dedup_by_key(|found| found.fact);
    facts
}

/// Returns the facts that every match finds for some fact of its set, by their ids.
pub(crate) fn found_by_all(matches: &[Vec<Group<'_>>]) -> Vec<StoredMatch> {
    let mut found_by_each = matches
        .iter()
        .map(|groups| sorted(groups.iter().flat_map(Group::found).collect()));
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
    /// Whether a fact of the set blocks a job that gets the facts `read`, sorted by their ids. `candidates`
    /// are those of its group.
    pub(crate) fn blocks_for(
        self,
        fact: &OfSet,
        candidates: &[Candidate],
        read: &[StoredMatch],
    ) -> bool {
        let is_unmatched = || {
            !candidates
                .iter()
                .any(|it| it.belongs_to(fact) && contains(read, &it.found))
        };
        match self {
            Self::Never => false,
            Self::IfUnmatched => !fact.has_null && is_unmatched(),
            Self::IfNullOrUnmatched => fact.has_null || is_unmatched(),
        }
    }

    /// Whether a match blocks a job that gets the facts `read`, sorted by their ids. `groups` has what the
    /// match finds for the facts of its set.
    pub(crate) fn blocks(self, groups: &[Group<'_>], read: &[StoredMatch]) -> bool {
        match self {
            Self::Never => false,
            Self::IfUnmatched => groups
                .iter()
                .any(|group| group.has_unmatched(read, |fact| !fact.has_null)),
            Self::IfNullOrUnmatched => groups.iter().any(|group| {
                let has_null = group.of_set.iter().any(|fact| fact.has_null);
                has_null || group.has_unmatched(read, |_| true)
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{FactId, VersionId};
    use crate::value::Value;

    fn number(value: i64) -> Option<Fingerprint> {
        Fingerprint::of(Value::Integer(value))
    }

    fn facts(ids: &[i64]) -> Vec<StoredMatch> {
        let fact = |&id: &i64| StoredMatch {
            fact: FactId(id),
            version: VersionId(id),
            made_by: None,
            made_in: None,
        };
        ids.iter().map(fact).collect()
    }

    /// Facts found by a match that only uses `==`.
    fn candidates(ids: &[i64]) -> Vec<Candidate> {
        let candidate = |found| Candidate {
            found,
            must_differ: Vec::new(),
        };
        facts(ids).into_iter().map(candidate).collect()
    }

    fn group(candidates: &[Candidate], has_null: bool) -> Group<'_> {
        let mut group = Group::of(candidates);
        group.of_set.insert(OfSet {
            has_null,
            must_differ: Vec::new(),
        });
        group
    }

    #[test]
    fn a_fact_must_be_found_by_every_match_and_is_there_once() {
        let (first, second, third) = (
            candidates(&[5, 1]),
            candidates(&[1, 7]),
            candidates(&[7, 1, 9]),
        );
        let by_two = vec![group(&first, false), group(&second, false)];
        let by_one = vec![group(&third, false)];

        assert_eq!(found_by_all(&[by_two, by_one]), facts(&[1, 7]));
        assert_eq!(found_by_all(&[vec![group(&first, false)]]), facts(&[1, 5]));
        assert_eq!(
            found_by_all(&[vec![group(&first, false)], Vec::new()]),
            facts(&[])
        );
    }

    #[test]
    fn a_fact_must_differ_from_one_fact_of_the_set_in_all_values() {
        let candidate = |found, first, second| Candidate {
            found,
            must_differ: vec![first, second],
        };
        let of_set = |first, second| OfSet {
            has_null: false,
            must_differ: vec![first, second],
        };
        let [first, second, third] = [1, 2, 3]
            .map(|id| facts(&[id]))
            .map(|mut fact| fact.remove(0));
        // The second differs from each fact of the set in one value only.
        let candidates = [
            candidate(first, number(3), None),
            candidate(second, number(1), number(2)),
            candidate(third, None, number(1)),
        ];
        let mut group = Group::of(&candidates);
        group.of_set.insert(of_set(number(1), number(1)));
        group.of_set.insert(of_set(number(2), number(2)));
        let groups = [group];

        assert_eq!(found_by_all(&[groups.into()]), facts(&[1, 3]));
        let mut group = Group::of(&candidates);
        group.of_set.insert(of_set(number(1), number(1)));
        // The third is equal in one value, so only the first belongs to this one.
        let blocks = MatchBlocks::IfUnmatched;
        assert!(!blocks.blocks(std::slice::from_ref(&group), &facts(&[1])));
        assert!(blocks.blocks(&[group], &facts(&[2, 3])));
    }

    #[test]
    fn only_facts_that_the_job_gets_count_as_matches() {
        let (matched, left_out) = (candidates(&[1, 2]), candidates(&[3]));
        let read = facts(&[2]);
        for (has_null, if_unmatched, if_null_or_unmatched) in
            [(false, true, true), (true, false, true)]
        {
            let of_set = [group(&matched, false), group(&left_out, has_null)];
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
        let (matched, read) = (candidates(&[1]), facts(&[1]));
        let of_set = [group(&matched, true)];
        assert!(!MatchBlocks::IfUnmatched.blocks(&of_set, &read));
        assert!(MatchBlocks::IfNullOrUnmatched.blocks(&of_set, &read));
    }
}
