//! Schema declaration functions for the C ABI.

use std::mem::MaybeUninit;

use facts_core::{KindId, Property, PropertyRole, Schema};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::types::{FACTS_PARTITION_KEY, FactsKeep, FactsPropertyFlags, FactsType, text_as_str};

/// Schema declarations owned by the caller and freed with `facts_schema_free`.
pub struct FactsSchema {
    pub(crate) inner: Schema,
}

impl std::fmt::Debug for FactsSchema {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsSchema")
            .finish_non_exhaustive()
    }
}

/// @brief Creates an empty schema declaration object.
/// @param[out] schema Receives the new schema pointer. Caller frees it with `facts_schema_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_create(
    schema: Option<&mut MaybeUninit<*mut FactsSchema>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let created = Box::new(FactsSchema {
            inner: Schema::default(),
        });
        schema.write(Box::into_raw(created));
        Ok(())
    })
}

/// @brief Frees a schema created by `facts_schema_create`. Passing NULL does nothing.
/// @param schema Schema to free, or NULL.
///
/// # Safety
/// `schema` must be NULL or a live pointer returned by `facts_schema_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_schema_free(schema: *mut FactsSchema) {
    if !schema.is_null() {
        // SAFETY: caller guarantees `schema` was allocated by `facts_schema_create` and is not freed twice.
        let _ = unsafe { Box::from_raw(schema) };
    }
}

/// @brief Declares a named input folder on `schema`.
/// @param schema Schema to update.
/// @param name Input folder name as UTF-8.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL or `name` is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `name` is empty or already declared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_input_folder(
    schema: Option<&mut FactsSchema>,
    name: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        let _ = schema.inner.add_input_folder(name)?;
        Ok(())
    })
}

/// @brief Declares a fact kind on `schema`.
/// @param schema Schema to update.
/// @param name Fact kind name as UTF-8.
/// @param[out] kind Receives the kind number assigned in declaration order.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `name` is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `name` is empty or already declared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_kind(
    schema: Option<&mut FactsSchema>,
    name: FactsText,
    kind: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let kind = kind.ok_or_else(|| Failure::invalid_argument("`kind` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        let id = schema.inner.add_kind(name)?;
        kind.write(id.0);
        Ok(())
    })
}

/// @brief Declares a property on a fact kind, or on the partition key when `kind` is `FACTS_PARTITION_KEY`.
/// @param schema Schema to update.
/// @param kind Kind number, or `FACTS_PARTITION_KEY`.
/// @param name Property name as UTF-8.
/// @param type Logical value type (a `FactsType` value).
/// @param keep Storage mode for the property (a `FactsKeep` value).
/// @param flags Bitwise combination of `FactsPropertyFlags`.
/// @param[out] property Receives the property number assigned in declaration order.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `name` is invalid UTF-8, or `type`/`keep` is unknown.
/// @retval FACTS_ERROR_INVALID_DECLARATION The property declaration or flags are invalid.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_property(
    schema: Option<&mut FactsSchema>,
    kind: u32,
    name: FactsText,
    r#type: u32,
    keep: u32,
    flags: u32,
    property: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let property = property.ok_or_else(|| Failure::invalid_argument("`property` is NULL"))?;
        let property_type = FactsType::try_from(r#type).map_err(Failure::invalid_argument)?;
        let keep = FactsKeep::try_from(keep).map_err(Failure::invalid_argument)?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;

        let role = parse_property_role(flags)?;
        let decl = Property {
            name: name.to_owned(),
            property_type: property_type.into(),
            keep: keep.into(),
            role,
        };
        let id = if kind == FACTS_PARTITION_KEY {
            schema.inner.add_partition_property(decl)?
        } else {
            schema.inner.add_property(KindId(kind), decl)?
        };
        property.write(id.0);
        Ok(())
    })
}

fn parse_property_role(flags: u32) -> Result<PropertyRole, Failure> {
    let key = FactsPropertyFlags::FactsPropertyKey.bits();
    let optional = FactsPropertyFlags::FactsPropertyOptional.bits();
    let indexed = FactsPropertyFlags::FactsPropertyIndexed.bits();
    let allowed = key | optional | indexed;
    if (flags & !allowed) != 0 {
        return Err(Failure::invalid_declaration(format!(
            "unknown property flags: {flags:#x}"
        )));
    }
    let is_key = (flags & key) != 0;
    let is_optional = (flags & optional) != 0;
    if is_key && is_optional {
        return Err(Failure::invalid_declaration(
            "property cannot be both key and optional".to_owned(),
        ));
    }
    if is_key {
        Ok(PropertyRole::Key)
    } else if is_optional {
        Ok(PropertyRole::Optional)
    } else {
        Ok(PropertyRole::Required)
    }
}
