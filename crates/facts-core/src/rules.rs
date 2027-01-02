//! Declarations of rules, and the order that their fact kinds put them in.

use crate::blocking::BlockingJobs;
use crate::lookup::{
    Condition, Lookup, Match, NullCheck, Pick, SearchedValue, SetLookup, check_comparable,
};
use crate::projection::Projection;
use crate::schema::{DeclarationError, Kind, KindId, PropertyId, Schema, next_id};

/// Identifies a rule within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuleId(pub u32);

/// The version of the host's code for the jobs of a rule, at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImplementationVersion(pub u32);

/// Identifies an input within a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InputId(pub u32);

impl InputId {
    /// The position of the input in its rule. An id too large for this platform gives a position that
    /// no input has.
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

impl RuleId {
    /// The position of the rule in its schema. An id too large for this platform gives a position
    /// that no rule has.
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

/// How many facts of a kind each result of a rule has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    One,
    Optional,
    Many,
}

/// A fact kind that a rule outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    pub kind: KindId,
    pub cardinality: Cardinality,
}

/// How the facts of an input are found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputRole {
    /// There is one job for each current fact of the kind.
    Anchor,
    /// The job searches for one fact.
    Lookup(Lookup),
    /// The job reads every fact that matches.
    LookupSet(SetLookup),
}

impl InputRole {
    pub(crate) fn conditions(&self) -> &[Condition] {
        match self {
            Self::Anchor => &[],
            Self::Lookup(lookup) => &lookup.conditions,
            Self::LookupSet(lookup) => &lookup.conditions,
        }
    }

    pub(crate) fn null_checks(&self) -> &[(InputId, NullCheck)] {
        match self {
            Self::Anchor => &[],
            Self::Lookup(lookup) => &lookup.null_checks,
            Self::LookupSet(lookup) => &lookup.null_checks,
        }
    }

    pub(crate) fn blocked_by(&self) -> BlockingJobs {
        match self {
            Self::Anchor => BlockingJobs::NONE,
            Self::Lookup(lookup) => lookup.blocked_by,
            Self::LookupSet(lookup) => lookup.blocked_by,
        }
    }

    fn matches(&self) -> &[Match] {
        match self {
            Self::Anchor | Self::Lookup(_) => &[],
            Self::LookupSet(lookup) => &lookup.matches,
        }
    }
}

/// Something that the jobs of a rule read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub name: String,
    pub kind: KindId,
    pub role: InputRole,
    /// What was declared. [`Rule::projection_of`] adds the properties that lookups search with.
    pub projection: Projection,
}

impl Input {
    /// Returns how the one fact is searched for, or `None` for the anchor and for a set.
    #[must_use]
    pub fn lookup(&self) -> Option<&Lookup> {
        match &self.role {
            InputRole::Lookup(lookup) => Some(lookup),
            InputRole::Anchor | InputRole::LookupSet(_) => None,
        }
    }

    /// Returns the single facts that this input searches with, by their inputs, and which of their
    /// properties.
    fn single_sources(&self) -> impl Iterator<Item = (InputId, PropertyId)> {
        let compared =
            self.role
                .conditions()
                .iter()
                .filter_map(|condition| match condition.value {
                    SearchedValue::Constant(_) => None,
                    SearchedValue::Input(input, property) => Some((input, property)),
                });
        let checked = self.role.null_checks().iter();
        compared.chain(checked.map(|(input, check)| (*input, check.property)))
    }

    /// Returns the properties of the facts found that decide to which facts of earlier sets they belong.
    fn matched_properties(&self) -> impl Iterator<Item = PropertyId> {
        let conditions = self.role.matches().iter().flat_map(|it| &it.conditions);
        conditions.map(|condition| condition.property)
    }

    /// Returns the properties of the facts of `earlier` that this input searches with.
    fn properties_used_of(&self, earlier: InputId) -> impl Iterator<Item = PropertyId> {
        let of_single = self.single_sources().filter(move |(id, _)| *id == earlier);
        let of_sets = self
            .role
            .matches()
            .iter()
            .filter(move |it| it.set == earlier);
        of_single
            .map(|(_, property)| property)
            .chain(of_sets.flat_map(Match::set_properties))
    }

    /// Returns what must be done about it, if this input can block jobs until it finds something.
    fn how_to_unblock(&self) -> Option<&'static str> {
        match &self.role {
            InputRole::Lookup(lookup) if lookup.blocked_if_missing => {
                Some("let the lookup find nothing too")
            }
            InputRole::LookupSet(lookup) if lookup.blocks_jobs() => {
                Some("remove what blocks the jobs")
            }
            InputRole::Anchor | InputRole::Lookup(_) | InputRole::LookupSet(_) => None,
        }
    }

    /// Whether both read the same. When a job is blocked does not count, because it says when the job
    /// runs and not what it reads.
    pub(crate) fn is_same_as(&self, other: &Self) -> bool {
        self.name == other.name
            && self.kind == other.kind
            && self.projection == other.projection
            && match (&self.role, &other.role) {
                (InputRole::Anchor, InputRole::Anchor) => true,
                (InputRole::Lookup(lookup), InputRole::Lookup(other)) => {
                    lookup.finds_same_as(other)
                }
                (InputRole::LookupSet(lookup), InputRole::LookupSet(other)) => {
                    lookup.finds_same_as(other)
                }
                _ => false,
            }
    }
}

/// A declared rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    /// The version of the host's code. It is no part of what must match the saved declarations: each
    /// attempt saves the version it ran with.
    pub implementation_version: ImplementationVersion,
    pub outputs: Vec<Output>,
    pub inputs: Vec<Input>,
}

impl Rule {
    /// Returns the anchor, or `None` if the rule has one job for each partition.
    #[must_use]
    pub fn anchor(&self) -> Option<(InputId, &Input)> {
        self.inputs_with_ids()
            .find(|(_, input)| input.role == InputRole::Anchor)
    }

    /// Returns the inputs with their ids, in declaration order.
    pub fn inputs_with_ids(&self) -> impl Iterator<Item = (InputId, &Input)> {
        // `next_id` refuses more inputs than there are ids, so none is left out.
        (0..=u32::MAX).map(InputId).zip(&self.inputs)
    }

    /// Returns the input that `id` identifies.
    #[must_use]
    pub fn input(&self, id: InputId) -> Option<&Input> {
        self.inputs.get(id.index())
    }

    /// Returns what the jobs depend on in the facts of an input: what was declared, and the properties
    /// that searches compare. Without those of matches, a fact could move from one fact of an earlier set
    /// to another, and a job would not notice.
    pub(crate) fn projection_of(&self, id: InputId, input: &Input) -> Projection {
        let searched_with = self
            .inputs
            .iter()
            .flat_map(|later| later.properties_used_of(id));
        input
            .projection
            .with(searched_with.chain(input.matched_properties()))
    }

    pub(crate) fn output(&self, kind: KindId) -> Option<&Output> {
        self.outputs.iter().find(|output| output.kind == kind)
    }

    /// Without an optional fact, a lookup that searches with it finds nothing, so it would block the job
    /// for good.
    fn validate_lookups(&self) -> Result<(), DeclarationError> {
        for input in &self.inputs {
            let Some(how_to_unblock) = input.how_to_unblock() else {
                continue;
            };
            let source = self
                .optional_source(input)
                .or_else(|| self.optional_source_of_blocking_set(input));
            if let Some(source) = source {
                return Err(DeclarationError::new(format!(
                    "the input '{}' of rule '{}' blocks jobs, but finds nothing without '{}', which may \
                     be missing: require '{}', or {how_to_unblock}",
                    input.name, self.name, source.name, source.name
                )));
            }
        }
        Ok(())
    }

    /// Returns an input that may be missing and whose properties `input` searches with.
    fn optional_source(&self, input: &Input) -> Option<&Input> {
        input
            .single_sources()
            .filter_map(|(source, _)| self.input(source))
            .find(|source| {
                source
                    .lookup()
                    .is_some_and(|lookup| !lookup.blocked_if_missing)
            })
    }

    /// Returns an input that may be missing, and without which a set that `input` matches is empty and
    /// blocks jobs.
    fn optional_source_of_blocking_set(&self, input: &Input) -> Option<&Input> {
        let InputRole::LookupSet(lookup) = &input.role else {
            return None;
        };
        lookup
            .matches
            .iter()
            .filter(|matched| lookup.blocks_jobs_without(matched.set))
            .filter_map(|matched| self.input(matched.set))
            .find_map(|set| self.optional_source_of_set(set))
    }

    /// Returns an input that may be missing, and without which `set` is empty.
    fn optional_source_of_set(&self, set: &Input) -> Option<&Input> {
        self.optional_source(set).or_else(|| {
            // A match only uses sets before it, so this ends.
            set.role
                .matches()
                .iter()
                .filter_map(|matched| self.input(matched.set))
                .find_map(|earlier| self.optional_source_of_set(earlier))
        })
    }

    /// Whether `next` reads a fact kind that this rule outputs.
    fn feeds(&self, next: &Self) -> bool {
        next.inputs
            .iter()
            .any(|input| self.output(input.kind).is_some())
    }
}

impl Schema {
    /// Declares a rule with a non-empty, unique name. Raise `implementation_version`, which starts at
    /// 1, when the host's code changes.
    pub fn add_rule(
        &mut self,
        name: &str,
        implementation_version: ImplementationVersion,
    ) -> Result<RuleId, DeclarationError> {
        let id = next_id("rule", name, self.rules.iter().map(|rule| &rule.name))?;
        if implementation_version.0 == 0 {
            return Err(DeclarationError::new(format!(
                "the version of rule '{name}' must be at least 1"
            )));
        }
        self.rules.push(Rule {
            name: name.to_owned(),
            implementation_version,
            outputs: Vec::new(),
            inputs: Vec::new(),
        });
        Ok(RuleId(id))
    }

    /// Declares that `rule` outputs facts of `kind`.
    pub fn add_output(
        &mut self,
        rule: RuleId,
        kind: KindId,
        cardinality: Cardinality,
    ) -> Result<(), DeclarationError> {
        let kind_name = self.require_kind_name(kind)?;
        let rule = self.require_rule_mut(rule)?;
        if rule.output(kind).is_some() {
            return Err(DeclarationError::new(format!(
                "rule '{}' outputs kind '{kind_name}' twice",
                rule.name
            )));
        }
        rule.outputs.push(Output { kind, cardinality });
        Ok(())
    }

    /// Declares the anchor of `rule`, which has one job for each current fact of `kind`.
    pub fn add_anchor(
        &mut self,
        rule: RuleId,
        name: &str,
        kind: KindId,
    ) -> Result<InputId, DeclarationError> {
        let declared = self.require_rule_mut(rule)?;
        if let Some((_, anchor)) = declared.anchor() {
            return Err(DeclarationError::new(format!(
                "rule '{}' already has the anchor '{}'",
                declared.name, anchor.name
            )));
        }
        self.add_input(rule, name, kind, InputRole::Anchor)
    }

    /// Declares that the jobs of `rule` search for one fact of `kind`. Without conditions, any fact
    /// matches. A job that finds none runs without it, unless [`Self::block_if_missing`] is called.
    pub fn add_lookup(
        &mut self,
        rule: RuleId,
        name: &str,
        kind: KindId,
    ) -> Result<InputId, DeclarationError> {
        self.add_input(rule, name, kind, InputRole::Lookup(Lookup::default()))
    }

    /// Declares that the jobs of `rule` read every fact of `kind` that matches. Without conditions, all
    /// of them match.
    pub fn add_lookup_set(
        &mut self,
        rule: RuleId,
        name: &str,
        kind: KindId,
    ) -> Result<InputId, DeclarationError> {
        self.add_input(rule, name, kind, InputRole::LookupSet(SetLookup::default()))
    }

    fn add_input(
        &mut self,
        rule: RuleId,
        name: &str,
        kind: KindId,
        found_by: InputRole,
    ) -> Result<InputId, DeclarationError> {
        self.require_kind_name(kind)?;
        let rule = self.require_rule_mut(rule)?;
        let what = format!("input of rule '{}'", rule.name);
        let id = next_id(&what, name, rule.inputs.iter().map(|input| &input.name))?;
        rule.inputs.push(Input {
            name: name.to_owned(),
            kind,
            role: found_by,
            projection: Projection::WholeFact,
        });
        Ok(InputId(id))
    }

    /// Adds a condition that the facts of a lookup or set must meet, besides those added before.
    pub fn add_condition(
        &mut self,
        rule: RuleId,
        input: InputId,
        condition: Condition,
    ) -> Result<(), DeclarationError> {
        let kind = self.kind_of_input(rule, input)?;
        match condition.value {
            SearchedValue::Constant(value) => condition.check_constant(kind, value)?,
            SearchedValue::Input(source, property) => {
                let source_kind = self.require_earlier_fact(rule, input, source)?;
                check_comparable((kind, condition.property), (source_kind, property))?;
            }
        }
        let input = self.require_input_mut(rule, input)?;
        match &mut input.role {
            InputRole::Lookup(lookup) => lookup.conditions.push(condition),
            InputRole::LookupSet(lookup) => lookup.conditions.push(condition),
            InputRole::Anchor => return Err(searches_nothing(input)),
        }
        Ok(())
    }

    /// Adds a check on an earlier fact. If it fails, the lookup finds nothing.
    pub fn add_null_check(
        &mut self,
        rule: RuleId,
        input: InputId,
        earlier: InputId,
        check: NullCheck,
    ) -> Result<(), DeclarationError> {
        check.check(self.require_earlier_fact(rule, input, earlier)?)?;
        let input = self.require_input_mut(rule, input)?;
        match &mut input.role {
            InputRole::Lookup(lookup) => lookup.null_checks.push((earlier, check)),
            InputRole::LookupSet(lookup) => lookup.null_checks.push((earlier, check)),
            InputRole::Anchor => return Err(searches_nothing(input)),
        }
        Ok(())
    }

    /// Adds a match that the facts of a set must meet, besides those added before.
    pub fn add_match(
        &mut self,
        rule: RuleId,
        input: InputId,
        matched: Match,
    ) -> Result<(), DeclarationError> {
        let kind = self.kind_of_input(rule, input)?;
        let set = self.require_earlier(rule, input, matched.set)?;
        if !matches!(set.role, InputRole::LookupSet(_)) {
            return Err(DeclarationError::new(format!(
                "a match can only compare with a set, but '{}' has one fact: add a condition",
                set.name
            )));
        }
        matched.check(kind, self.require_kind(set.kind)?)?;
        self.require_set_mut(rule, input)?.matches.push(matched);
        Ok(())
    }

    /// Declares which of several matches a lookup finds. Each later pick chooses among the facts that
    /// tie in all earlier ones.
    pub fn add_pick(
        &mut self,
        rule: RuleId,
        input: InputId,
        pick: Pick,
    ) -> Result<(), DeclarationError> {
        let kind = self.kind_of_input(rule, input)?;
        pick.check(kind)?;
        let lookup = self.require_lookup_mut(rule, input)?;
        if lookup
            .picks
            .iter()
            .any(|other| other.property == pick.property)
        {
            return Err(DeclarationError::new("a lookup picks by a property twice"));
        }
        lookup.picks.push(pick);
        Ok(())
    }

    /// Declares that a job is blocked while a lookup finds nothing.
    pub fn block_if_missing(
        &mut self,
        rule: RuleId,
        input: InputId,
    ) -> Result<(), DeclarationError> {
        self.require_lookup_mut(rule, input)?.blocked_if_missing = true;
        Ok(())
    }

    /// Declares that a job is blocked while a set is empty.
    pub fn block_if_empty(&mut self, rule: RuleId, input: InputId) -> Result<(), DeclarationError> {
        self.require_set_mut(rule, input)?.blocked_if_empty = true;
        Ok(())
    }

    /// Declares that a job is blocked by these jobs because of what a lookup or set may find, besides
    /// those that were declared before.
    pub fn block_by(
        &mut self,
        rule: RuleId,
        input: InputId,
        jobs: BlockingJobs,
    ) -> Result<(), DeclarationError> {
        let input = self.require_input_mut(rule, input)?;
        match &mut input.role {
            InputRole::Lookup(lookup) => lookup.blocked_by |= jobs,
            InputRole::LookupSet(lookup) => lookup.blocked_by |= jobs,
            InputRole::Anchor => return Err(searches_nothing(input)),
        }
        Ok(())
    }

    /// Declares that a job runs again only when one of these properties of what it reads changes.
    /// Without this, any change makes it run again.
    pub fn invalidate_when_any_of_these_change(
        &mut self,
        rule: RuleId,
        input: InputId,
        properties: &[PropertyId],
    ) -> Result<(), DeclarationError> {
        let kind = self.kind_of_input(rule, input)?;
        let projection = Projection::of_properties(kind, properties)?;
        self.set_projection(rule, input, projection)
    }

    /// Declares that a job does not run again when what it reads changes, as long as it exists.
    pub fn invalidate_only_by_existence(
        &mut self,
        rule: RuleId,
        input: InputId,
    ) -> Result<(), DeclarationError> {
        self.set_projection(rule, input, Projection::Existence)
    }

    fn set_projection(
        &mut self,
        rule: RuleId,
        input: InputId,
        projection: Projection,
    ) -> Result<(), DeclarationError> {
        let input = self.require_input_mut(rule, input)?;
        if input.projection != Projection::WholeFact {
            return Err(DeclarationError::new(format!(
                "what invalidates the input '{}' is already declared",
                input.name
            )));
        }
        input.projection = projection;
        Ok(())
    }

    /// Returns all declared rules in declaration order.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Returns the rule that `id` identifies.
    #[must_use]
    pub fn rule(&self, id: RuleId) -> Option<&Rule> {
        self.rules.get(id.index())
    }

    /// Returns all declared rules with their ids, in declaration order.
    pub fn rules_with_ids(&self) -> impl Iterator<Item = (RuleId, &Rule)> {
        // `add_rule` refuses more rules than there are ids, so none is left out.
        (0..=u32::MAX).map(RuleId).zip(&self.rules)
    }

    /// Looks up a rule id by name.
    #[must_use]
    pub fn rule_id(&self, name: &str) -> Option<RuleId> {
        self.rules_with_ids()
            .find(|(_, rule)| rule.name == name)
            .map(|(id, _)| id)
    }

    /// Returns the rules so that each comes after those that output what it reads. Fails if a fact
    /// kind depends on itself.
    pub fn rules_in_order(&self) -> Result<Vec<RuleId>, DeclarationError> {
        let mut waiting: Vec<(RuleId, &Rule)> = self.rules_with_ids().collect();
        let mut order = Vec::with_capacity(waiting.len());
        while !waiting.is_empty() {
            let next = waiting
                .iter()
                .position(|(_, rule)| !waiting.iter().any(|(_, other)| other.feeds(rule)))
                .ok_or_else(|| cycle_error(&waiting))?;
            order.push(waiting.remove(next).0);
        }
        Ok(order)
    }

    /// Returns the rules that output one of `kinds` and all rules that they depend on, also through
    /// others, in the order of [`Self::rules_in_order`].
    pub(crate) fn rules_for(&self, kinds: Vec<KindId>) -> Result<Vec<RuleId>, DeclarationError> {
        let mut needed_kinds = kinds;
        let mut rules = Vec::new();
        for id in self.rules_in_order()?.into_iter().rev() {
            let Some(rule) = self.rule(id) else {
                continue;
            };
            if needed_kinds.iter().any(|&kind| rule.output(kind).is_some()) {
                needed_kinds.extend(rule.inputs.iter().map(|input| input.kind));
                rules.push(id);
            }
        }
        rules.reverse();
        Ok(rules)
    }

    /// Returns a rule that outputs `kind`, or `None` if only the host records its facts.
    pub(crate) fn maker_of(&self, kind: KindId) -> Option<&Rule> {
        self.rules.iter().find(|rule| rule.output(kind).is_some())
    }

    pub(crate) fn validate_rules(&self) -> Result<(), DeclarationError> {
        if let Some(rule) = self.rules.iter().find(|rule| rule.outputs.is_empty()) {
            return Err(DeclarationError::new(format!(
                "rule '{}' outputs no fact kind",
                rule.name
            )));
        }
        for rule in &self.rules {
            rule.validate_lookups()?;
        }
        self.rules_in_order()?;
        Ok(())
    }

    /// Returns the kind of the facts that an input reads.
    pub fn kind_of_input(&self, rule: RuleId, input: InputId) -> Result<&Kind, DeclarationError> {
        self.require_kind(self.require_input(rule, input)?.kind)
    }

    fn require_input(&self, rule: RuleId, input: InputId) -> Result<&Input, DeclarationError> {
        let rule = self
            .rule(rule)
            .ok_or_else(|| DeclarationError::new(format!("unknown rule id: {}", rule.0)))?;
        rule.input(input).ok_or_else(|| {
            DeclarationError::new(format!("rule '{}' has no input {}", rule.name, input.0))
        })
    }

    fn require_earlier(
        &self,
        rule: RuleId,
        input: InputId,
        earlier: InputId,
    ) -> Result<&Input, DeclarationError> {
        if earlier.0 >= input.0 {
            return Err(DeclarationError::new(
                "an input can only search with the inputs declared before it",
            ));
        }
        self.require_input(rule, earlier)
    }

    /// Returns the kind of the one fact that `earlier` finds.
    fn require_earlier_fact(
        &self,
        rule: RuleId,
        input: InputId,
        earlier: InputId,
    ) -> Result<&Kind, DeclarationError> {
        let earlier = self.require_earlier(rule, input, earlier)?;
        if matches!(earlier.role, InputRole::LookupSet(_)) {
            return Err(DeclarationError::new(format!(
                "a condition cannot compare with '{}', which is a set: add a match",
                earlier.name
            )));
        }
        self.require_kind(earlier.kind)
    }

    pub(crate) fn require_kind(&self, kind: KindId) -> Result<&Kind, DeclarationError> {
        self.kind(kind)
            .ok_or_else(|| DeclarationError::new(format!("unknown kind id: {}", kind.0)))
    }

    fn require_kind_name(&self, kind: KindId) -> Result<String, DeclarationError> {
        Ok(self.require_kind(kind)?.name.clone())
    }

    fn require_rule_mut(&mut self, rule: RuleId) -> Result<&mut Rule, DeclarationError> {
        self.rules
            .get_mut(rule.index())
            .ok_or_else(|| DeclarationError::new(format!("unknown rule id: {}", rule.0)))
    }

    fn require_input_mut(
        &mut self,
        rule: RuleId,
        input: InputId,
    ) -> Result<&mut Input, DeclarationError> {
        let rule = self.require_rule_mut(rule)?;
        rule.inputs.get_mut(input.index()).ok_or_else(|| {
            DeclarationError::new(format!("rule '{}' has no input {}", rule.name, input.0))
        })
    }

    fn require_lookup_mut(
        &mut self,
        rule: RuleId,
        input: InputId,
    ) -> Result<&mut Lookup, DeclarationError> {
        let input = self.require_input_mut(rule, input)?;
        match &mut input.role {
            InputRole::Lookup(lookup) => Ok(lookup),
            InputRole::Anchor | InputRole::LookupSet(_) => Err(DeclarationError::new(format!(
                "the input '{}' does not search for one fact",
                input.name
            ))),
        }
    }

    fn require_set_mut(
        &mut self,
        rule: RuleId,
        input: InputId,
    ) -> Result<&mut SetLookup, DeclarationError> {
        let input = self.require_input_mut(rule, input)?;
        match &mut input.role {
            InputRole::LookupSet(lookup) => Ok(lookup),
            InputRole::Anchor | InputRole::Lookup(_) => Err(DeclarationError::new(format!(
                "the input '{}' is not a set",
                input.name
            ))),
        }
    }
}

fn searches_nothing(anchor: &Input) -> DeclarationError {
    DeclarationError::new(format!(
        "the input '{}' is an anchor and not a lookup",
        anchor.name
    ))
}

/// Names the rules of a cycle. Each rule in `waiting` reads what another one of them outputs.
fn cycle_error(waiting: &[(RuleId, &Rule)]) -> DeclarationError {
    let mut path: Vec<&(RuleId, &Rule)> = waiting.first().into_iter().collect();
    // Walking from each rule to one before it must come back to a rule after at most one step for
    // each of them.
    for _ in waiting {
        let Some((_, last)) = path.last() else {
            break;
        };
        let Some(previous) = waiting.iter().find(|(_, rule)| rule.feeds(last)) else {
            break;
        };
        if let Some(start) = path.iter().position(|(id, _)| *id == previous.0) {
            path.drain(..start);
            break;
        }
        path.push(previous);
    }
    path.reverse();
    let names: Vec<String> = path
        .iter()
        .map(|(_, rule)| format!("'{}'", rule.name))
        .collect();
    DeclarationError::new(format!(
        "a fact kind depends on itself through these rules: {}",
        names.join(", ")
    ))
}
