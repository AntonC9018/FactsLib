//! SQLite metadata tables, per-kind tables/views, and schema persistence.

use std::collections::HashSet;

use facts_core::{
    DatabaseError, Keep, Kind, KindId, Property, PropertyId, PropertyRole, PropertyType, Schema,
    properties_with_ids,
};
use rusqlite::{Connection, params};

use crate::columns::{Columns, execute, query};
use crate::error::{damaged, internal, map_sqlite_error};

const FORMAT_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 1;
const DECLARATION_VERSION: i64 = 1;

/// The name, type and position in the primary key (0 if not in it) of a column.
pub(crate) type ColumnSpec<Name> = (Name, &'static str, i64);

/// The tables whose columns do not depend on the declarations.
const META_TABLE_SPECS: [(&str, &[ColumnSpec<&'static str>]); 5] = [
    (
        "facts_meta",
        &[("key", "TEXT", 1), ("int_value", "INTEGER", 0)],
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
];

const PARTITIONS_TABLE: &str = "facts_partitions";
const PARTITIONS_KEY_INDEX: &str = "facts_idx_partitions_key";

const VERSION_META_COLUMNS: [ColumnSpec<&'static str>; 7] = [
    ("version_id", "INTEGER", 1),
    ("fact_id", "INTEGER", 0),
    ("partition_id", "INTEGER", 0),
    ("retracted", "INTEGER", 0),
    ("note", "TEXT", 0),
    ("recorded_at", "INTEGER", 0),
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

fn kind_facts_current_ver_index(kind: KindId) -> String {
    format!("facts_idx_k{}_facts_current_ver", kind.0)
}

fn kind_versions_fact_index(kind: KindId) -> String {
    format!("facts_idx_k{}_versions_fact", kind.0)
}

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
            ("_folder", "TEXT"),
            ("_path", "TEXT"),
            ("_size", "INTEGER"),
            ("_mtime", "INTEGER"),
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

/// The columns that store a key. They are named as in the versions table.
pub(crate) fn key_columns<'a>(
    key_properties: impl Iterator<Item = (PropertyId, &'a Property)>,
) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    key_properties
        .map(|(id, property)| compared_column(id, property))
        .collect()
}

fn partition_columns(schema: &Schema) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns = vec![("partition_id".to_owned(), "INTEGER", 1)];
    columns.extend(key_columns(properties_with_ids(
        schema.partition_properties(),
    ))?);
    Ok(columns)
}

fn fact_columns(kind: &Kind) -> Result<Vec<ColumnSpec<String>>, DatabaseError> {
    let mut columns = vec![
        ("fact_id".to_owned(), "INTEGER", 1),
        ("partition_id".to_owned(), "INTEGER", 0),
    ];
    columns.extend(key_columns(kind.key_properties())?);
    columns.push(("current_version_id".to_owned(), "INTEGER", 0));
    Ok(columns)
}

fn names(columns: &[ColumnSpec<String>]) -> impl Iterator<Item = &str> {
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
    create_meta_tables(conn)?;
    insert_declaration_rows(conn, schema)?;
    create_partitions_table(conn, schema)?;
    for (id, kind) in schema.kinds_with_ids() {
        create_kind_tables(conn, id, kind)?;
    }
    Ok(())
}

fn create_meta_tables(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE facts_meta (
             key TEXT PRIMARY KEY,
             int_value INTEGER
         );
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

    for (key, value) in [
        ("format_version", FORMAT_VERSION),
        ("next_id", 1),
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
    Ok(())
}

fn create_partitions_table(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    let key = key_columns(properties_with_ids(schema.partition_properties()))?;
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

fn kind_current_view_sql(kind_id: KindId) -> String {
    let facts_table = kind_facts_table(kind_id);
    let versions_table = kind_versions_table(kind_id);
    let current_view = kind_current_view(kind_id);
    format!(
        "CREATE VIEW {current_view} AS \
         SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.* \
         FROM {facts_table} f \
         JOIN {versions_table} v ON v.version_id = f.current_version_id \
         WHERE v.retracted = 0"
    )
}

fn create_kind_tables(
    conn: &Connection,
    kind_id: KindId,
    kind: &Kind,
) -> Result<(), DatabaseError> {
    let facts_table = kind_facts_table(kind_id);
    let versions_table = kind_versions_table(kind_id);
    let idx_part = kind_facts_part_index(kind_id);
    let idx_part_key = kind_facts_part_key_index(kind_id);
    let idx_current_ver = kind_facts_current_ver_index(kind_id);
    let idx_versions_fact = kind_versions_fact_index(kind_id);

    let property_definitions = definitions(&kind_columns(kind)?, "");
    let current_view_sql = kind_current_view_sql(kind_id);
    let key = key_columns(kind.key_properties())?;
    let key_definitions = definitions(&key, " NOT NULL");
    let key_names = names(&key).collect::<Vec<_>>().join(", ");

    let sql = format!(
        "CREATE TABLE {facts_table} (
             fact_id INTEGER PRIMARY KEY,
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id){key_definitions},
             current_version_id INTEGER
         );
         CREATE INDEX {idx_part} ON {facts_table}(partition_id);
         CREATE UNIQUE INDEX {idx_part_key} ON {facts_table}(partition_id, {key_names});
         CREATE INDEX {idx_current_ver} ON {facts_table}(current_version_id);
         CREATE TABLE {versions_table} (
             version_id INTEGER PRIMARY KEY,
             fact_id INTEGER NOT NULL REFERENCES {facts_table}(fact_id),
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
             retracted INTEGER NOT NULL,
             note TEXT NOT NULL,
             recorded_at INTEGER NOT NULL,
             integrity BLOB NOT NULL{property_definitions}
         );
         CREATE INDEX {idx_versions_fact} ON {versions_table}(fact_id);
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

    read_next_id(conn)?;

    let mut schema = Schema::default();
    load_input_folders(conn, &mut schema)?;
    load_partition_properties(conn, &mut schema)?;
    load_kinds(conn, &mut schema)?;
    load_properties(conn, &mut schema)?;
    schema
        .validate_keys_present()
        .map_err(|err| damaged(format!("invalid saved schema: {err}")))?;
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

pub(crate) fn read_next_id(conn: &Connection) -> Result<i64, DatabaseError> {
    match read_meta_i64(conn, "next_id")? {
        Some(id) if id >= 1 => Ok(id),
        other => Err(damaged(format!("invalid next_id metadata: {other:?}"))),
    }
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
        let idx_current_ver = kind_facts_current_ver_index(kind_id);
        let idx_versions_fact = kind_versions_fact_index(kind_id);

        for (obj_type, name) in [
            ("table", &facts_table),
            ("table", &versions_table),
            ("view", &current_view),
            ("index", &idx_part),
            ("index", &idx_part_key),
            ("index", &idx_current_ver),
            ("index", &idx_versions_fact),
        ] {
            require_object(facts_objects, obj_type, name)?;
            expected_objects.insert((obj_type, name.clone()));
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
        verify_view_sql(conn, &current_view, &kind_current_view_sql(kind_id))?;

        let key = key_columns(kind.key_properties())?;
        let mut unique_columns = vec!["partition_id"];
        unique_columns.extend(names(&key));
        for (table, index, unique, columns) in [
            (&facts_table, &idx_part, false, &["partition_id"][..]),
            (&facts_table, &idx_part_key, true, unique_columns.as_slice()),
            (
                &facts_table,
                &idx_current_ver,
                false,
                &["current_version_id"],
            ),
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

fn verify_view_sql(
    conn: &Connection,
    view_name: &str,
    expected_sql: &str,
) -> Result<(), DatabaseError> {
    let definitions = query(
        conn,
        "SELECT sql FROM sqlite_master WHERE type = 'view' AND name = ?1",
        params![view_name],
        |mut columns| Ok(columns.text("sqlite_master.sql")?.to_owned()),
    )?;
    let Some(actual_sql) = definitions.first() else {
        return Err(damaged(format!("missing view '{view_name}'")));
    };
    if normalize_sql(actual_sql) != normalize_sql(expected_sql) {
        return Err(damaged(format!(
            "view '{view_name}' has unexpected SQL definition"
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

pub(crate) fn invalid_property_storage(property: &Property) -> DatabaseError {
    internal(format!(
        "property '{}' of type {:?} cannot keep its {:?}",
        property.name, property.property_type, property.keep
    ))
}
