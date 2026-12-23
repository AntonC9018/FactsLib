//! Declaring rules and finding them by name or order.

use std::mem::MaybeUninit;

use facts_core::{Cardinality, InputId, PropertyId, Schema};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure, read_list};
use crate::guard;
use crate::handles::{FactsEngine, get_engine};
use crate::schema::FactsSchema;
use crate::types::{
    FactsInputId, FactsKindId, FactsPropertyIds, FactsRuleId, read_declared_name, read_enum,
    text_as_str,
};

/// How many facts of a kind a job outputs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsCardinality {
    FactsOne = 1,
    /// One or none.
    FactsOptional = 2,
    /// Any number, also none.
    FactsMany = 3,
}

impl TryFrom<u32> for FactsCardinality {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsOne),
            2 => Ok(Self::FactsOptional),
            3 => Ok(Self::FactsMany),
            _ => Err("Unknown `cardinality` value"),
        }
    }
}

impl From<FactsCardinality> for Cardinality {
    fn from(value: FactsCardinality) -> Self {
        match value {
            FactsCardinality::FactsOne => Self::One,
            FactsCardinality::FactsOptional => Self::Optional,
            FactsCardinality::FactsMany => Self::Many,
        }
    }
}

/// How a job finds the facts of an input. The engine has no lookups yet, and refuses their numbers
/// like any unknown one.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsInputRole {
    /// The rule has one job for each fact of the kind, and the job reads that fact.
    FactsAnchor = 1,
}

impl TryFrom<u32> for FactsInputRole {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsAnchor),
            _ => Err("Unknown `role` value"),
        }
    }
}

/// A rule to declare.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsRuleDeclaration {
    /// Name as UTF-8.
    pub name: FactsText,
    /// Version of the host's code for the jobs, at least 1. All jobs run again when it differs from
    /// the version that they ran with.
    pub implementation_version: u32,
}

/// An input to declare.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsInputDeclaration {
    /// Name as UTF-8.
    pub name: FactsText,
    /// The kind of the facts that the jobs read.
    pub kind: FactsKindId,
    /// How a job finds the facts. A rule has at most one anchor.
    pub role: MaybeUninit<FactsInputRole>,
}

/// @brief Declares a rule on `schema`. It has one job for each fact of its anchor, or one job per
/// partition if it gets no anchor. It needs at least one output.
/// @param schema Schema to update.
/// @param declaration The rule. Read during the call only.
/// @param[out] rule Receives the id of the rule.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or the name is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION The name is empty or already declared, or
/// `implementation_version` is 0.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_rule(
    schema: Option<&mut FactsSchema>,
    declaration: Option<&FactsRuleDeclaration>,
    rule: Option<&mut MaybeUninit<FactsRuleId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let rule = rule.ok_or_else(|| Failure::invalid_argument("`rule` is NULL"))?;
        let declaration =
            declaration.ok_or_else(|| Failure::invalid_argument("`declaration` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name = unsafe { read_declared_name(declaration.name) }?;
        let id = schema
            .inner
            .add_rule(name, declaration.implementation_version)?;
        rule.write(id.into());
        Ok(())
    })
}

/// @brief Declares a fact kind that the jobs of a rule output. The host can no longer record facts of
/// that kind itself.
/// @param schema Schema to update.
/// @param rule Rule id.
/// @param kind Kind id.
/// @param cardinality How many facts of the kind each job outputs.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL or `cardinality` is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `rule` or `kind` is unknown, or the rule outputs `kind`
/// already.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_add_output(
    schema: Option<&mut FactsSchema>,
    rule: FactsRuleId,
    kind: FactsKindId,
    cardinality: MaybeUninit<FactsCardinality>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        // SAFETY: C callers pass a number.
        let cardinality = unsafe { read_enum(&cardinality) }?;
        schema
            .inner
            .add_output(rule.into(), kind.into(), cardinality.into())?;
        Ok(())
    })
}

/// @brief Declares an input that the jobs of a rule read. A job runs again when anything changes in
/// what it reads, unless `facts_input_invalidated_when_any_of_these_change` or
/// `facts_input_invalidated_only_by_existence` is called.
/// @param schema Schema to update.
/// @param rule Rule id.
/// @param declaration The input. Read during the call only.
/// @param[out] input Receives the id of the input.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, the name is invalid UTF-8, or the role
/// is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION The rule or the kind is unknown, the name is empty, or
/// the rule already has an anchor.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_add_input(
    schema: Option<&mut FactsSchema>,
    rule: FactsRuleId,
    declaration: Option<&FactsInputDeclaration>,
    input: Option<&mut MaybeUninit<FactsInputId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let input = input.ok_or_else(|| Failure::invalid_argument("`input` is NULL"))?;
        let declaration =
            declaration.ok_or_else(|| Failure::invalid_argument("`declaration` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name = unsafe { read_declared_name(declaration.name) }?;
        // SAFETY: C callers pass a number.
        let id = match unsafe { read_enum(&declaration.role) }? {
            FactsInputRole::FactsAnchor => {
                schema
                    .inner
                    .add_anchor(rule.into(), name, declaration.kind.into())?
            }
        };
        input.write(FactsInputId { rule, number: id.0 });
        Ok(())
    })
}

/// @brief Declares that a job runs again only when one of these properties of what it reads for an
/// input changes. It may read the others, but its result must not depend on them.
/// @param schema Schema to update.
/// @param input Input id.
/// @param properties Properties of the input's kind, at least one. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` or a property is unknown, there are no
/// properties, one is given twice, or what invalidates `input` is already declared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
///
/// # Safety
/// If `properties.count > 0`, `properties.items` must be NULL or point to `properties.count` readable
/// ids.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_input_invalidated_when_any_of_these_change(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    properties: FactsPropertyIds,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        // SAFETY: forwarded from caller.
        let properties = unsafe {
            read_list(
                properties.items,
                properties.count,
                "`properties.items` is NULL",
            )
        }?;
        let properties: Vec<PropertyId> = properties.iter().map(|&id| id.into()).collect();
        schema.inner.invalidate_when_any_of_these_change(
            input.rule.into(),
            InputId(input.number),
            &properties,
        )?;
        Ok(())
    })
}

/// @brief Declares that a job does not run again when what it reads for an input changes, as long as
/// it exists. The job may read it, but its result must depend on nothing but its key.
/// @param schema Schema to update.
/// @param input Input id.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown, or what invalidates it is already
/// declared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_invalidated_only_by_existence(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        schema
            .inner
            .invalidate_only_by_existence(input.rule.into(), InputId(input.number))?;
        Ok(())
    })
}

/// @brief Finds the id of a rule by name.
/// @param engine Open engine handle.
/// @param name Rule name as UTF-8.
/// @param[out] rule Receives the rule id.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `name` is invalid UTF-8 or unknown.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_id(
    engine: FactsEngine,
    name: FactsText,
    rule: Option<&mut MaybeUninit<FactsRuleId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let rule = rule.ok_or_else(|| Failure::invalid_argument("`rule` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name = unsafe { read_name(name) }?;
        let id = with_schema(engine, "facts_rule_id", |schema| {
            schema
                .rule_id(name)
                .ok_or_else(|| Failure::invalid_argument("Unknown rule name"))
        })?;
        rule.write(id.into());
        Ok(())
    })
}

/// @brief Counts the declared rules.
/// @param engine Open engine handle.
/// @param[out] count Receives the number of rules.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_count(
    engine: FactsEngine,
    count: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let count = count.ok_or_else(|| Failure::invalid_argument("`count` is NULL"))?;
        let rules = with_schema(engine, "facts_rule_count", |schema| {
            u32::try_from(schema.rules().len())
                .map_err(|err| Failure::internal(format!("too many rules: {err}")))
        })?;
        count.write(rules);
        Ok(())
    })
}

/// @brief Finds the rule at a position in dependency order: each comes after the rules that output
/// what it reads.
/// @param engine Open engine handle.
/// @param position Position, less than `facts_rule_count`.
/// @param[out] rule Receives the rule id.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `position` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_at(
    engine: FactsEngine,
    position: u32,
    rule: Option<&mut MaybeUninit<FactsRuleId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let rule = rule.ok_or_else(|| Failure::invalid_argument("`rule` is NULL"))?;
        let id = with_schema(engine, "facts_rule_at", |schema| {
            let rules = schema.rules_in_order()?;
            usize::try_from(position)
                .ok()
                .and_then(|index| rules.get(index).copied())
                .ok_or_else(|| Failure::invalid_argument("`position` is out of range"))
        })?;
        rule.write(id.into());
        Ok(())
    })
}

/// Runs `read` as the C call `name`.
fn with_schema<T>(
    engine: FactsEngine,
    name: &'static str,
    read: impl FnOnce(&Schema) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let handle = get_engine(engine)?;
    handle.run(name, |stopped| {
        read(handle.lock_state(stopped)?.engine()?.schema())
    })
}

/// # Safety
/// `name` must be readable for `'a`.
unsafe fn read_name<'a>(name: FactsText) -> Result<&'a str, Failure> {
    // SAFETY: forwarded from caller.
    unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }
}
