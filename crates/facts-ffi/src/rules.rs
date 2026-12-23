//! Declaring rules and finding them by name or order.

use std::mem::MaybeUninit;

use facts_core::{Cardinality, KindId, RuleId, Schema};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsEngine, get_engine};
use crate::schema::FactsSchema;
use crate::types::{read_enum, text_as_str};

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

/// @brief Declares a rule on `schema`. It has one job for each fact of its anchor, or one job per
/// partition if it gets no anchor. It needs at least one output.
/// @param schema Schema to update.
/// @param name Rule name as UTF-8.
/// @param implementation_version Version of the host's code for the jobs, at least 1. All jobs run
/// again when it differs from the version that they ran with.
/// @param[out] rule Receives the rule number assigned in declaration order.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `name` is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `name` is empty or already declared, or
/// `implementation_version` is 0.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_rule(
    schema: Option<&mut FactsSchema>,
    name: FactsText,
    implementation_version: u32,
    rule: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let rule = rule.ok_or_else(|| Failure::invalid_argument("`rule` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name = unsafe { read_name(name) }?;
        rule.write(schema.inner.add_rule(name, implementation_version)?.0);
        Ok(())
    })
}

/// @brief Declares a fact kind that the jobs of a rule output. The host can no longer record facts of
/// that kind itself.
/// @param schema Schema to update.
/// @param rule Rule number.
/// @param kind Kind number.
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
    rule: u32,
    kind: u32,
    cardinality: MaybeUninit<FactsCardinality>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        // SAFETY: C callers pass a number.
        let cardinality = unsafe { read_enum(&cardinality) }?;
        schema
            .inner
            .add_output(RuleId(rule), KindId(kind), cardinality.into())?;
        Ok(())
    })
}

/// @brief Declares an input that the jobs of a rule read.
/// @param schema Schema to update.
/// @param rule Rule number.
/// @param name Input name as UTF-8.
/// @param kind Kind number.
/// @param role How a job finds the facts of the input. A rule has at most one anchor.
/// @param[out] input Receives the input number, counted for each rule in declaration order.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `name` is invalid UTF-8, or `role` is
/// unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `rule` or `kind` is unknown, `name` is empty, or the rule
/// already has an anchor.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[expect(
    clippy::similar_names,
    reason = "`rule` and `role` are what C callers know them as"
)]
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_rule_add_input(
    schema: Option<&mut FactsSchema>,
    rule: u32,
    name: FactsText,
    kind: u32,
    role: MaybeUninit<FactsInputRole>,
    input: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let input = input.ok_or_else(|| Failure::invalid_argument("`input` is NULL"))?;
        // SAFETY: C callers pass a number.
        let role = unsafe { read_enum(&role) }?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name = unsafe { read_name(name) }?;
        let id = match role {
            FactsInputRole::FactsAnchor => {
                schema.inner.add_anchor(RuleId(rule), name, KindId(kind))?
            }
        };
        input.write(id.0);
        Ok(())
    })
}

/// @brief Finds the number of a rule by name.
/// @param engine Open engine handle.
/// @param name Rule name as UTF-8.
/// @param[out] rule Receives the rule number.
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
    rule: Option<&mut MaybeUninit<u32>>,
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
        rule.write(id.0);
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
/// @param[out] rule Receives the rule number.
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
    rule: Option<&mut MaybeUninit<u32>>,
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
        rule.write(id.0);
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
