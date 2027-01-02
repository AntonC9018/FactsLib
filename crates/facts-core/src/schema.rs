//! Schema declarations and typed identifiers.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use crate::rules::Rule;
use crate::schema_difference::check_same_declarations;

/// Identifies a fact kind within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KindId(pub u32);

/// Identifies a property within a fact kind or partition key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PropertyId(pub u32);

impl KindId {
    /// The position of the kind in its schema. An id too large for this platform gives a position
    /// that no kind has.
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

impl PropertyId {
    /// The position of the property in its fact kind or partition key. An id too large for this
    /// platform gives a position that no property has.
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

/// Identifies a declared input folder within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolderId(pub u32);

/// Identifies a declared output folder within a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputFolderId(pub u32);

impl OutputFolderId {
    /// The position of the folder in its schema. An id too large for this platform gives a position
    /// that no folder has.
    #[must_use]
    pub fn index(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

/// Identifies a partition in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartitionId(pub i64);

/// Identifies a fact in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactId(pub i64);

/// Identifies a version of a fact in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionId(pub i64);

/// Numbers the saves of a database, in the order that they happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SaveNumber(pub i64);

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

impl Kind {
    /// Returns the property that `id` identifies.
    #[must_use]
    pub fn property(&self, id: PropertyId) -> Option<&Property> {
        self.properties.get(id.index())
    }

    /// Returns the key properties with their ids, in declaration order.
    pub fn key_properties(&self) -> impl Iterator<Item = (PropertyId, &Property)> {
        properties_with_ids(&self.properties)
            .filter(|(_, property)| property.role == PropertyRole::Key)
    }
}

/// Pairs the properties of a fact kind or partition key with their ids. [`Schema`] refuses more
/// properties than there are ids, so none is left out.
pub fn properties_with_ids(
    properties: &[Property],
) -> impl Iterator<Item = (PropertyId, &Property)> {
    (0..=u32::MAX).map(PropertyId).zip(properties)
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

/// A declared folder for the user, with the files that are published to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputFolder {
    pub name: String,
    /// The file properties whose files it gets, in declaration order.
    pub files: Vec<(KindId, PropertyId)>,
}

/// The declared fact kinds, rules, partition properties, and folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schema {
    kinds: Vec<Kind>,
    pub(crate) rules: Vec<Rule>,
    partition_properties: Vec<Property>,
    input_folders: Vec<String>,
    /// Not saved in the database, so that they can change at any time.
    output_folders: Vec<OutputFolder>,
}

impl Schema {
    /// Declares a new fact kind with a non-empty, unique name.
    pub fn add_kind(&mut self, name: &str) -> Result<KindId, DeclarationError> {
        let id = next_id("kind", name, self.kinds.iter().map(|kind| &kind.name))?;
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
        let target = self
            .kinds
            .get_mut(kind.index())
            .ok_or_else(|| DeclarationError::new(format!("unknown kind id: {}", kind.0)))?;
        let what = format!("property of kind '{}'", target.name);
        declare_property(&what, &mut target.properties, property)
    }

    /// Declares a partition key property.
    pub fn add_partition_property(
        &mut self,
        property: Property,
    ) -> Result<PropertyId, DeclarationError> {
        if property.role != PropertyRole::Key {
            return Err(DeclarationError::new(format!(
                "partition property '{}' must have role Key",
                property.name
            )));
        }
        declare_property(
            "partition property",
            &mut self.partition_properties,
            property,
        )
    }

    /// Declares a named input folder with a non-empty, unique name.
    pub fn add_input_folder(&mut self, name: &str) -> Result<FolderId, DeclarationError> {
        let id = next_id("input folder", name, self.input_folders.iter())?;
        self.input_folders.push(name.to_owned());
        Ok(FolderId(id))
    }

    /// Declares a named output folder with a non-empty, unique name.
    pub fn add_output_folder(&mut self, name: &str) -> Result<OutputFolderId, DeclarationError> {
        let existing = self.output_folders.iter().map(|folder| &folder.name);
        let id = next_id("output folder", name, existing)?;
        self.output_folders.push(OutputFolder {
            name: name.to_owned(),
            files: Vec::new(),
        });
        Ok(OutputFolderId(id))
    }

    /// Publishes the files that current facts of `kind` have in `property` to `folder`.
    pub fn add_published_file(
        &mut self,
        folder: OutputFolderId,
        kind: KindId,
        property: PropertyId,
    ) -> Result<(), DeclarationError> {
        let declared_kind = self.require_kind(kind)?;
        let declared = declared_kind.property(property).ok_or_else(|| {
            DeclarationError::new(format!(
                "unknown property id of kind '{}': {}",
                declared_kind.name, property.0
            ))
        })?;
        let what = format!(
            "property '{}' of kind '{}'",
            declared.name, declared_kind.name
        );
        if declared.property_type != PropertyType::File {
            return Err(DeclarationError::new(format!(
                "{what} cannot be published, because it is not a file"
            )));
        }
        let folder = self.output_folders.get_mut(folder.index()).ok_or_else(|| {
            DeclarationError::new(format!("unknown output folder id: {}", folder.0))
        })?;
        if folder.files.contains(&(kind, property)) {
            return Err(DeclarationError::new(format!(
                "{what} is published to output folder '{}' twice",
                folder.name
            )));
        }
        folder.files.push((kind, property));
        Ok(())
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

    /// Returns all declared output folders in declaration order.
    #[must_use]
    pub fn output_folders(&self) -> &[OutputFolder] {
        &self.output_folders
    }

    /// Returns the fact kind that `id` identifies.
    #[must_use]
    pub fn kind(&self, id: KindId) -> Option<&Kind> {
        self.kinds.get(id.index())
    }

    /// Returns all declared fact kinds with their ids, in declaration order.
    pub fn kinds_with_ids(&self) -> impl Iterator<Item = (KindId, &Kind)> {
        // `add_kind` refuses more kinds than there are ids, so none is left out.
        (0..=u32::MAX).map(KindId).zip(&self.kinds)
    }

    /// Returns the kinds so that each comes after those that its facts are made from. Those that only
    /// the host records come first.
    pub(crate) fn kinds_in_order(&self) -> Result<Vec<(KindId, &Kind)>, DeclarationError> {
        let mut derived = Vec::new();
        for id in self.rules_in_order()?.into_iter().rev() {
            for output in self.rule(id).map_or(&[][..], |rule| &rule.outputs) {
                if !derived.contains(&output.kind) {
                    derived.push(output.kind);
                }
            }
        }
        let recorded = self
            .kinds_with_ids()
            .filter(|(id, _)| !derived.contains(id));
        let derived = derived
            .iter()
            .rev()
            .filter_map(|&id| self.kind(id).map(|kind| (id, kind)));
        Ok(recorded.chain(derived).collect())
    }

    /// Looks up a fact kind id by name.
    #[must_use]
    pub fn kind_id(&self, name: &str) -> Option<KindId> {
        self.kinds_with_ids()
            .find(|(_, kind)| kind.name == name)
            .map(|(id, _)| id)
    }

    /// Looks up a property id on a fact kind by name.
    #[must_use]
    pub fn property_id(&self, kind: KindId, name: &str) -> Option<PropertyId> {
        properties_with_ids(&self.kind(kind)?.properties)
            .find(|(_, property)| property.name == name)
            .map(|(id, _)| id)
    }

    pub(crate) fn has_input_folder(&self, name: &str) -> bool {
        self.input_folders.iter().any(|existing| existing == name)
    }

    /// Checks what cannot be checked before everything is declared.
    pub fn validate(&self) -> Result<(), DeclarationError> {
        for kind in &self.kinds {
            if kind.key_properties().next().is_none() {
                return Err(DeclarationError::new(format!(
                    "kind '{}' must have at least one key property",
                    kind.name
                )));
            }
        }
        for folder in &self.output_folders {
            for &(kind, _) in &folder.files {
                if self.maker_of(kind).is_none() {
                    return Err(DeclarationError::new(format!(
                        "kind '{}' cannot be published to output folder '{}', because no rule outputs it",
                        self.require_kind(kind)?.name,
                        folder.name
                    )));
                }
            }
        }
        self.validate_rules()
    }
}

/// Compares the declarations only if `left` and `right` are not the same object.
pub(crate) fn is_same_schema(left: &Arc<Schema>, right: &Arc<Schema>) -> bool {
    Arc::ptr_eq(left, right) || check_same_declarations(left, right).is_ok()
}

/// Checks that `name` can be declared after the names in `existing`, and returns the id it gets.
pub(crate) fn next_id<'a>(
    what: &str,
    name: &str,
    mut existing: impl ExactSizeIterator<Item = &'a String>,
) -> Result<u32, DeclarationError> {
    if name.is_empty() {
        return Err(DeclarationError::new(format!(
            "the name of a {what} must not be empty"
        )));
    }
    let id = u32::try_from(existing.len()).map_err(|err| {
        DeclarationError::new(format!("too many declarations of a {what}: {err}"))
    })?;
    if existing.any(|other| other == name) {
        return Err(DeclarationError::new(format!("duplicate {what}: '{name}'")));
    }
    Ok(id)
}

fn declare_property(
    what: &str,
    existing: &mut Vec<Property>,
    property: Property,
) -> Result<PropertyId, DeclarationError> {
    let id = next_id(
        what,
        &property.name,
        existing.iter().map(|other| &other.name),
    )?;
    validate_property(&property)?;
    existing.push(property);
    Ok(PropertyId(id))
}

fn validate_property(property: &Property) -> Result<(), DeclarationError> {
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
