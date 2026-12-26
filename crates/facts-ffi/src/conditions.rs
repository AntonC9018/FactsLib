//! Declaring what the facts of an input must be like.

use std::mem::MaybeUninit;

use facts_core::{
    Comparison, Condition, Fingerprint, InputId, Match, MatchBlocks, MatchCondition, NullCheck,
    SearchedValue, Value,
};

use crate::compared::{
    WithId, compared_fingerprint, compared_hash, compared_integer, compared_text,
    compared_timestamp,
};
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure, read_list};
use crate::guard;
use crate::schema::FactsSchema;
use crate::types::{FactsHash, FactsInputId, FactsPropertyId, FactsTimestamp, read_enum};

/// How a condition compares two values. A missing value equals only another missing one.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsComparison {
    FactsEqual = 1,
    FactsNotEqual = 2,
}

impl TryFrom<u32> for FactsComparison {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsEqual),
            2 => Ok(Self::FactsNotEqual),
            _ => Err("Unknown `comparison` value"),
        }
    }
}

impl From<FactsComparison> for Comparison {
    fn from(value: FactsComparison) -> Self {
        match value {
            FactsComparison::FactsEqual => Self::Equal,
            FactsComparison::FactsNotEqual => Self::NotEqual,
        }
    }
}

/// What a condition compares.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsCondition {
    /// The lookup or set lookup that the condition is for.
    pub input: FactsInputId,
    /// A property of the fact to find.
    pub property: FactsPropertyId,
    pub comparison: MaybeUninit<FactsComparison>,
}

/// When a match blocks a job.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsMatchBlocks {
    FactsMatchBlocksNever = 0,
    /// A fact of the set has no match in what the job reads, and none of its compared properties is
    /// missing.
    FactsMatchBlocksIfUnmatched = 1,
    /// A fact of the set has no match in what the job reads, or one of its compared properties is
    /// missing.
    FactsMatchBlocksIfNullOrUnmatched = 2,
}

impl TryFrom<u32> for FactsMatchBlocks {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsMatchBlocksNever),
            1 => Ok(Self::FactsMatchBlocksIfUnmatched),
            2 => Ok(Self::FactsMatchBlocksIfNullOrUnmatched),
            _ => Err("Unknown `blocks` value"),
        }
    }
}

impl From<FactsMatchBlocks> for MatchBlocks {
    fn from(value: FactsMatchBlocks) -> Self {
        match value {
            FactsMatchBlocks::FactsMatchBlocksNever => Self::Never,
            FactsMatchBlocks::FactsMatchBlocksIfUnmatched => Self::IfUnmatched,
            FactsMatchBlocks::FactsMatchBlocksIfNullOrUnmatched => Self::IfNullOrUnmatched,
        }
    }
}

/// Compares a property of the fact to find with one of a fact of the set.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsMatchCondition {
    pub property: FactsPropertyId,
    pub comparison: MaybeUninit<FactsComparison>,
    pub set_property: FactsPropertyId,
}

/// Requires that an optional property of a fact of the set is missing, or that it is not. If this
/// fails, nothing belongs to that fact.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsMatchNullCheck {
    pub set_property: FactsPropertyId,
    /// `FACTS_EQUAL` if the value must be missing, else `FACTS_NOT_EQUAL`.
    pub comparison: MaybeUninit<FactsComparison>,
}

/// When a fact belongs to a fact of an earlier set.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsMatch {
    /// A set lookup of the same rule, declared before.
    pub set: FactsInputId,
    /// One fact of the set must meet all of them. There must be at least one.
    pub conditions: *const FactsMatchCondition,
    pub condition_count: usize,
    /// Checks of the same fact of the set. May be NULL if there are none.
    pub null_checks: *const FactsMatchNullCheck,
    pub null_check_count: usize,
    pub blocks: MaybeUninit<FactsMatchBlocks>,
}

/// @brief Compares a property of the facts that a lookup searches for with a property of the fact
/// that the job reads for an earlier input. They must meet all declared conditions. If the earlier
/// input found nothing, the lookup finds nothing.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param source_input Anchor or lookup of the same rule, declared before the input of `condition`.
/// @param source_property Property of the fact of `source_input`. It must have the type of the
/// property of `condition`, and both must keep only a hash, or neither.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or the comparison is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION The input of `condition` is unknown or no lookup,
/// `source_input` is a set, of another rule or not declared before it, or a property is unknown or
/// cannot be compared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_input(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    source_input: FactsInputId,
    source_property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let (schema, condition) = require_condition(schema, condition)?;
        let source = input_of_same_rule(condition.input, source_input, "`source_input`")?;
        let value = SearchedValue::Input(source, source_property.into());
        condition.add_to(schema, value)
    })
}

/// @brief Compares an optional property of the facts that a lookup searches for with a missing
/// value. They must meet all declared conditions.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or the comparison is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup, or
/// `condition.property` is unknown or not optional.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_missing(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let (schema, condition) = require_condition(schema, condition)?;
        condition.add_to(schema, SearchedValue::Constant(None))
    })
}

/// @brief Requires that an optional property of the fact of an earlier input is missing, or that it is
/// not. If this fails, or there is no such fact, the lookup finds nothing.
/// @param schema Schema to update.
/// @param input Input id of a lookup or a set lookup.
/// @param source_input Anchor or lookup of the same rule, declared before `input`.
/// @param source_property Optional property of the fact of `source_input`.
/// @param comparison `FACTS_EQUAL` if the value must be missing, else `FACTS_NOT_EQUAL`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL or `comparison` is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup, `source_input` is a set,
/// of another rule or not declared before it, or `source_property` is unknown or not optional.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_earlier_missing(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    source_input: FactsInputId,
    source_property: FactsPropertyId,
    comparison: MaybeUninit<FactsComparison>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let source = input_of_same_rule(input, source_input, "`source_input`")?;
        let check = null_check(source_property, comparison)?;
        schema
            .inner
            .add_null_check(input.rule.into(), InputId(input.number), source, check)?;
        Ok(())
    })
}

/// @brief Compares an integer or boolean property of the facts that a lookup searches for with a
/// value. They must meet all declared conditions.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, comparison, property, type, or boolean value.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_integer(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    value: i64,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, condition, error, |property| {
        compared_integer(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for a timestamp property.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param value Timestamp value.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, comparison, property, or type.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_timestamp(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    value: FactsTimestamp,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, condition, error, |property| {
        compared_timestamp(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for a text or bytes property.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param value UTF-8 text for a text property, or arbitrary bytes for a bytes property. Read
/// during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, comparison, property, type, or UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_text(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, condition, error, |property| {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        unsafe { compared_text(property, value) }
    })
}

/// @brief Like `facts_input_where_integer`, but for a property that keeps only a hash, or a file
/// property, whose content it compares.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param value Hash to compare with. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, comparison, property, or type.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_hash(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    value: Option<&FactsHash>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, condition, error, |property| {
        compared_hash(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for the fingerprint of a text or bytes
/// property.
/// @param schema Schema to update.
/// @param condition What to compare. Read during the call only.
/// @param value Fingerprint bytes, at most 32. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, comparison, property, type, or length over 32.
/// @retval FACTS_ERROR_INVALID_DECLARATION `condition.input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_fingerprint(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, condition, error, |property| {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        unsafe { compared_fingerprint(property, value) }
    })
}

/// @brief Requires that each fact of a set lookup belongs to a fact of an earlier set. If it is called
/// several times, each match can be met by another fact.
/// @param schema Schema to update.
/// @param input Input id of a set lookup.
/// @param match The match. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, a value of an enum is unknown, or a list is
/// too long for the memory of a process.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` or `match.set` is unknown or no set lookup, the set
/// is of another rule or not declared before `input`, there are no conditions, or a property is
/// unknown or cannot be compared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
///
/// # Safety
/// The lists of `match` must be NULL or have as many readable items as their counts say.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_input_match(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    r#match: Option<&FactsMatch>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let declared = r#match.ok_or_else(|| Failure::invalid_argument("`match` is NULL"))?;
        // SAFETY: forwarded from caller.
        let conditions = unsafe {
            read_list(
                declared.conditions,
                declared.condition_count,
                "`match.conditions` is NULL",
            )
        }?;
        // SAFETY: forwarded from caller.
        let null_checks = unsafe {
            read_list(
                declared.null_checks,
                declared.null_check_count,
                "`match.null_checks` is NULL",
            )
        }?;
        let matched = Match {
            set: input_of_same_rule(input, declared.set, "`match.set`")?,
            conditions: conditions
                .iter()
                .map(|condition| {
                    Ok(MatchCondition {
                        property: condition.property.into(),
                        // SAFETY: C callers pass a number.
                        comparison: unsafe { read_enum(&condition.comparison) }?.into(),
                        set_property: condition.set_property.into(),
                    })
                })
                .collect::<Result<_, Failure>>()?,
            null_checks: null_checks
                .iter()
                .map(|check| null_check(check.set_property, check.comparison))
                .collect::<Result<_, _>>()?,
            // SAFETY: C callers pass a number.
            blocks: unsafe { read_enum(&declared.blocks) }?.into(),
        };
        schema
            .inner
            .add_match(input.rule.into(), InputId(input.number), matched)?;
        Ok(())
    })
}

/// A [`FactsCondition`] whose comparison was read.
struct ReadCondition {
    input: FactsInputId,
    property: FactsPropertyId,
    comparison: Comparison,
}

impl ReadCondition {
    fn add_to(self, schema: &mut FactsSchema, value: SearchedValue) -> Result<(), Failure> {
        let condition = Condition {
            property: self.property.into(),
            comparison: self.comparison,
            value,
        };
        schema.inner.add_condition(
            self.input.rule.into(),
            InputId(self.input.number),
            condition,
        )?;
        Ok(())
    }
}

fn require_condition<'a>(
    schema: Option<&'a mut FactsSchema>,
    condition: Option<&FactsCondition>,
) -> Result<(&'a mut FactsSchema, ReadCondition), Failure> {
    let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
    let condition = condition.ok_or_else(|| Failure::invalid_argument("`condition` is NULL"))?;
    let condition = ReadCondition {
        input: condition.input,
        property: condition.property,
        // SAFETY: C callers pass a number.
        comparison: unsafe { read_enum(&condition.comparison) }?.into(),
    };
    Ok((schema, condition))
}

/// Compares the property of `condition` with the value that `read` returns.
fn where_constant<'a>(
    schema: Option<&mut FactsSchema>,
    condition: Option<&FactsCondition>,
    error: Option<&mut MaybeUninit<FactsError>>,
    read: impl FnOnce(WithId<'_>) -> Result<Value<'a>, Failure>,
) -> FactsErrorCode {
    guard::call(error, || {
        let (schema, condition) = require_condition(schema, condition)?;
        let property = condition.property;
        let declared = schema
            .inner
            .kind_of_input(condition.input.rule.into(), InputId(condition.input.number))?
            .property(property.into())
            .ok_or_else(|| Failure::invalid_property("Property index is out of range", property))?;
        let value = Fingerprint::of(read((property, declared))?)
            .ok_or_else(|| Failure::internal("a condition has no value".to_owned()))?;
        condition.add_to(schema, SearchedValue::Constant(Some(value)))
    })
}

/// Returns the number of `other`, which `name` calls in errors.
fn input_of_same_rule(
    input: FactsInputId,
    other: FactsInputId,
    name: &str,
) -> Result<InputId, Failure> {
    if other.rule != input.rule {
        return Err(Failure::invalid_declaration(format!(
            "{name} is of another rule than the input"
        )));
    }
    Ok(InputId(other.number))
}

fn null_check(
    property: FactsPropertyId,
    comparison: MaybeUninit<FactsComparison>,
) -> Result<NullCheck, Failure> {
    // SAFETY: C callers pass a number.
    let comparison = unsafe { read_enum(&comparison) }?;
    Ok(NullCheck {
        property: property.into(),
        is_null: comparison == FactsComparison::FactsEqual,
    })
}
