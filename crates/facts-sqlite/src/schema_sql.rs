//! SQLite metadata tables, per-kind tables/views, and schema persistence.

use std::collections::HashSet;

use facts_core::{
    Cardinality, Comparison, Condition, DatabaseError, Fingerprint, ImplementationVersion, Input,
    InputId, InputRole, Keep, Kind, KindId, Match, MatchBlocks, MatchCondition, NullCheck, Pick,
    PickOrder, Projection, Property, PropertyId, PropertyRole, PropertyType, RuleId, Schema,
    SearchedValue, properties_with_ids,
};
use rusqlite::{Connection, params};

use crate::columns::{Columns, execute, query};
use crate::counting::{Joined, JoinedFacts, check_size};
use crate::error::{damaged, internal, map_sqlite_error};
use crate::with::Reads;

const FORMAT_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 1;
const DECLARATION_VERSION: i64 = 1;

/// The key of the next id in `facts_meta`.
pub(crate) const NEXT_ID: &str = "next_id";
/// The key of the number of the next save in `facts_meta`.
pub(crate) const NEXT_SAVE: &str = "next_save";

const WHOLE_FACT: i64 = 1;
const PROPERTIES: i64 = 2;
const EXISTENCE: i64 = 3;

const ANCHOR: i64 = 0;
const LOOKUP: i64 = 1;
const LOOKUP_SET: i64 = 2;

/// The name, type and position in the primary key (0 if not in it) of a column.
pub(crate) type ColumnSpec<Name> = (Name, &'static str, i64);

/// The tables whose columns do not depend on the declarations.
const META_TABLE_SPECS: [(&str, &[ColumnSpec<&'static str>]); 19] = [
    (
        "facts_meta",
        &[("key", "TEXT", 1), ("int_value", "INTEGER", 0)],
    ),
    (
        "facts_files",
        &[("files_id", "BLOB", 0), ("in_use", "INTEGER", 0)],
    ),
    (
        "facts_input_folders",
        &[("position", "INTEGER", 1), ("name", "TEXT", 0)],
    ),
    (
        "facts_partition_properties",
        &[
            ("position", "INTEGER", 1),
            ("name", "TEXT", 0),
            ("prop_type", "INTEGER", 0),
            ("keep", "INTEGER", 0),
            ("role", "INTEGER", 0),
        ],
    ),
    (
        "facts_kinds",
        &[
            ("position", "INTEGER", 1),
            ("name", "TEXT", 0),
            ("table_name", "TEXT", 0),
            ("declaration_version", "INTEGER", 0),
        ],
    ),
    (
        "facts_properties",
        &[
            ("kind_position", "INTEGER", 1),
            ("position", "INTEGER", 2),
            ("name", "TEXT", 0),
            ("prop_type", "INTEGER", 0),
            ("keep", "INTEGER", 0),
            ("role", "INTEGER", 0),
        ],
    ),
    (
        "facts_rules",
        &[
            ("position", "INTEGER", 1),
            ("name", "TEXT", 0),
            ("implementation_version", "INTEGER", 0),
            ("declaration_version", "INTEGER", 0),
        ],
    ),
    (
        "facts_rule_outputs",
        &[
            ("rule_position", "INTEGER", 1),
            ("position", "INTEGER", 2),
            ("kind_position", "INTEGER", 0),
            ("cardinality", "INTEGER", 0),
        ],
    ),
    (
        "facts_rule_inputs",
        &[
            ("rule_position", "INTEGER", 1),
            ("position", "INTEGER", 2),
            ("name", "TEXT", 0),
            ("kind_position", "INTEGER", 0),
            ("role", "INTEGER", 0),
            ("projection", "INTEGER", 0),
        ],
    ),
    (
        "facts_rule_input_properties",
        &[
            ("rule_position", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("property_position", "INTEGER", 3),
        ],
    ),
    (
        "facts_rule_conditions",
        &[
            ("rule_position", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("position", "INTEGER", 3),
            ("match_position", "INTEGER", 0),
            ("property_position", "INTEGER", 0),
            ("comparison", "INTEGER", 0),
            ("constant", "BLOB", 0),
            ("source_input_position", "INTEGER", 0),
            ("source_property_position", "INTEGER", 0),
        ],
    ),
    (
        "facts_rule_null_checks",
        &[
            ("rule_position", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("position", "INTEGER", 3),
            ("match_position", "INTEGER", 0),
            ("source_input_position", "INTEGER", 0),
            ("source_property_position", "INTEGER", 0),
            ("is_null", "INTEGER", 0),
        ],
    ),
    (
        "facts_rule_picks",
        &[
            ("rule_position", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("position", "INTEGER", 3),
            ("property_position", "INTEGER", 0),
            ("pick_order", "INTEGER", 0),
        ],
    ),
    (
        "facts_runs",
        &[
            ("run_id", "INTEGER", 1),
            ("partition_id", "INTEGER", 0),
            ("started_at", "INTEGER", 0),
            ("ended_at", "INTEGER", 0),
            ("ending", "INTEGER", 0),
        ],
    ),
    (
        "facts_attempts",
        &[
            ("attempt_id", "INTEGER", 1),
            ("run_id", "INTEGER", 0),
            ("rule_position", "INTEGER", 0),
            ("anchor_id", "INTEGER", 0),
            ("implementation_version", "INTEGER", 0),
            ("started_at", "INTEGER", 0),
            ("ended_at", "INTEGER", 0),
            ("ending", "INTEGER", 0),
            ("error_kind", "INTEGER", 0),
            ("error_message", "TEXT", 0),
            ("error_details", "TEXT", 0),
        ],
    ),
    (
        "facts_observations",
        &[
            ("attempt_id", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("version_id", "INTEGER", 3),
            ("projection", "BLOB", 0),
        ],
    ),
    (
        "facts_searches",
        &[
            ("attempt_id", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("outcome", "INTEGER", 0),
        ],
    ),
    (
        "facts_search_values",
        &[
            ("attempt_id", "INTEGER", 1),
            ("input_position", "INTEGER", 2),
            ("position", "INTEGER", 3),
            ("value", "BLOB", 0),
        ],
    ),
    (
        "facts_rerun_requests",
        &[
            ("request_id", "INTEGER", 1),
            ("rule_position", "INTEGER", 0),
            ("anchor_id", "INTEGER", 0),
            ("latest_attempt_id", "INTEGER", 0),
            ("note", "TEXT", 0),
            ("requested_at", "INTEGER", 0),
        ],
    ),
];

/// The indexes of these tables, by table, index and columns. None of them is unique.
const META_INDEX_SPECS: [(&str, &str, &[&str]); 5] = [
    ("facts_runs", "facts_idx_runs_partition", &["partition_id"]),
    ("facts_attempts", "facts_idx_attempts_run", &["run_id"]),
    (
        "facts_attempts",
        "facts_idx_attempts_run_rule",
        &["run_id", "rule_position"],
    ),
    (
        "facts_attempts",
        "facts_idx_attempts_job",
        &["rule_position", "anchor_id"],
    ),
    (
        "facts_rerun_requests",
        "facts_idx_rerun_requests_job",
        &["rule_position", "anchor_id"],
    ),
];

const PARTITIONS_TABLE: &str = "facts_partitions";
const PARTITIONS_KEY_INDEX: &str = "facts_idx_partitions_key";

const VERSION_META_COLUMNS: [ColumnSpec<&'static str>; 13] = [
    ("version_id", "INTEGER", 1),
    ("fact_id", "INTEGER", 0),
    ("partition_id", "INTEGER", 0),
    ("retracted", "INTEGER", 0),
    ("note", "TEXT", 0),
    ("recorded_at", "INTEGER", 0),
    ("attempt_id", "INTEGER", 0),
    ("made_by_rule", "INTEGER", 0),
    ("made_by_anchor_id", "INTEGER", 0),
    ("is_current", "INTEGER", 0),
    ("joined", "INTEGER", 0),
    ("jobs_version", "INTEGER", 0),
    ("integrity", "BLOB", 0),
];

pub(crate) fn kind_facts_table(kind: KindId) -> String {
    format!("facts_k{}_facts", kind.0)
}

pub(crate) fn kind_versions_table(kind: KindId) -> String {
    format!("facts_k{}_versions", kind.0)
}

pub(crate) fn kind_current_view(kind: KindId) -> String {
    format!("facts_k{}_current", kind.0)
}

pub(crate) fn kind_table_prefix(kind: KindId) -> String {
    format!("facts_k{}", kind.0)
}

/// Holds the facts of a partition in the order of their ids, in which pages are read. Without it,
/// SQLite sorts the whole partition for each page.
fn kind_facts_part_index(kind: KindId) -> String {
    format!("facts_idx_k{}_facts_part", kind.0)
}

fn kind_facts_part_key_index(kind: KindId) -> String {
    format!("facts_idx_k{}_facts_part_key", kind.0)
}

fn kind_versions_fact_index(kind: KindId) -> String {
    format!("facts_idx_k{}_versions_fact", kind.0)
}

/// Returns the partial indexes of the versions of `kind`, with their names. They hold only current
/// versions.
fn current_version_indexes(kind: KindId) -> [(String, String); 3] {
    let table = kind_versions_table(kind);
    let name = |suffix| format!("facts_idx_k{}_versions_{suffix}", kind.0);
    let current = name("current");
    let job = name("job");
    let by_hand = name("by_hand");
    [
        (
            // Each maker of a fact has at most one.
            format!(
                "CREATE UNIQUE INDEX {current} ON {table}(
                     fact_id, IFNULL(made_by_rule, -1), IFNULL(made_by_anchor_id, -1)
                 ) WHERE is_current = 1"
            ),
            current,
        ),
        (
            // Finds what a job output before.
            format!(
                "CREATE INDEX {job} ON {table}(made_by_rule, made_by_anchor_id, fact_id)
                 WHERE is_current = 1"
            ),
            job,
        ),
        (
            // Lists the manual entries of a partition. An input fact has none.
            format!(
                "CREATE INDEX {by_hand} ON {table}(partition_id, fact_id)
                 WHERE is_current = 1 AND made_by_rule IS NULL"
            ),
            by_hand,
        ),
    ]
}

/// Returns the indexes that lookups search the versions of `kind` with, and their names. There is one
/// for each combination of properties that a search requires a value of.
fn lookup_indexes(
    schema: &Schema,
    kind_id: KindId,
    kind: &Kind,
) -> Result<Vec<(String, String)>, DatabaseError> {
    let mut combinations: Vec<Vec<PropertyId>> = schema
        .rules()
        .iter()
        .flat_map(|rule| &rule.inputs)
        .filter(|input| input.kind == kind_id)
        .flat_map(|input| searched_combinations(&input.role))
        .collect();
    combinations.sort_unstable_by(|left, right| {
        left.iter().map(|id| id.0).cmp(right.iter().map(|id| id.0))
    });
    combinations.dedup();
    combinations
        .iter()
        .map(|properties| {
            let mut name = format!("facts_idx_k{}_versions_lookup", kind_id.0);
            let mut columns = vec!["partition_id".to_owned()];
            for &id in properties {
                let property = kind
                    .property(id)
                    .ok_or_else(|| internal(format!("unknown property id: {}", id.0)))?;
                name = format!("{name}_p{}", id.0);
                columns.push(compared_column(id, property)?.0);
            }
            let sql = format!(
                "CREATE INDEX {name} ON {}({}) WHERE is_current = 1",
                kind_versions_table(kind_id),
                columns.join(", ")
            );
            Ok((sql, name))
        })
        .collect()
}

/// Returns the indexes that find the versions of `kind` by their files, and their names. There is one for
/// each file property.
fn file_indexes(kind_id: KindId, kind: &Kind) -> Vec<(String, String)> {
    let table = kind_versions_table(kind_id);
    file_properties(kind)
        .map(|id| {
            let name = format!("facts_idx_k{}_versions_file_p{}", kind_id.0, id.0);
            let columns = FILE_PLACE_COLUMNS.map(|suffix| format!("p{}{suffix}", id.0));
            let sql = format!(
                "CREATE INDEX {name} ON {table}(partition_id, {})
                 WHERE is_current = 1 AND p{}_path IS NOT NULL",
                columns.join(", "),
                id.0
            );
            (sql, name)
        })
        .collect()
}

pub(crate) fn file_properties(kind: &Kind) -> impl Iterator<Item = PropertyId> {
    properties_with_ids(&kind.properties)
        .filter(|(_, property)| property.property_type == PropertyType::File)
        .map(|(id, _)| id)
}

/// Returns for each search that an input makes the properties that must equal a value, by their
/// positions. A set searches once for each of its matches.
fn searched_combinations(role: &InputRole) -> Vec<Vec<PropertyId>> {
    let (conditions, matches) = match role {
        InputRole::Anchor => return Vec::new(),
        InputRole::Lookup(lookup) => (&lookup.conditions, &[][..]),
        InputRole::LookupSet(lookup) => (&lookup.conditions, &lookup.matches[..]),
    };
    let combination = |of_match: &[MatchCondition]| {
        let of_match = of_match.iter().map(|it| (it.property, it.comparison));
        let mut properties: Vec<PropertyId> = conditions
            .iter()
            .map(|it| (it.property, it.comparison))
            .chain(of_match)
            .filter(|(_, comparison)| *comparison == Comparison::Equal)
            .map(|(property, _)| property)
            .collect();
        properties.sort_unstable_by_key(|id| id.0);
        properties.dedup();
        properties
    };
    if matches.is_empty() {
        return vec![combination(&[])];
    }
    matches
        .iter()
        .map(|matched| combination(&matched.conditions))
        .collect()
}

/// What the names of the columns that say where a file is add to the name of its property.
pub(crate) const FILE_PLACE_COLUMNS: [&str; 5] =
    ["_path", "_folder", "_attempt", "_change_set", "_index"];

/// The columns that store a property: what their names add to the name of the property, and their
/// types. The last one has the fingerprint, or the value that it encodes.
fn property_storage(
    property: &Property,
) -> Result<&'static [(&'static str, &'static str)], DatabaseError> {
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, Keep::Value) => {
            Ok(&[("", "INTEGER")])
        }
        (PropertyType::Text, Keep::Value) => Ok(&[("", "TEXT"), ("_fp", "BLOB")]),
        (PropertyType::Bytes, Keep::Value) => Ok(&[("", "BLOB"), ("_fp", "BLOB")]),
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => {
            Ok(&[("", "BLOB")])
        }
        (PropertyType::File, Keep::Value) => Ok(&[
            // One of these three says where the file is.
            ("_folder", "TEXT"),
            ("_attempt", "INTEGER"),
            ("_change_set", "INTEGER"),
            ("_index", "INTEGER"),
            ("_path", "TEXT"),
            ("_size", "INTEGER"),
            ("_mtime", "INTEGER"),
            ("_hash_again", "INTEGER"),
            ("_hash", "BLOB"),
        ]),
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Fingerprint | Keep::Hash,
        ) => Err(invalid_property_storage(property)),
    }
}

pub(crate) fn property_columns(
    id: PropertyId,
    property: &Property,
) -> Result<impl Iterator<Item = ColumnSpec<String>>, DatabaseError> {
    let storage = property_storage(property)?;
    Ok(storage
        .iter()
        .map(move |(suffix, sql_type)| (format!("p{}{suffix}", id.0), *sql_type, 0)))
}

/// The column of a property that is compared with fingerprints.
pub(crate) fn compared_column(
    id: PropertyId,
    property: &Property,
) -> Result<ColumnSpec<String>, DatabaseError> {
    property_columns(id, property)?
        .last()
        .ok_or_else(|| internal(format!("property '{}' has no column", property.name)))
}

/// The [`compared_column`] of each property. A facts table has those of the key, under the same names.
pub(crate) fn compared_columns<'a>(
    key_properties: impl Iterator<Item = (PropertyId, &'a Property)>,
) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    key_properties
        .map(|(id, property)| compared_column(id, property))
        .collect()
}

fn partition_columns(schema: &Schema) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns = vec![("partition_id".to_owned(), "INTEGER", 1)];
    columns.extend(compared_columns(properties_with_ids(
        schema.partition_properties(),
    ))?);
    Ok(columns)
}

fn fact_columns(kind: &Kind) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns = vec![
        ("fact_id".to_owned(), "INTEGER", 1),
        ("partition_id".to_owned(), "INTEGER", 0),
    ];
    columns.extend(compared_columns(kind.key_properties())?);
    Ok(columns)
}

pub(crate) fn names(columns: &[ColumnSpec<String>]) -> impl Iterator<Item = &str> {
    columns.iter().map(|(name, _, _)| name.as_str())
}

/// The columns of all properties of `kind`, in the order of the properties.
fn kind_columns(kind: &Kind) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns = Vec::new();
    for (id, property) in properties_with_ids(&kind.properties) {
        columns.extend(property_columns(id, property)?);
    }
    Ok(columns)
}

/// The columns of the versions table of `kind`: those of every version, then the properties.
pub(crate) fn version_columns(kind: &Kind) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns: Vec<_> = VERSION_META_COLUMNS
        .iter()
        .map(|&(name, sql_type, key)| (name.to_owned(), sql_type, key))
        .collect();
    columns.extend(kind_columns(kind)?);
    Ok(columns)
}

pub(crate) fn create_tables(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    check_size(schema)?;
    create_meta_tables(conn)?;
    insert_declaration_rows(conn, schema)?;
    create_partitions_table(conn, schema)?;
    create_run_tables(conn)?;
    for (id, kind) in schema.kinds_with_ids() {
        create_kind_tables(conn, schema, id, kind)?;
    }
    Ok(())
}

fn create_meta_tables(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE facts_meta (
             key TEXT PRIMARY KEY,
             int_value INTEGER
         );
         CREATE TABLE facts_files (
             files_id BLOB NOT NULL,
             in_use INTEGER NOT NULL
         );
         INSERT INTO facts_files (files_id, in_use) VALUES (randomblob(16), 0);
         CREATE TABLE facts_input_folders (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE
         );
         CREATE TABLE facts_partition_properties (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             prop_type INTEGER NOT NULL,
             keep INTEGER NOT NULL,
             role INTEGER NOT NULL
         );
         CREATE TABLE facts_kinds (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             table_name TEXT NOT NULL UNIQUE,
             declaration_version INTEGER NOT NULL
         );
         CREATE TABLE facts_properties (
             kind_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             prop_type INTEGER NOT NULL,
             keep INTEGER NOT NULL,
             role INTEGER NOT NULL,
             PRIMARY KEY (kind_position, position),
             UNIQUE (kind_position, name)
         );",
    )
    .map_err(map_sqlite_error)?;
    create_rule_tables(conn)?;

    for (key, value) in [
        ("format_version", FORMAT_VERSION),
        (NEXT_ID, 1),
        (NEXT_SAVE, 1),
        ("schema_version", SCHEMA_VERSION),
    ] {
        execute(
            conn,
            "INSERT INTO facts_meta (key, int_value) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    Ok(())
}

/// Creates the tables of declared rules.
fn create_rule_tables(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE facts_rules (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             implementation_version INTEGER NOT NULL,
             declaration_version INTEGER NOT NULL
         );
         CREATE TABLE facts_rule_outputs (
             rule_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             kind_position INTEGER NOT NULL,
             cardinality INTEGER NOT NULL,
             PRIMARY KEY (rule_position, position),
             UNIQUE (rule_position, kind_position)
         );
         CREATE TABLE facts_rule_inputs (
             rule_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             kind_position INTEGER NOT NULL,
             role INTEGER NOT NULL,
             projection INTEGER NOT NULL,
             PRIMARY KEY (rule_position, position),
             UNIQUE (rule_position, name)
         );
         CREATE TABLE facts_rule_input_properties (
             rule_position INTEGER NOT NULL,
             input_position INTEGER NOT NULL,
             property_position INTEGER NOT NULL,
             PRIMARY KEY (rule_position, input_position, property_position)
         );
         CREATE TABLE facts_rule_conditions (
             rule_position INTEGER NOT NULL,
             input_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             match_position INTEGER,
             property_position INTEGER NOT NULL,
             comparison INTEGER NOT NULL,
             constant BLOB,
             source_input_position INTEGER,
             source_property_position INTEGER,
             PRIMARY KEY (rule_position, input_position, position)
         );
         CREATE TABLE facts_rule_null_checks (
             rule_position INTEGER NOT NULL,
             input_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             match_position INTEGER,
             source_input_position INTEGER NOT NULL,
             source_property_position INTEGER NOT NULL,
             is_null INTEGER NOT NULL,
             PRIMARY KEY (rule_position, input_position, position)
         );
         CREATE TABLE facts_rule_picks (
             rule_position INTEGER NOT NULL,
             input_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             property_position INTEGER NOT NULL,
             pick_order INTEGER NOT NULL,
             PRIMARY KEY (rule_position, input_position, position)
         );",
    )
    .map_err(map_sqlite_error)
}

/// Creates the tables of runs and their attempts, which refer to the partitions.
fn create_run_tables(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE facts_runs (
             run_id INTEGER PRIMARY KEY,
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
             started_at INTEGER NOT NULL,
             ended_at INTEGER,
             ending INTEGER
         );
         CREATE TABLE facts_attempts (
             attempt_id INTEGER PRIMARY KEY,
             run_id INTEGER NOT NULL REFERENCES facts_runs(run_id),
             rule_position INTEGER NOT NULL,
             anchor_id INTEGER NOT NULL,
             implementation_version INTEGER NOT NULL,
             started_at INTEGER NOT NULL,
             ended_at INTEGER,
             ending INTEGER,
             error_kind INTEGER,
             error_message TEXT,
             error_details TEXT
         );
         CREATE TABLE facts_observations (
             attempt_id INTEGER NOT NULL REFERENCES facts_attempts(attempt_id),
             input_position INTEGER NOT NULL,
             version_id INTEGER NOT NULL,
             projection BLOB NOT NULL,
             PRIMARY KEY (attempt_id, input_position, version_id)
         ) WITHOUT ROWID;
         CREATE TABLE facts_searches (
             attempt_id INTEGER NOT NULL REFERENCES facts_attempts(attempt_id),
             input_position INTEGER NOT NULL,
             outcome INTEGER NOT NULL,
             PRIMARY KEY (attempt_id, input_position)
         ) WITHOUT ROWID;
         CREATE TABLE facts_search_values (
             attempt_id INTEGER NOT NULL REFERENCES facts_attempts(attempt_id),
             input_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             value BLOB,
             PRIMARY KEY (attempt_id, input_position, position)
         ) WITHOUT ROWID;
         CREATE TABLE facts_rerun_requests (
             request_id INTEGER PRIMARY KEY,
             rule_position INTEGER NOT NULL,
             anchor_id INTEGER NOT NULL,
             latest_attempt_id INTEGER REFERENCES facts_attempts(attempt_id),
             note TEXT NOT NULL,
             requested_at INTEGER NOT NULL
         );",
    )
    .map_err(map_sqlite_error)?;
    for (table, index, columns) in META_INDEX_SPECS {
        let sql = format!("CREATE INDEX {index} ON {table}({})", columns.join(", "));
        execute(conn, &sql, [])?;
    }
    Ok(())
}

fn insert_declaration_rows(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    for (position, name) in (0_i64..).zip(schema.input_folders()) {
        execute(
            conn,
            "INSERT INTO facts_input_folders (position, name) VALUES (?1, ?2)",
            params![position, name],
        )?;
    }

    for (id, property) in properties_with_ids(schema.partition_properties()) {
        let [property_type, keep, role] = encode_declaration(property);
        execute(
            conn,
            "INSERT INTO facts_partition_properties (position, name, prop_type, keep, role)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id.0, property.name, property_type, keep, role],
        )?;
    }

    for (kind_id, kind) in schema.kinds_with_ids() {
        execute(
            conn,
            "INSERT INTO facts_kinds (position, name, table_name, declaration_version)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                kind_id.0,
                kind.name,
                kind_table_prefix(kind_id),
                DECLARATION_VERSION
            ],
        )?;
        for (id, property) in properties_with_ids(&kind.properties) {
            let [property_type, keep, role] = encode_declaration(property);
            execute(
                conn,
                "INSERT INTO facts_properties
                 (kind_position, position, name, prop_type, keep, role)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![kind_id.0, id.0, property.name, property_type, keep, role],
            )?;
        }
    }
    insert_rules(conn, schema)
}

fn insert_rules(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    for (rule_id, rule) in schema.rules_with_ids() {
        execute(
            conn,
            "INSERT INTO facts_rules (position, name, implementation_version, declaration_version)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                rule_id.0,
                rule.name,
                rule.implementation_version.0,
                DECLARATION_VERSION
            ],
        )?;
        for (position, output) in (0_i64..).zip(&rule.outputs) {
            execute(
                conn,
                "INSERT INTO facts_rule_outputs (rule_position, position, kind_position, cardinality)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    rule_id.0,
                    position,
                    output.kind.0,
                    encode_cardinality(output.cardinality)
                ],
            )?;
        }
        for (id, input) in rule.inputs_with_ids() {
            let (projection, properties) = encode_projection(&input.projection);
            execute(
                conn,
                "INSERT INTO facts_rule_inputs
                 (rule_position, position, name, kind_position, role, projection)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    rule_id.0,
                    id.0,
                    input.name,
                    input.kind.0,
                    encode_input_role(&input.role),
                    projection
                ],
            )?;
            for property in properties {
                execute(
                    conn,
                    "INSERT INTO facts_rule_input_properties
                     (rule_position, input_position, property_position)
                     VALUES (?1, ?2, ?3)",
                    params![rule_id.0, id.0, property.0],
                )?;
            }
            insert_searches(conn, rule_id, id, input)?;
        }
    }
    Ok(())
}

/// Does not save what blocks the jobs. The declaration in the code decides that alone.
fn insert_searches(
    conn: &Connection,
    rule: RuleId,
    id: InputId,
    input: &Input,
) -> Result<(), DatabaseError> {
    match &input.role {
        InputRole::Anchor => Ok(()),
        InputRole::Lookup(lookup) => {
            insert_conditions(conn, rule, id, &lookup.conditions, &[])?;
            insert_null_checks(conn, rule, id, &lookup.null_checks, &[])?;
            insert_picks(conn, rule, id, &lookup.picks)
        }
        InputRole::LookupSet(lookup) => {
            insert_conditions(conn, rule, id, &lookup.conditions, &lookup.matches)?;
            insert_null_checks(conn, rule, id, &lookup.null_checks, &lookup.matches)
        }
    }
}

/// Saves the conditions of the lookup, then those of its matches.
fn insert_conditions(
    conn: &Connection,
    rule: RuleId,
    input: InputId,
    conditions: &[Condition],
    matches: &[Match],
) -> Result<(), DatabaseError> {
    let of_lookup = conditions.iter().map(|condition| (None, *condition));
    let of_matches = (0_i64..).zip(matches).flat_map(|(position, matched)| {
        matched.conditions.iter().map(move |it| {
            let condition = Condition {
                property: it.property,
                comparison: it.comparison,
                value: SearchedValue::Input(matched.set, it.set_property),
            };
            (Some(position), condition)
        })
    });
    for (position, (match_position, condition)) in (0_i64..).zip(of_lookup.chain(of_matches)) {
        let (constant, source) = match &condition.value {
            SearchedValue::Constant(value) => (value.as_ref().map(Fingerprint::as_bytes), None),
            SearchedValue::Input(input, property) => (None, Some((input.0, property.0))),
        };
        execute(
            conn,
            "INSERT INTO facts_rule_conditions
             (rule_position, input_position, position, match_position, property_position,
              comparison, constant, source_input_position, source_property_position)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                rule.0,
                input.0,
                position,
                match_position,
                condition.property.0,
                encode_comparison(condition.comparison),
                constant,
                source.map(|(input, _)| input),
                source.map(|(_, property)| property)
            ],
        )?;
    }
    Ok(())
}

/// Saves the null checks of the lookup, then those of its matches.
fn insert_null_checks(
    conn: &Connection,
    rule: RuleId,
    input: InputId,
    null_checks: &[(InputId, NullCheck)],
    matches: &[Match],
) -> Result<(), DatabaseError> {
    let of_lookup = null_checks
        .iter()
        .map(|(source, check)| (None, *source, *check));
    let of_matches = (0_i64..).zip(matches).flat_map(|(position, matched)| {
        let checks = matched.null_checks.iter();
        checks.map(move |check| (Some(position), matched.set, *check))
    });
    for (position, (match_position, source, check)) in (0_i64..).zip(of_lookup.chain(of_matches)) {
        execute(
            conn,
            "INSERT INTO facts_rule_null_checks
             (rule_position, input_position, position, match_position, source_input_position,
              source_property_position, is_null)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                rule.0,
                input.0,
                position,
                match_position,
                source.0,
                check.property.0,
                check.is_null
            ],
        )?;
    }
    Ok(())
}

fn insert_picks(
    conn: &Connection,
    rule: RuleId,
    input: InputId,
    picks: &[Pick],
) -> Result<(), DatabaseError> {
    for (position, pick) in (0_i64..).zip(picks) {
        execute(
            conn,
            "INSERT INTO facts_rule_picks
             (rule_position, input_position, position, property_position, pick_order)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                rule.0,
                input.0,
                position,
                pick.property.0,
                encode_pick_order(pick.order)
            ],
        )?;
    }
    Ok(())
}

fn create_partitions_table(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    let key = compared_columns(properties_with_ids(schema.partition_properties()))?;
    let table_sql = format!(
        "CREATE TABLE {PARTITIONS_TABLE} (partition_id INTEGER PRIMARY KEY{})",
        definitions(&key, " NOT NULL")
    );
    execute(conn, &table_sql, [])?;
    // Without key properties there is only one partition, and no column to index.
    if key.is_empty() {
        return Ok(());
    }
    let index_sql = format!(
        "CREATE UNIQUE INDEX {PARTITIONS_KEY_INDEX} ON {PARTITIONS_TABLE}({})",
        names(&key).collect::<Vec<_>>().join(", ")
    );
    execute(conn, &index_sql, [])
}

/// Defines `columns` after others in a table. `constraint` follows the type of each.
fn definitions(columns: &[ColumnSpec<String>], constraint: &str) -> String {
    columns
        .iter()
        .map(|(name, sql_type, _)| format!(",\n{name} {sql_type}{constraint}"))
        .collect::<Vec<_>>()
        .concat()
}

fn kind_current_view_sql(schema: &Schema, kind_id: KindId) -> Result<String, DatabaseError> {
    let source = JoinedFacts::new(schema, kind_id, Joined::Counted, Reads::Some)?;
    Ok(format!(
        "CREATE VIEW {} AS
{}SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.*
{}
WHERE v.retracted = 0",
        kind_current_view(kind_id),
        source.with,
        source.facts_with_version()
    ))
}

fn create_kind_tables(
    conn: &Connection,
    schema: &Schema,
    kind_id: KindId,
    kind: &Kind,
) -> Result<(), DatabaseError> {
    let facts_table = kind_facts_table(kind_id);
    let versions_table = kind_versions_table(kind_id);
    let idx_part = kind_facts_part_index(kind_id);
    let idx_part_key = kind_facts_part_key_index(kind_id);
    let idx_versions_fact = kind_versions_fact_index(kind_id);
    let version_indexes: Vec<String> = current_version_indexes(kind_id)
        .into_iter()
        .chain(lookup_indexes(schema, kind_id, kind)?)
        .chain(file_indexes(kind_id, kind))
        .map(|(sql, _)| sql)
        .collect();
    let version_indexes = version_indexes.join(";\n");

    let property_definitions = definitions(&kind_columns(kind)?, "");
    let current_view_sql = kind_current_view_sql(schema, kind_id)?;
    let key = compared_columns(kind.key_properties())?;
    let key_definitions = definitions(&key, " NOT NULL");
    let key_names = names(&key).collect::<Vec<_>>().join(", ");

    let sql = format!(
        "CREATE TABLE {facts_table} (
             fact_id INTEGER PRIMARY KEY,
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id){key_definitions}
         );
         CREATE INDEX {idx_part} ON {facts_table}(partition_id);
         CREATE UNIQUE INDEX {idx_part_key} ON {facts_table}(partition_id, {key_names});
         CREATE TABLE {versions_table} (
             version_id INTEGER PRIMARY KEY,
             fact_id INTEGER NOT NULL REFERENCES {facts_table}(fact_id),
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
             retracted INTEGER NOT NULL,
             note TEXT NOT NULL,
             recorded_at INTEGER NOT NULL,
             attempt_id INTEGER REFERENCES facts_attempts(attempt_id),
             made_by_rule INTEGER,
             made_by_anchor_id INTEGER,
             is_current INTEGER NOT NULL,
             joined INTEGER NOT NULL,
             jobs_version INTEGER,
             integrity BLOB NOT NULL{property_definitions}
         );
         CREATE INDEX {idx_versions_fact} ON {versions_table}(fact_id);
         {version_indexes};
         {current_view_sql};"
    );

    conn.execute_batch(&sql).map_err(map_sqlite_error)
}

pub(crate) fn read_schema(conn: &Connection) -> Result<Option<Schema>, DatabaseError> {
    let facts_objects = list_facts_objects(conn)?;
    let has_meta = facts_objects
        .iter()
        .any(|(obj_type, name)| obj_type == "table" && name == "facts_meta");
    if !has_meta {
        if facts_objects.is_empty() {
            return Ok(None);
        }
        let names: Vec<&str> = facts_objects
            .iter()
            .map(|(_, name)| name.as_str())
            .collect();
        return Err(damaged(format!(
            "missing facts_meta table while stray facts_* objects exist: {}",
            names.join(", ")
        )));
    }

    for (table, columns) in META_TABLE_SPECS {
        require_object(&facts_objects, "table", table)?;
        verify_table_columns(conn, table, columns)?;
    }

    let format_version = read_meta_i64(conn, "format_version")?;
    if format_version != Some(FORMAT_VERSION) {
        return Err(damaged(format!(
            "unsupported format_version: {format_version:?}"
        )));
    }

    let schema_version = read_meta_i64(conn, "schema_version")?;
    if schema_version != Some(SCHEMA_VERSION) {
        return Err(damaged(format!(
            "unsupported schema_version: {schema_version:?}"
        )));
    }

    for counter in [NEXT_ID, NEXT_SAVE] {
        read_counter(conn, counter)?;
    }

    let mut schema = Schema::default();
    load_input_folders(conn, &mut schema)?;
    load_partition_properties(conn, &mut schema)?;
    load_kinds(conn, &mut schema)?;
    load_properties(conn, &mut schema)?;
    load_rules(conn, &mut schema)?;
    load_rule_outputs(conn, &mut schema)?;
    load_rule_inputs(conn, &mut schema)?;
    schema
        .validate()
        .map_err(|err| damaged(format!("invalid saved schema: {err}")))?;
    check_size(&schema).map_err(|err| damaged(format!("invalid saved schema: {err}")))?;
    verify_structure(conn, &facts_objects, &schema)?;

    Ok(Some(schema))
}

fn read_meta_i64(conn: &Connection, key: &str) -> Result<Option<i64>, DatabaseError> {
    let values = query(
        conn,
        "SELECT int_value FROM facts_meta WHERE key = ?1",
        params![key],
        |mut columns| columns.optional_integer(key),
    )?;
    Ok(values.into_iter().next().flatten())
}

fn read_counter(conn: &Connection, counter: &str) -> Result<i64, DatabaseError> {
    match read_meta_i64(conn, counter)? {
        Some(next) if next >= 1 => Ok(next),
        other => Err(damaged(format!("invalid {counter} metadata: {other:?}"))),
    }
}

/// Returns the first of the next `count` numbers of [`NEXT_ID`] or [`NEXT_SAVE`], and moves on.
pub(crate) fn take_numbers(
    conn: &Connection,
    counter: &str,
    count: u32,
) -> Result<i64, DatabaseError> {
    let first = read_counter(conn, counter)?;
    let next = first
        .checked_add(i64::from(count))
        .ok_or_else(|| damaged(format!("{counter} overflow")))?;
    if count > 0 {
        execute(
            conn,
            "UPDATE facts_meta SET int_value = ?2 WHERE key = ?1",
            params![counter, next],
        )?;
    }
    Ok(first)
}

fn require_object(
    facts_objects: &[(String, String)],
    obj_type: &str,
    name: &str,
) -> Result<(), DatabaseError> {
    let exists = facts_objects
        .iter()
        .any(|(actual_type, actual_name)| actual_type == obj_type && actual_name == name);
    if exists {
        Ok(())
    } else {
        Err(damaged(format!("missing {obj_type} '{name}'")))
    }
}

fn verify_structure(
    conn: &Connection,
    facts_objects: &[(String, String)],
    schema: &Schema,
) -> Result<(), DatabaseError> {
    let mut expected_objects: HashSet<(&str, String)> = META_TABLE_SPECS
        .iter()
        .map(|(table, _)| ("table", (*table).to_owned()))
        .collect();

    for (table, index, columns) in META_INDEX_SPECS {
        require_object(facts_objects, "index", index)?;
        expected_objects.insert(("index", index.to_owned()));
        verify_index(conn, table, index, false, columns)?;
    }

    let partition_columns = partition_columns(schema)?;
    require_object(facts_objects, "table", PARTITIONS_TABLE)?;
    expected_objects.insert(("table", PARTITIONS_TABLE.to_owned()));
    verify_table_columns(conn, PARTITIONS_TABLE, &partition_columns)?;
    if !schema.partition_properties().is_empty() {
        require_object(facts_objects, "index", PARTITIONS_KEY_INDEX)?;
        expected_objects.insert(("index", PARTITIONS_KEY_INDEX.to_owned()));
        let key: Vec<&str> = names(&partition_columns).skip(1).collect();
        verify_index(conn, PARTITIONS_TABLE, PARTITIONS_KEY_INDEX, true, &key)?;
    }

    for (kind_id, kind) in schema.kinds_with_ids() {
        let facts_table = kind_facts_table(kind_id);
        let versions_table = kind_versions_table(kind_id);
        let current_view = kind_current_view(kind_id);
        let idx_part = kind_facts_part_index(kind_id);
        let idx_part_key = kind_facts_part_key_index(kind_id);
        let idx_versions_fact = kind_versions_fact_index(kind_id);

        for (obj_type, name) in [
            ("table", &facts_table),
            ("table", &versions_table),
            ("view", &current_view),
            ("index", &idx_part),
            ("index", &idx_part_key),
            ("index", &idx_versions_fact),
        ] {
            require_object(facts_objects, obj_type, name)?;
            expected_objects.insert((obj_type, name.clone()));
        }
        let lookup_indexes = lookup_indexes(schema, kind_id, kind)?;
        for (sql, index) in current_version_indexes(kind_id)
            .into_iter()
            .chain(lookup_indexes)
            .chain(file_indexes(kind_id, kind))
        {
            verify_sql(conn, "index", &index, &sql)?;
            expected_objects.insert(("index", index));
        }

        let version_columns = version_columns(kind)?;
        let mut view_columns = vec![
            ("_partition_id".to_owned(), "INTEGER", 0),
            ("_fact_id".to_owned(), "INTEGER", 0),
        ];
        view_columns.extend(
            version_columns
                .iter()
                .map(|(name, sql_type, _)| (name.clone(), *sql_type, 0)),
        );
        verify_table_columns(conn, &facts_table, &fact_columns(kind)?)?;
        verify_table_columns(conn, &versions_table, &version_columns)?;
        verify_table_columns(conn, &current_view, &view_columns)?;
        let view_sql = kind_current_view_sql(schema, kind_id)?;
        verify_sql(conn, "view", &current_view, &view_sql)?;

        let key = compared_columns(kind.key_properties())?;
        let mut unique_columns = vec!["partition_id"];
        unique_columns.extend(names(&key));
        for (table, index, unique, columns) in [
            (&facts_table, &idx_part, false, &["partition_id"][..]),
            (&facts_table, &idx_part_key, true, unique_columns.as_slice()),
            (&versions_table, &idx_versions_fact, false, &["fact_id"]),
        ] {
            verify_index(conn, table, index, unique, columns)?;
        }
    }

    for (obj_type, name) in facts_objects {
        if !expected_objects.contains(&(obj_type.as_str(), name.clone())) {
            return Err(damaged(format!(
                "unexpected {obj_type} '{name}' in facts_* namespace"
            )));
        }
    }

    Ok(())
}

fn verify_sql(
    conn: &Connection,
    obj_type: &str,
    name: &str,
    expected_sql: &str,
) -> Result<(), DatabaseError> {
    let definitions = query(
        conn,
        "SELECT sql FROM sqlite_master WHERE type = ?1 AND name = ?2",
        params![obj_type, name],
        |mut columns| Ok(columns.text("sqlite_master.sql")?.to_owned()),
    )?;
    let Some(actual_sql) = definitions.first() else {
        return Err(damaged(format!("missing {obj_type} '{name}'")));
    };
    if normalize_sql(actual_sql) != normalize_sql(expected_sql) {
        return Err(damaged(format!(
            "{obj_type} '{name}' has unexpected SQL definition"
        )));
    }
    Ok(())
}

fn normalize_sql(sql: &str) -> String {
    sql.trim()
        .trim_end_matches(';')
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn verify_table_columns(
    conn: &Connection,
    table: &str,
    expected: &[ColumnSpec<impl AsRef<str>>],
) -> Result<(), DatabaseError> {
    let actual = query(
        conn,
        "SELECT name, type, pk, hidden FROM pragma_table_xinfo(?1)",
        params![table],
        |mut columns| {
            let name = columns.text("table_xinfo.name")?.to_owned();
            let sql_type = columns.text("table_xinfo.type")?.to_ascii_uppercase();
            let key = columns.integer("table_xinfo.pk")?;
            if columns.integer("table_xinfo.hidden")? != 0 {
                return Err(damaged(format!(
                    "unexpected hidden or generated column '{name}' on object '{table}'"
                )));
            }
            Ok((name, sql_type, key))
        },
    )?;

    if actual.len() != expected.len() {
        return Err(damaged(format!(
            "object '{table}' has {} columns, expected {}",
            actual.len(),
            expected.len()
        )));
    }

    for (exp_name, exp_type, exp_pk) in expected {
        let exp_name = exp_name.as_ref();
        let Some((_, actual_type, actual_pk)) = actual.iter().find(|(name, _, _)| name == exp_name)
        else {
            return Err(damaged(format!(
                "missing column '{exp_name}' on object '{table}'"
            )));
        };
        if actual_type != exp_type {
            return Err(damaged(format!(
                "column '{exp_name}' on object '{table}' has type '{actual_type}', expected '{exp_type}'"
            )));
        }
        if actual_pk != exp_pk {
            return Err(damaged(format!(
                "column '{exp_name}' on object '{table}' has primary key position {actual_pk}, expected {exp_pk}"
            )));
        }
    }
    Ok(())
}

/// Accepts the columns in any order, because an index keeps its order when columns are renamed.
fn verify_index(
    conn: &Connection,
    table: &str,
    index_name: &str,
    expected_unique: bool,
    expected_columns: &[&str],
) -> Result<(), DatabaseError> {
    let found = query(
        conn,
        "SELECT \"unique\", partial FROM pragma_index_list(?1) WHERE name = ?2",
        params![table, index_name],
        |mut columns| {
            let unique = columns.integer("index_list.unique")? != 0;
            let partial = columns.integer("index_list.partial")? != 0;
            Ok((unique, partial))
        },
    )?;
    let Some(&(actual_unique, actual_partial)) = found.first() else {
        return Err(damaged(format!(
            "missing index '{index_name}' on table '{table}'"
        )));
    };
    if actual_unique != expected_unique {
        return Err(damaged(format!(
            "index '{index_name}' on table '{table}' has unique={actual_unique}, expected {expected_unique}"
        )));
    }
    if actual_partial {
        return Err(damaged(format!(
            "index '{index_name}' on table '{table}' must not be a partial index"
        )));
    }

    let actual_names = query(
        conn,
        "SELECT name FROM pragma_index_info(?1) ORDER BY seqno",
        params![index_name],
        |mut columns| Ok(columns.text("index_info.name")?.to_owned()),
    )?;
    let mut sorted_names: Vec<&str> = actual_names.iter().map(String::as_str).collect();
    sorted_names.sort_unstable();
    let mut sorted_columns = expected_columns.to_vec();
    sorted_columns.sort_unstable();
    if sorted_names != sorted_columns {
        return Err(damaged(format!(
            "index '{index_name}' on table '{table}' has columns {actual_names:?}, expected {expected_columns:?}"
        )));
    }
    Ok(())
}

fn list_facts_objects(conn: &Connection) -> Result<Vec<(String, String)>, DatabaseError> {
    query(
        conn,
        "SELECT type, name FROM sqlite_master
         WHERE LOWER(name) LIKE 'facts\\_%' ESCAPE '\\'
         ORDER BY name ASC",
        [],
        |mut columns| {
            let obj_type = columns.text("sqlite_master.type")?.to_owned();
            let name = columns.text("sqlite_master.name")?.to_owned();
            Ok((obj_type, name))
        },
    )
}

fn load_input_folders(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT position, name FROM facts_input_folders ORDER BY position ASC",
        [],
        |mut columns| {
            read_position(&mut columns, "input folder", schema.input_folders().len())?;
            let name = columns.text("facts_input_folders.name")?;
            schema
                .add_input_folder(name)
                .map_err(|err| damaged(format!("invalid saved input folder: {err}")))
        },
    )?;
    Ok(())
}

fn load_partition_properties(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT position, name, prop_type, keep, role
         FROM facts_partition_properties
         ORDER BY position ASC",
        [],
        |mut columns| {
            let expected = schema.partition_properties().len();
            read_position(&mut columns, "partition property", expected)?;
            schema
                .add_partition_property(read_declaration(&mut columns)?)
                .map_err(|err| damaged(format!("invalid saved partition property: {err}")))
        },
    )?;
    Ok(())
}

fn load_kinds(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT position, name, table_name, declaration_version
         FROM facts_kinds
         ORDER BY position ASC",
        [],
        |mut columns| {
            read_position(&mut columns, "kind", schema.kinds().len())?;
            let name = columns.text("facts_kinds.name")?;
            let table_name = columns.text("facts_kinds.table_name")?;
            let declaration_version = columns.integer("facts_kinds.declaration_version")?;
            let kind_id = schema
                .add_kind(name)
                .map_err(|err| damaged(format!("invalid saved kind: {err}")))?;
            let expected_table = kind_table_prefix(kind_id);
            if table_name != expected_table {
                return Err(damaged(format!(
                    "kind '{name}' has unexpected table_name '{table_name}', expected '{expected_table}'"
                )));
            }
            if declaration_version < 1 {
                return Err(damaged(format!(
                    "kind '{name}' has invalid declaration_version {declaration_version}"
                )));
            }
            Ok(())
        },
    )?;
    Ok(())
}

fn load_properties(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT kind_position, position, name, prop_type, keep, role
         FROM facts_properties
         ORDER BY kind_position ASC, position ASC",
        [],
        |mut columns| {
            let kind_position = columns.integer("facts_properties.kind_position")?;
            let kind_id = u32::try_from(kind_position).ok().map(KindId);
            let (kind_id, kind) = kind_id
                .and_then(|id| schema.kind(id).map(|kind| (id, kind)))
                .ok_or_else(|| {
                    damaged(format!(
                        "unknown kind_position {kind_position} in facts_properties"
                    ))
                })?;
            read_position(&mut columns, "property", kind.properties.len())?;
            schema
                .add_property(kind_id, read_declaration(&mut columns)?)
                .map_err(|err| damaged(format!("invalid saved property: {err}")))
        },
    )?;
    Ok(())
}

fn load_rules(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT position, name, implementation_version, declaration_version
         FROM facts_rules
         ORDER BY position ASC",
        [],
        |mut columns| {
            read_position(&mut columns, "rule", schema.rules().len())?;
            let name = columns.text("facts_rules.name")?;
            let version = columns.integer("facts_rules.implementation_version")?;
            let version = u32::try_from(version)
                .map(ImplementationVersion)
                .map_err(|err| {
                    damaged(format!(
                        "rule '{name}' has invalid implementation_version {version}: {err}"
                    ))
                })?;
            let declaration_version = columns.integer("facts_rules.declaration_version")?;
            if declaration_version < 1 {
                return Err(damaged(format!(
                    "rule '{name}' has invalid declaration_version {declaration_version}"
                )));
            }
            schema
                .add_rule(name, version)
                .map_err(|err| damaged(format!("invalid saved rule: {err}")))
        },
    )?;
    Ok(())
}

fn load_rule_outputs(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT rule_position, position, kind_position, cardinality
         FROM facts_rule_outputs
         ORDER BY rule_position ASC, position ASC",
        [],
        |mut columns| {
            let rule = RuleId(read_id(&mut columns, "facts_rule_outputs.rule_position")?);
            let expected = schema.rule(rule).map_or(0, |rule| rule.outputs.len());
            read_position(&mut columns, "output", expected)?;
            let kind = KindId(read_id(&mut columns, "facts_rule_outputs.kind_position")?);
            let cardinality =
                decode_cardinality(columns.integer("facts_rule_outputs.cardinality")?)?;
            schema
                .add_output(rule, kind, cardinality)
                .map_err(|err| damaged(format!("invalid saved output: {err}")))
        },
    )?;
    Ok(())
}

fn load_rule_inputs(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    query(
        conn,
        "SELECT rule_position, position, name, kind_position, role, projection
         FROM facts_rule_inputs
         ORDER BY rule_position ASC, position ASC",
        [],
        |mut columns| {
            let rule = RuleId(read_id(&mut columns, "facts_rule_inputs.rule_position")?);
            let expected = schema.rule(rule).map_or(0, |rule| rule.inputs.len());
            read_position(&mut columns, "input", expected)?;
            let name = columns.text("facts_rule_inputs.name")?;
            let kind = KindId(read_id(&mut columns, "facts_rule_inputs.kind_position")?);
            let invalid = |err| damaged(format!("invalid saved input: {err}"));
            let input = match columns.integer("facts_rule_inputs.role")? {
                ANCHOR => schema.add_anchor(rule, name, kind).map_err(invalid)?,
                code @ (LOOKUP | LOOKUP_SET) => {
                    let input = if code == LOOKUP {
                        schema.add_lookup(rule, name, kind)
                    } else {
                        schema.add_lookup_set(rule, name, kind)
                    }
                    .map_err(invalid)?;
                    load_searches(conn, schema, rule, input)?;
                    load_picks(conn, schema, rule, input)?;
                    input
                }
                other => return Err(damaged(format!("unknown input role code: {other}"))),
            };
            match columns.integer("facts_rule_inputs.projection")? {
                WHOLE_FACT => Ok(()),
                PROPERTIES => {
                    let properties = load_projected_properties(conn, rule, input)?;
                    schema
                        .invalidate_when_any_of_these_change(rule, input, &properties)
                        .map_err(invalid)
                }
                EXISTENCE => schema
                    .invalidate_only_by_existence(rule, input)
                    .map_err(invalid),
                other => Err(damaged(format!("an input has invalid projection {other}"))),
            }
        },
    )?;
    refuse_stray_projected_properties(conn)?;
    refuse_stray_lookup_parts(conn, "facts_rule_conditions", "condition")?;
    refuse_stray_lookup_parts(conn, "facts_rule_null_checks", "null check")?;
    refuse_stray_lookup_parts(conn, "facts_rule_picks", "pick")
}

/// Loads what an input searches with: its conditions, null checks and matches.
fn load_searches(
    conn: &Connection,
    schema: &mut Schema,
    rule: RuleId,
    input: InputId,
) -> Result<(), DatabaseError> {
    let mut matches = Vec::new();
    load_conditions(conn, schema, rule, input, &mut matches)?;
    load_null_checks(conn, schema, rule, input, &mut matches)?;
    for matched in matches {
        schema
            .add_match(rule, input, matched)
            .map_err(|err| damaged(format!("invalid saved match: {err}")))?;
    }
    Ok(())
}

/// Adds the conditions of matches to `matches` instead of the schema.
fn load_conditions(
    conn: &Connection,
    schema: &mut Schema,
    rule: RuleId,
    input: InputId,
    matches: &mut Vec<Match>,
) -> Result<(), DatabaseError> {
    let mut expected = 0_usize;
    query(
        conn,
        "SELECT position, match_position, property_position, comparison, constant,
                source_input_position, source_property_position
         FROM facts_rule_conditions
         WHERE rule_position = ?1 AND input_position = ?2
         ORDER BY position ASC",
        params![rule.0, input.0],
        |mut columns| {
            read_position(&mut columns, "condition", expected)?;
            expected = expected.saturating_add(1);
            let match_position = read_optional_id(&mut columns, "match_position")?;
            let property = PropertyId(read_id(&mut columns, "property_position")?);
            let comparison = decode_comparison(columns.integer("comparison")?)?;
            let constant = columns.optional_blob("constant")?;
            let source_input = read_optional_id(&mut columns, "source_input_position")?;
            let source_property = read_optional_id(&mut columns, "source_property_position")?;
            let value = match (constant, source_input, source_property) {
                (None, None, None) => SearchedValue::Constant(None),
                (Some(bytes), None, None) => Fingerprint::from_bytes(bytes)
                    .map(|value| SearchedValue::Constant(Some(value)))
                    .ok_or_else(|| damaged("the constant of a condition is too long"))?,
                (None, Some(input), Some(property)) => {
                    SearchedValue::Input(InputId(input), PropertyId(property))
                }
                _ => {
                    return Err(damaged("a condition has both a constant and a source"));
                }
            };
            match (match_position, value) {
                (None, _) => schema
                    .add_condition(
                        rule,
                        input,
                        Condition {
                            property,
                            comparison,
                            value,
                        },
                    )
                    .map_err(|err| damaged(format!("invalid saved condition: {err}"))),
                (Some(position), SearchedValue::Input(set, set_property)) => {
                    let position = usize::try_from(position).map_err(internal)?;
                    if position == matches.len() {
                        matches.push(Match {
                            set,
                            conditions: Vec::new(),
                            null_checks: Vec::new(),
                            blocks: MatchBlocks::Never,
                        });
                    }
                    let current = require_match(matches, position, set)?;
                    current.conditions.push(MatchCondition {
                        property,
                        comparison,
                        set_property,
                    });
                    Ok(())
                }
                (Some(_), SearchedValue::Constant(_)) => {
                    Err(damaged("a match compares with a constant"))
                }
            }
        },
    )?;
    Ok(())
}

/// Adds the null checks of matches to `matches` instead of the schema.
fn load_null_checks(
    conn: &Connection,
    schema: &mut Schema,
    rule: RuleId,
    input: InputId,
    matches: &mut [Match],
) -> Result<(), DatabaseError> {
    let mut expected = 0_usize;
    query(
        conn,
        "SELECT position, match_position, source_input_position, source_property_position, is_null
         FROM facts_rule_null_checks
         WHERE rule_position = ?1 AND input_position = ?2
         ORDER BY position ASC",
        params![rule.0, input.0],
        |mut columns| {
            read_position(&mut columns, "null check", expected)?;
            expected = expected.saturating_add(1);
            let match_position = read_optional_id(&mut columns, "match_position")?;
            let source = InputId(read_id(&mut columns, "source_input_position")?);
            let property = PropertyId(read_id(&mut columns, "source_property_position")?);
            let is_null = match columns.integer("is_null")? {
                0 => false,
                1 => true,
                other => return Err(damaged(format!("a null check has invalid is_null {other}"))),
            };
            let check = NullCheck { property, is_null };
            let Some(position) = match_position else {
                return schema
                    .add_null_check(rule, input, source, check)
                    .map_err(|err| damaged(format!("invalid saved null check: {err}")));
            };
            let position = usize::try_from(position).map_err(internal)?;
            let current = require_match(matches, position, source)?;
            current.null_checks.push(check);
            Ok(())
        },
    )?;
    Ok(())
}

/// Returns the match at `position`, which must be with the facts of `set`.
fn require_match(
    matches: &mut [Match],
    position: usize,
    set: InputId,
) -> Result<&mut Match, DatabaseError> {
    matches
        .get_mut(position)
        .filter(|matched| matched.set == set)
        .ok_or_else(|| {
            damaged(format!(
                "a lookup has no match {position} with input {}",
                set.0
            ))
        })
}

fn load_picks(
    conn: &Connection,
    schema: &mut Schema,
    rule: RuleId,
    input: InputId,
) -> Result<(), DatabaseError> {
    let mut expected = 0_usize;
    query(
        conn,
        "SELECT position, property_position, pick_order
         FROM facts_rule_picks
         WHERE rule_position = ?1 AND input_position = ?2
         ORDER BY position ASC",
        params![rule.0, input.0],
        |mut columns| {
            read_position(&mut columns, "pick", expected)?;
            expected = expected.saturating_add(1);
            let property = PropertyId(read_id(&mut columns, "property_position")?);
            let order = decode_pick_order(columns.integer("pick_order")?)?;
            schema
                .add_pick(rule, input, Pick { order, property })
                .map_err(|err| damaged(format!("invalid saved pick: {err}")))
        },
    )?;
    Ok(())
}

/// Only lookups may have rows in `table`.
fn refuse_stray_lookup_parts(
    conn: &Connection,
    table: &str,
    what: &str,
) -> Result<(), DatabaseError> {
    let stray = query(
        conn,
        &format!(
            "SELECT p.rule_position, p.input_position
             FROM {table} p
             LEFT JOIN facts_rule_inputs i
                 ON i.rule_position = p.rule_position AND i.position = p.input_position
             WHERE i.role IS NOT ?1 AND i.role IS NOT ?2
             LIMIT 1"
        ),
        params![LOOKUP, LOOKUP_SET],
        |mut columns| {
            Ok((
                columns.integer("rule_position")?,
                columns.integer("input_position")?,
            ))
        },
    )?;
    match stray.first() {
        None => Ok(()),
        Some((rule, input)) => Err(damaged(format!(
            "input {input} of rule {rule} has a {what} but is no lookup"
        ))),
    }
}

/// Only inputs that are invalidated by some properties may have rows for them.
fn refuse_stray_projected_properties(conn: &Connection) -> Result<(), DatabaseError> {
    let stray = query(
        conn,
        "SELECT p.rule_position, p.input_position
         FROM facts_rule_input_properties p
         LEFT JOIN facts_rule_inputs i
             ON i.rule_position = p.rule_position AND i.position = p.input_position
         WHERE i.projection IS NOT ?1
         LIMIT 1",
        params![PROPERTIES],
        |mut columns| {
            Ok((
                columns.integer("rule_position")?,
                columns.integer("input_position")?,
            ))
        },
    )?;
    match stray.first() {
        None => Ok(()),
        Some((rule, input)) => Err(damaged(format!(
            "input {input} of rule {rule} has properties that it does not declare"
        ))),
    }
}

fn load_projected_properties(
    conn: &Connection,
    rule: RuleId,
    input: InputId,
) -> Result<Vec<PropertyId>, DatabaseError> {
    query(
        conn,
        "SELECT property_position
         FROM facts_rule_input_properties
         WHERE rule_position = ?1 AND input_position = ?2
         ORDER BY property_position ASC",
        params![rule.0, input.0],
        |mut columns| {
            let position = read_id(
                &mut columns,
                "facts_rule_input_properties.property_position",
            )?;
            Ok(PropertyId(position))
        },
    )
}

/// Reads the position of another declaration.
pub(crate) fn read_id(columns: &mut Columns<'_>, name: &str) -> Result<u32, DatabaseError> {
    let position = columns.integer(name)?;
    u32::try_from(position).map_err(|err| {
        damaged(format!(
            "column '{name}' has invalid value {position}: {err}"
        ))
    })
}

fn read_optional_id(columns: &mut Columns<'_>, name: &str) -> Result<Option<u32>, DatabaseError> {
    columns
        .optional_integer(name)?
        .map(|position| {
            u32::try_from(position).map_err(|err| {
                damaged(format!(
                    "column '{name}' has invalid value {position}: {err}"
                ))
            })
        })
        .transpose()
}

/// Reads a position and checks that it follows the `expected` declarations before it.
fn read_position(
    columns: &mut Columns<'_>,
    what: &str,
    expected: usize,
) -> Result<(), DatabaseError> {
    let position = columns.integer("position")?;
    if usize::try_from(position) != Ok(expected) {
        return Err(damaged(format!(
            "non-contiguous {what} position {position}, expected {expected}"
        )));
    }
    Ok(())
}

/// Reads the name, type, keep and role of a property.
fn read_declaration(columns: &mut Columns<'_>) -> Result<Property, DatabaseError> {
    Ok(Property {
        name: columns.text("name")?.to_owned(),
        property_type: decode_property_type(columns.integer("prop_type")?)?,
        keep: decode_keep(columns.integer("keep")?)?,
        role: decode_property_role(columns.integer("role")?)?,
    })
}

fn encode_declaration(property: &Property) -> [i64; 3] {
    [
        encode_property_type(property.property_type),
        encode_keep(property.keep),
        encode_property_role(property.role),
    ]
}

fn encode_property_type(property_type: PropertyType) -> i64 {
    match property_type {
        PropertyType::Integer => 0,
        PropertyType::Timestamp => 1,
        PropertyType::Boolean => 2,
        PropertyType::Text => 3,
        PropertyType::Bytes => 4,
        PropertyType::File => 5,
    }
}

fn decode_property_type(code: i64) -> Result<PropertyType, DatabaseError> {
    match code {
        0 => Ok(PropertyType::Integer),
        1 => Ok(PropertyType::Timestamp),
        2 => Ok(PropertyType::Boolean),
        3 => Ok(PropertyType::Text),
        4 => Ok(PropertyType::Bytes),
        5 => Ok(PropertyType::File),
        _ => Err(damaged(format!("unknown property type code: {code}"))),
    }
}

fn encode_keep(keep: Keep) -> i64 {
    match keep {
        Keep::Value => 0,
        Keep::Fingerprint => 1,
        Keep::Hash => 2,
    }
}

fn decode_keep(code: i64) -> Result<Keep, DatabaseError> {
    match code {
        0 => Ok(Keep::Value),
        1 => Ok(Keep::Fingerprint),
        2 => Ok(Keep::Hash),
        _ => Err(damaged(format!("unknown keep code: {code}"))),
    }
}

fn encode_property_role(role: PropertyRole) -> i64 {
    match role {
        PropertyRole::Key => 0,
        PropertyRole::Required => 1,
        PropertyRole::Optional => 2,
    }
}

fn decode_property_role(code: i64) -> Result<PropertyRole, DatabaseError> {
    match code {
        0 => Ok(PropertyRole::Key),
        1 => Ok(PropertyRole::Required),
        2 => Ok(PropertyRole::Optional),
        _ => Err(damaged(format!("unknown property role code: {code}"))),
    }
}

fn encode_cardinality(cardinality: Cardinality) -> i64 {
    match cardinality {
        Cardinality::One => 0,
        Cardinality::Optional => 1,
        Cardinality::Many => 2,
    }
}

fn decode_cardinality(code: i64) -> Result<Cardinality, DatabaseError> {
    match code {
        0 => Ok(Cardinality::One),
        1 => Ok(Cardinality::Optional),
        2 => Ok(Cardinality::Many),
        _ => Err(damaged(format!("unknown cardinality code: {code}"))),
    }
}

fn encode_projection(projection: &Projection) -> (i64, &[PropertyId]) {
    match projection {
        Projection::WholeFact => (WHOLE_FACT, &[]),
        Projection::Properties(properties) => (PROPERTIES, properties),
        Projection::Existence => (EXISTENCE, &[]),
    }
}

fn encode_input_role(role: &InputRole) -> i64 {
    match role {
        InputRole::Anchor => ANCHOR,
        InputRole::Lookup(_) => LOOKUP,
        InputRole::LookupSet(_) => LOOKUP_SET,
    }
}

fn encode_comparison(comparison: Comparison) -> i64 {
    match comparison {
        Comparison::Equal => 0,
        Comparison::NotEqual => 1,
    }
}

fn decode_comparison(code: i64) -> Result<Comparison, DatabaseError> {
    match code {
        0 => Ok(Comparison::Equal),
        1 => Ok(Comparison::NotEqual),
        _ => Err(damaged(format!("unknown comparison code: {code}"))),
    }
}

fn encode_pick_order(order: PickOrder) -> i64 {
    match order {
        PickOrder::Min => 0,
        PickOrder::Max => 1,
    }
}

fn decode_pick_order(code: i64) -> Result<PickOrder, DatabaseError> {
    match code {
        0 => Ok(PickOrder::Min),
        1 => Ok(PickOrder::Max),
        _ => Err(damaged(format!("unknown pick order code: {code}"))),
    }
}

pub(crate) fn invalid_property_storage(property: &Property) -> DatabaseError {
    internal(format!(
        "property '{}' of type {:?} cannot keep its {:?}",
        property.name, property.property_type, property.keep
    ))
}
