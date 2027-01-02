//! Schema declaration functions for the C ABI.

use std::mem::MaybeUninit;

use facts_core::{Property, PropertyRole, Schema};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::types::FactsOutputFolderId;
use crate::types::{
    FACTS_PARTITION_KEY, FactsKeep, FactsKindId, FactsPropertyFlags, FactsPropertyId, FactsType,
    read_declared_name, read_enum, read_flags, text_as_str,
};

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

/// A property to declare.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsPropertyDeclaration {
    /// Name as UTF-8.
    pub name: FactsText,
    pub r#type: MaybeUninit<FactsType>,
    pub keep: MaybeUninit<FactsKeep>,
    /// Any combination of them.
    pub flags: MaybeUninit<FactsPropertyFlags>,
}

impl FactsPropertyDeclaration {
    /// # Safety
    /// The enums and flags must be initialized, but with any number, and `name` must be readable.
    unsafe fn read(&self) -> Result<Property, Failure> {
        // SAFETY: forwarded from caller.
        let property_type = unsafe { read_enum(&self.r#type) }?;
        // SAFETY: forwarded from caller.
        let keep = unsafe { read_enum(&self.keep) }?;
        // SAFETY: forwarded from caller.
        let name = unsafe { read_declared_name(self.name) }?;
        // SAFETY: forwarded from caller.
        let flags = unsafe { read_flags(&self.flags) };
        Ok(Property {
            name: name.to_owned(),
            property_type: property_type.into(),
            keep: keep.into(),
            role: parse_property_role(flags)?,
        })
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

/// @brief Declares a named output folder on `schema`, for `facts_publish`. Add its files with
/// `facts_schema_add_published_file`.
/// @param schema Schema to update.
/// @param name Output folder name as UTF-8.
/// @param[out] folder Receives the id of the folder.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `name` is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION `name` is empty or already declared.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_output_folder(
    schema: Option<&mut FactsSchema>,
    name: FactsText,
    folder: Option<&mut MaybeUninit<FactsOutputFolderId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let folder = folder.ok_or_else(|| Failure::invalid_argument("`folder` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        folder.write(schema.inner.add_output_folder(name)?.into());
        Ok(())
    })
}

/// @brief Declares that an output folder gets the files that facts of a kind have in a property. Each file
/// goes to the path that it was output with.
/// @param schema Schema to update.
/// @param folder Output folder id.
/// @param kind Id of a kind that a rule outputs.
/// @param property Id of a file property of `kind`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `schema` is NULL.
/// @retval FACTS_ERROR_INVALID_DECLARATION An id is unknown, the property has no files, or the folder has
/// it already. `facts_open` fails with it if no rule outputs `kind`.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_published_file(
    schema: Option<&mut FactsSchema>,
    folder: FactsOutputFolderId,
    kind: FactsKindId,
    property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        schema
            .inner
            .add_published_file(folder.into(), kind.into(), property.into())?;
        Ok(())
    })
}

/// @brief Declares a fact kind on `schema`.
/// @param schema Schema to update.
/// @param name Fact kind name as UTF-8.
/// @param[out] kind Receives the id of the kind.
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
    kind: Option<&mut MaybeUninit<FactsKindId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let kind = kind.ok_or_else(|| Failure::invalid_argument("`kind` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        let id = schema.inner.add_kind(name)?;
        kind.write(id.into());
        Ok(())
    })
}

/// @brief Declares a property on a fact kind, or on the partition key when `kind` is `FACTS_PARTITION_KEY`.
/// @param schema Schema to update.
/// @param kind Kind id, or `FACTS_PARTITION_KEY`.
/// @param declaration The property. Read during the call only.
/// @param[out] property Receives the id of the property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `declaration` has invalid UTF-8 or an
/// unknown `type` or `keep`.
/// @retval FACTS_ERROR_INVALID_DECLARATION The property declaration or flags are invalid.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_schema_add_property(
    schema: Option<&mut FactsSchema>,
    kind: FactsKindId,
    declaration: Option<&FactsPropertyDeclaration>,
    property: Option<&mut MaybeUninit<FactsPropertyId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let property = property.ok_or_else(|| Failure::invalid_argument("`property` is NULL"))?;
        let declaration =
            declaration.ok_or_else(|| Failure::invalid_argument("`declaration` is NULL"))?;
        // SAFETY: C callers pass an initialized declaration whose text is valid for the call.
        let decl = unsafe { declaration.read() }?;
        let id = if kind == FACTS_PARTITION_KEY {
            schema.inner.add_partition_property(decl)?
        } else {
            schema.inner.add_property(kind.into(), decl)?
        };
        property.write(id.into());
        Ok(())
    })
}

fn parse_property_role(flags: u32) -> Result<PropertyRole, Failure> {
    let key = FactsPropertyFlags::FactsPropertyKey.bits();
    let optional = FactsPropertyFlags::FactsPropertyOptional.bits();
    if (flags & !(key | optional)) != 0 {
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
