//! Schema declarations and typed identifiers.

use std::error::Error;
use std::fmt;

/// Identifies a fact kind within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KindId(pub u32);

/// Identifies a property within a fact kind or partition key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PropertyId(pub u32);

/// Identifies a declared input folder within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolderId(pub u32);

/// Identifies a partition in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartitionId(pub i64);

/// Identifies a fact in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FactId(pub i64);

/// Identifies a version of a fact in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionId(pub i64);

/// The logical type of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyType {
    Integer,
    Timestamp,
    Boolean,
    Text,
    Bytes,
    File,
}

/// What the engine stores for a property value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Value,
    Fingerprint,
    Hash,
}

/// Whether a property is part of a key, always required, or optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyRole {
    Key,
    Required,
    Optional,
}

/// A declared property on a fact kind or partition key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub property_type: PropertyType,
    pub keep: Keep,
    pub role: PropertyRole,
}

/// A declared fact kind and its properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    pub name: String,
    pub properties: Vec<Property>,
}

/// An error returned when declaring an invalid schema.
#[derive(Debug)]
pub struct DeclarationError {
    message: String,
}

impl DeclarationError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for DeclarationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for DeclarationError {}

/// The declared fact kinds, partition properties, and input folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schema {
    kinds: Vec<Kind>,
    partition_properties: Vec<Property>,
    input_folders: Vec<String>,
}

impl Schema {
    /// Declares a new fact kind with a non-empty, unique name.
    pub fn add_kind(&mut self, name: &str) -> Result<KindId, DeclarationError> {
        if name.is_empty() {
            return Err(DeclarationError::new("kind name must not be empty"));
        }
        if self.kinds.iter().any(|kind| kind.name == name) {
            return Err(DeclarationError::new(format!(
                "duplicate kind name: {name}"
            )));
        }
        let id = u32::try_from(self.kinds.len())
            .map_err(|err| DeclarationError::new(format!("too many kinds declared: {err}")))?;
        self.kinds.push(Kind {
            name: name.to_owned(),
            properties: Vec::new(),
        });
        Ok(KindId(id))
    }

    /// Declares a property on an existing fact kind.
    pub fn add_property(
        &mut self,
        kind: KindId,
        property: Property,
    ) -> Result<PropertyId, DeclarationError> {
        validate_property(&property)?;
        let kind_index = usize::try_from(kind.0)
            .ok()
            .ok_or_else(|| DeclarationError::new(format!("unknown kind id: {}", kind.0)))?;
        let target = self
            .kinds
            .get_mut(kind_index)
            .ok_or_else(|| DeclarationError::new(format!("unknown kind id: {}", kind.0)))?;
        if target
            .properties
            .iter()
            .any(|existing| existing.name == property.name)
        {
            return Err(DeclarationError::new(format!(
                "duplicate property name '{}' on kind '{}'",
                property.name, target.name
            )));
        }
        let id = u32::try_from(target.properties.len())
            .map_err(|err| DeclarationError::new(format!("too many properties declared: {err}")))?;
        target.properties.push(property);
        Ok(PropertyId(id))
    }

    /// Declares a partition key property.
    pub fn add_partition_property(
        &mut self,
        property: Property,
    ) -> Result<PropertyId, DeclarationError> {
        validate_property(&property)?;
        if property.role != PropertyRole::Key {
            return Err(DeclarationError::new(format!(
                "partition property '{}' must have role Key",
                property.name
            )));
        }
        if property.property_type == PropertyType::File {
            return Err(DeclarationError::new(format!(
                "partition property '{}' must not be a File",
                property.name
            )));
        }
        if self
            .partition_properties
            .iter()
            .any(|existing| existing.name == property.name)
        {
            return Err(DeclarationError::new(format!(
                "duplicate partition property name '{}'",
                property.name
            )));
        }
        let id = u32::try_from(self.partition_properties.len()).map_err(|err| {
            DeclarationError::new(format!("too many partition properties declared: {err}"))
        })?;
        self.partition_properties.push(property);
        Ok(PropertyId(id))
    }

    /// Declares a named input folder with a non-empty, unique name.
    pub fn add_input_folder(&mut self, name: &str) -> Result<FolderId, DeclarationError> {
        if name.is_empty() {
            return Err(DeclarationError::new("input folder name must not be empty"));
        }
        if self.input_folders.iter().any(|existing| existing == name) {
            return Err(DeclarationError::new(format!(
                "duplicate input folder name: {name}"
            )));
        }
        let id = u32::try_from(self.input_folders.len()).map_err(|err| {
            DeclarationError::new(format!("too many input folders declared: {err}"))
        })?;
        self.input_folders.push(name.to_owned());
        Ok(FolderId(id))
    }

    /// Returns all declared fact kinds in declaration order.
    #[must_use]
    pub fn kinds(&self) -> &[Kind] {
        &self.kinds
    }

    /// Returns all declared partition properties in declaration order.
    #[must_use]
    pub fn partition_properties(&self) -> &[Property] {
        &self.partition_properties
    }

    /// Returns all declared input folder names in declaration order.
    #[must_use]
    pub fn input_folders(&self) -> &[String] {
        &self.input_folders
    }

    /// Looks up a fact kind id by name.
    #[must_use]
    pub fn kind_id(&self, name: &str) -> Option<KindId> {
        let index = self.kinds.iter().position(|kind| kind.name == name)?;
        u32::try_from(index).ok().map(KindId)
    }

    /// Looks up a property id on a fact kind by name.
    #[must_use]
    pub fn property_id(&self, kind: KindId, name: &str) -> Option<PropertyId> {
        let kind_index = usize::try_from(kind.0).ok()?;
        let target = self.kinds.get(kind_index)?;
        let prop_index = target
            .properties
            .iter()
            .position(|property| property.name == name)?;
        u32::try_from(prop_index).ok().map(PropertyId)
    }

    pub(crate) fn kind(&self, kind: KindId) -> Option<&Kind> {
        let index = usize::try_from(kind.0).ok()?;
        self.kinds.get(index)
    }

    pub(crate) fn has_input_folder(&self, name: &str) -> bool {
        self.input_folders.iter().any(|existing| existing == name)
    }

    pub(crate) fn validate_keys_present(&self) -> Result<(), DeclarationError> {
        for kind in &self.kinds {
            if !kind
                .properties
                .iter()
                .any(|property| property.role == PropertyRole::Key)
            {
                return Err(DeclarationError::new(format!(
                    "kind '{}' must have at least one key property",
                    kind.name
                )));
            }
        }
        Ok(())
    }
}

fn validate_property(property: &Property) -> Result<(), DeclarationError> {
    if property.name.is_empty() {
        return Err(DeclarationError::new("property name must not be empty"));
    }
    match property.property_type {
        PropertyType::File => {
            if property.keep != Keep::Value {
                return Err(DeclarationError::new(format!(
                    "file property '{}' must keep Value",
                    property.name
                )));
            }
            if property.role == PropertyRole::Key {
                return Err(DeclarationError::new(format!(
                    "file property '{}' must not have role Key",
                    property.name
                )));
            }
        }
        PropertyType::Text | PropertyType::Bytes => {}
        PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean => {
            if property.keep != Keep::Value {
                return Err(DeclarationError::new(format!(
                    "property '{}' must keep Value",
                    property.name
                )));
            }
        }
    }
    Ok(())
}
