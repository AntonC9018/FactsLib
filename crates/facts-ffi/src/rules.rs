//! Declaring rules and finding them by name or order.

use std::mem::MaybeUninit;

use facts_core::{
    Cardinality, Condition, Fingerprint, InputId, Pick, PickOrder, Property, PropertyId, Schema,
    SearchedValue, Value,
};

use crate::compared::{
    compared_fingerprint, compared_hash, compared_integer, compared_text, compared_timestamp,
};
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure, read_list};
use crate::guard;
use crate::handles::{FactsEngine, get_engine};
use crate::schema::FactsSchema;
use crate::types::{
    FactsHash, FactsInputId, FactsKindId, FactsPropertyId, FactsPropertyIds, FactsRuleId,
    FactsTimestamp, read_declared_name, read_enum, text_as_str,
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

/// How a job finds the facts of an input.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsInputRole {
    /// The rule has one job for each fact of the kind, and the job reads that fact.
    FactsAnchor = 1,
    /// The job searches for one fact, which must meet the conditions of `facts_input_where_input` and
    /// the functions after it. Any fact matches a lookup without conditions.
    FactsLookup = 2,
}

impl TryFrom<u32> for FactsInputRole {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsAnchor),
            2 => Ok(Self::FactsLookup),
            _ => Err("Unknown `role` value"),
        }
    }
}

/// Which of several matches a lookup finds, by the value of a property.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsPickOrder {
    /// The one with the least value.
    FactsPickMin = 1,
    /// The one with the greatest value.
    FactsPickMax = 2,
}

impl TryFrom<u32> for FactsPickOrder {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsPickMin),
            2 => Ok(Self::FactsPickMax),
            _ => Err("Unknown `order` value"),
        }
    }
}

impl From<FactsPickOrder> for PickOrder {
    fn from(value: FactsPickOrder) -> Self {
        match value {
            FactsPickOrder::FactsPickMin => Self::Min,
            FactsPickOrder::FactsPickMax => Self::Max,
        }
    }
}

/// What an input lacks while a job waits instead of running.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsBlockedIf {
    /// The lookup finds nothing.
    FactsBlockedIfMissing = 1,
}

impl TryFrom<u32> for FactsBlockedIf {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsBlockedIfMissing),
            _ => Err("Unknown `condition` value"),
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
/// it is a second anchor.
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
        let add = match unsafe { read_enum(&declaration.role) }? {
            FactsInputRole::FactsAnchor => Schema::add_anchor,
            FactsInputRole::FactsLookup => Schema::add_lookup,
        };
        let id = add(
            &mut schema.inner,
            rule.into(),
            name,
            declaration.kind.into(),
        )?;
        input.write(FactsInputId { rule, number: id.0 });
        Ok(())
    })
}

/// @brief Declares that a property of the fact that a lookup searches for must equal a property of
/// the fact that the job reads for an earlier input. The fact must meet all declared conditions. If a
/// value is missing, or the earlier input found nothing, the lookup finds nothing.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param source_input Input of the same rule, declared before `input`.
/// @param source_property Property of the fact of `source_input`. It must have the type of
/// `property`, and both must keep only a hash, or neither.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup, `source_input` is of
/// another rule or not declared before it, or a property is unknown or cannot be compared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_input(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    source_input: FactsInputId,
    source_property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        if source_input.rule != input.rule {
            return Err(Failure::invalid_declaration(
                "`source_input` is of another rule than `input`".to_owned(),
            ));
        }
        let condition = Condition {
            property: property.into(),
            equals: SearchedValue::Input(InputId(source_input.number), source_property.into()),
        };
        schema
            .inner
            .add_condition(input.rule.into(), InputId(input.number), condition)?;
        Ok(())
    })
}

/// @brief Declares that an integer or boolean property of the fact that a lookup searches for must
/// equal a value. The fact must meet all declared conditions.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or boolean value.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_integer(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    value: i64,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, input, property, error, |property| {
        compared_integer(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for a timestamp property.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param value Timestamp value.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_timestamp(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    value: FactsTimestamp,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, input, property, error, |property| {
        compared_timestamp(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for a text or bytes property.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param value UTF-8 text for a text property, or arbitrary bytes for a bytes property. Read
/// during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_text(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, input, property, error, |property| {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        unsafe { compared_text(property, value) }
    })
}

/// @brief Like `facts_input_where_integer`, but for a property that keeps only a hash, or a file
/// property, whose content it compares.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param value Hash to compare with. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_hash(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    value: Option<&FactsHash>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, input, property, error, |property| {
        compared_hash(property, value)
    })
}

/// @brief Like `facts_input_where_integer`, but for the fingerprint of a text or bytes
/// property.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param property Property of the searched fact.
/// @param value Fingerprint bytes, at most 32. Read during the call only.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or length over 32.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_where_fingerprint(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    where_constant(schema, input, property, error, |property| {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        unsafe { compared_fingerprint(property, value) }
    })
}

/// Adds the condition that `property` equals the value that `read` returns.
fn where_constant<'a>(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
    read: impl FnOnce((FactsPropertyId, &Property)) -> Result<Value<'a>, Failure>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let (rule, input) = (input.rule.into(), InputId(input.number));
        let declared = schema
            .inner
            .kind_of_input(rule, input)?
            .property(property.into())
            .ok_or_else(|| Failure::invalid_property("Property index is out of range", property))?;
        let value = Fingerprint::of(read((property, declared))?)
            .ok_or_else(|| Failure::internal("a condition has no value".to_owned()))?;
        let condition = Condition {
            property: property.into(),
            equals: SearchedValue::Constant(value),
        };
        schema.inner.add_condition(rule, input, condition)?;
        Ok(())
    })
}

/// @brief Declares which of several matches a lookup finds. Each later call decides between the facts
/// that tie in all earlier ones. A missing value loses to any other. If several facts are left, the
/// job fails.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param order Whether the least or the greatest value wins.
/// @param property Integer or timestamp property of the searched fact.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL or `order` is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup, or `property` is unknown,
/// of another type, or picked by already.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_pick(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    order: MaybeUninit<FactsPickOrder>,
    property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let pick = Pick {
            // SAFETY: C callers pass a number.
            order: unsafe { read_enum(&order) }?.into(),
            property: property.into(),
        };
        schema
            .inner
            .add_pick(input.rule.into(), InputId(input.number), pick)?;
        Ok(())
    })
}

/// @brief Declares that a job waits while an input lacks something. Without this, a job runs also if a
/// lookup finds nothing.
/// @param schema Schema to update.
/// @param input Input id of a lookup.
/// @param condition What the input lacks.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL or `condition` is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION `input` is unknown or no lookup.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_blocked_if(
    schema: Option<&mut FactsSchema>,
    input: FactsInputId,
    condition: MaybeUninit<FactsBlockedIf>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        // SAFETY: C callers pass a number.
        match unsafe { read_enum(&condition) }? {
            FactsBlockedIf::FactsBlockedIfMissing => schema
                .inner
                .block_if_missing(input.rule.into(), InputId(input.number))?,
        }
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
