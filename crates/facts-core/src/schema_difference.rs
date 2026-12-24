//! Compares the declared schema with a saved one.

use crate::rules::Rule;
use crate::schema::{Property, Schema};

/// Checks that data of one schema fits the other. The error says what differs.
///
/// Kinds, properties, rules and inputs are identified by their position, so their order matters. The
/// order of input folders does not, because values refer to them by name. The implementation versions
/// of the rules may differ, because each attempt has its own, and so may what blocks their jobs.
pub(crate) fn check_same_declarations(declared: &Schema, saved: &Schema) -> Result<(), String> {
    check_folders(declared, saved)?;
    check_properties(
        "partition property",
        declared.partition_properties(),
        saved.partition_properties(),
    )?;

    let declared_kinds: Vec<&str> = declared.kinds().iter().map(|k| k.name.as_str()).collect();
    let saved_kinds: Vec<&str> = saved.kinds().iter().map(|k| k.name.as_str()).collect();
    check_names("kind", &declared_kinds, &saved_kinds)?;
    for (kind, saved_kind) in declared.kinds().iter().zip(saved.kinds()) {
        check_properties("property", &kind.properties, &saved_kind.properties)
            .map_err(|difference| format!("in kind '{}', {difference}", kind.name))?;
    }
    check_rules(declared.rules(), saved.rules())
}

/// The kinds must be the same, so that their ids mean the same.
fn check_rules(declared: &[Rule], saved: &[Rule]) -> Result<(), String> {
    let declared_names: Vec<&str> = declared.iter().map(|rule| rule.name.as_str()).collect();
    let saved_names: Vec<&str> = saved.iter().map(|rule| rule.name.as_str()).collect();
    check_names("rule", &declared_names, &saved_names)?;
    for (rule, saved_rule) in declared.iter().zip(saved) {
        if rule.outputs != saved_rule.outputs {
            return Err(format!("rule '{}' was saved with other outputs", rule.name));
        }
        let same_inputs = rule.inputs.len() == saved_rule.inputs.len()
            && rule
                .inputs
                .iter()
                .zip(&saved_rule.inputs)
                .all(|(input, saved)| input.is_same_as(saved));
        if !same_inputs {
            return Err(format!("rule '{}' was saved with other inputs", rule.name));
        }
    }
    Ok(())
}

fn check_folders(declared: &Schema, saved: &Schema) -> Result<(), String> {
    for folder in declared.input_folders() {
        if !saved.has_input_folder(folder) {
            return Err(format!("input folder '{folder}' is new"));
        }
    }
    for folder in saved.input_folders() {
        if !declared.has_input_folder(folder) {
            return Err(format!("input folder '{folder}' is no longer declared"));
        }
    }
    Ok(())
}

fn check_properties(what: &str, declared: &[Property], saved: &[Property]) -> Result<(), String> {
    let declared_names: Vec<&str> = declared.iter().map(|p| p.name.as_str()).collect();
    let saved_names: Vec<&str> = saved.iter().map(|p| p.name.as_str()).collect();
    check_names(what, &declared_names, &saved_names)?;
    for (property, saved_property) in declared.iter().zip(saved) {
        if property != saved_property {
            return Err(format!(
                "{what} '{}' was saved with another type or other flags",
                property.name
            ));
        }
    }
    Ok(())
}

/// Names are unique within `declared` and within `saved`.
fn check_names(what: &str, declared: &[&str], saved: &[&str]) -> Result<(), String> {
    if declared == saved {
        return Ok(());
    }
    for name in declared {
        if !saved.contains(name) {
            return Err(format!("{what} '{name}' is new"));
        }
    }
    for name in saved {
        if !declared.contains(name) {
            return Err(format!("{what} '{name}' is no longer declared"));
        }
    }
    // Both have the same names. At the first difference, the declared name was saved later.
    for (name, saved_name) in declared.iter().zip(saved) {
        if name != saved_name {
            return Err(format!("{what} '{name}' must come after '{saved_name}'"));
        }
    }
    Ok(())
}
