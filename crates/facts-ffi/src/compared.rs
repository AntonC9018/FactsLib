//! The values that filters and lookups compare properties with.

use facts_core::{Keep, Property, PropertyType, Value};

use crate::error::{FactsText, Failure};
use crate::types::{
    FactsHash, FactsPropertyId, FactsTimestamp, integer_value, text_as_fingerprint, text_value,
};

/// A property with its id, which errors name.
pub(crate) type WithId<'a> = (FactsPropertyId, &'a Property);

/// `value` is 0 or 1 for a boolean property.
pub(crate) fn compared_integer<'a>(
    (id, property): WithId<'_>,
    value: i64,
) -> Result<Value<'a>, Failure> {
    integer_value(id, property.property_type, value)
}

pub(crate) fn compared_timestamp<'a>(
    (id, property): WithId<'_>,
    value: FactsTimestamp,
) -> Result<Value<'a>, Failure> {
    if property.property_type != PropertyType::Timestamp {
        return Err(Failure::invalid_property(
            "Property is no timestamp to compare with",
            id,
        ));
    }
    Ok(Value::Timestamp(value.into()))
}

/// # Safety
/// `value` must be readable for `'a`.
pub(crate) unsafe fn compared_text<'a>(
    (id, property): WithId<'_>,
    value: FactsText,
) -> Result<Value<'a>, Failure> {
    if property.keep != Keep::Value {
        return Err(Failure::invalid_property(
            "Property keeps no text or bytes to compare with",
            id,
        ));
    }
    // SAFETY: forwarded from caller.
    unsafe { text_value(id, property.property_type, value) }
}

pub(crate) fn compared_hash<'a>(
    (id, property): WithId<'_>,
    value: Option<&FactsHash>,
) -> Result<Value<'a>, Failure> {
    let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
    if property.keep != Keep::Hash && property.property_type != PropertyType::File {
        return Err(Failure::invalid_property(
            "Property has no hash to compare with",
            id,
        ));
    }
    Ok(Value::Hash((*value).into()))
}

/// # Safety
/// `value` must be readable during the call.
pub(crate) unsafe fn compared_fingerprint<'a>(
    (id, property): WithId<'_>,
    value: FactsText,
) -> Result<Value<'a>, Failure> {
    let has_fingerprint = property.keep == Keep::Fingerprint
        || (property.keep == Keep::Value
            && matches!(
                property.property_type,
                PropertyType::Text | PropertyType::Bytes
            ));
    if !has_fingerprint {
        return Err(Failure::invalid_property(
            "Property has no fingerprint to compare with",
            id,
        ));
    }
    // SAFETY: forwarded from caller.
    unsafe { text_as_fingerprint(value) }.map(Value::Fingerprint)
}
