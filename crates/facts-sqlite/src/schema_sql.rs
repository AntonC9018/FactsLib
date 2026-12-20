//! SQLite metadata tables, per-kind tables/views, and schema persistence.

use std::fmt::Write as _;

use facts_core::{DatabaseError, Keep, Kind, KindId, Property, PropertyRole, PropertyType, Schema};
use rusqlite::{Connection, OptionalExtension, params};

use crate::map_sqlite_error;

const FORMAT_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 1;
const DECLARATION_VERSION: i64 = 1;

const META_TABLE_NAMES: [&str; 6] = [
    "_facts_meta",
    "_facts_input_folders",
    "_facts_partition_properties",
    "_facts_kinds",
    "_facts_properties",
    "_facts_partitions",
];

pub(crate) fn kind_facts_table(kind_position: usize) -> String {
    format!("fact_k{kind_position}_facts")
}

pub(crate) fn kind_versions_table(kind_position: usize) -> String {
    format!("fact_k{kind_position}_versions")
}

pub(crate) fn kind_current_view(kind_position: usize) -> String {
    format!("fact_k{kind_position}_current")
}

pub(crate) fn kind_table_prefix(kind_position: usize) -> String {
    format!("fact_k{kind_position}")
}

pub(crate) fn property_column_names(
    prop_index: usize,
    property: &Property,
) -> Result<Vec<String>, DatabaseError> {
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, Keep::Value)
        | (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => {
            Ok(vec![format!("p{prop_index}")])
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => {
            Ok(vec![format!("p{prop_index}"), format!("p{prop_index}_fp")])
        }
        (PropertyType::File, Keep::Value) => Ok(vec![
            format!("p{prop_index}_folder"),
            format!("p{prop_index}_path"),
            format!("p{prop_index}_size"),
            format!("p{prop_index}_mtime"),
            format!("p{prop_index}_hash"),
        ]),
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Fingerprint | Keep::Hash,
        ) => Err(invalid_property_combo(property)),
    }
}

pub(crate) fn create_tables(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    create_meta_tables(conn)?;
    insert_declaration_rows(conn, schema)?;
    for (kind_pos, kind) in schema.kinds().iter().enumerate() {
        create_kind_tables(conn, kind_pos, kind)?;
    }
    Ok(())
}

fn create_meta_tables(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "CREATE TABLE _facts_meta (
             key TEXT PRIMARY KEY,
             int_value INTEGER,
             text_value TEXT
         );
         CREATE TABLE _facts_input_folders (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE
         );
         CREATE TABLE _facts_partition_properties (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             prop_type INTEGER NOT NULL,
             keep INTEGER NOT NULL,
             role INTEGER NOT NULL
         );
         CREATE TABLE _facts_kinds (
             position INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             table_name TEXT NOT NULL UNIQUE,
             declaration_version INTEGER NOT NULL
         );
         CREATE TABLE _facts_properties (
             kind_position INTEGER NOT NULL,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             prop_type INTEGER NOT NULL,
             keep INTEGER NOT NULL,
             role INTEGER NOT NULL,
             PRIMARY KEY (kind_position, position),
             UNIQUE (kind_position, name)
         );
         CREATE TABLE _facts_partitions (
             partition_id INTEGER PRIMARY KEY,
             key_blob BLOB NOT NULL UNIQUE
         );",
    )
    .map_err(map_sqlite_error)?;

    conn.execute(
        "INSERT INTO _facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["format_version", FORMAT_VERSION],
    )
    .map_err(map_sqlite_error)?;
    conn.execute(
        "INSERT INTO _facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["next_id", 1_i64],
    )
    .map_err(map_sqlite_error)?;
    conn.execute(
        "INSERT INTO _facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["schema_version", SCHEMA_VERSION],
    )
    .map_err(map_sqlite_error)?;
    Ok(())
}

fn insert_declaration_rows(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    for (pos, name) in schema.input_folders().iter().enumerate() {
        let pos_i64 = usize_to_i64(pos, "input folder position")?;
        conn.execute(
            "INSERT INTO _facts_input_folders (position, name) VALUES (?1, ?2)",
            params![pos_i64, name],
        )
        .map_err(map_sqlite_error)?;
    }

    for (pos, prop) in schema.partition_properties().iter().enumerate() {
        let pos_i64 = usize_to_i64(pos, "partition property position")?;
        conn.execute(
            "INSERT INTO _facts_partition_properties (position, name, prop_type, keep, role)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                pos_i64,
                prop.name,
                encode_property_type(prop.property_type),
                encode_keep(prop.keep),
                encode_property_role(prop.role),
            ],
        )
        .map_err(map_sqlite_error)?;
    }

    for (kind_pos, kind) in schema.kinds().iter().enumerate() {
        let kind_pos_i64 = usize_to_i64(kind_pos, "kind position")?;
        let table_prefix = kind_table_prefix(kind_pos);
        conn.execute(
            "INSERT INTO _facts_kinds (position, name, table_name, declaration_version)
             VALUES (?1, ?2, ?3, ?4)",
            params![kind_pos_i64, kind.name, table_prefix, DECLARATION_VERSION],
        )
        .map_err(map_sqlite_error)?;

        for (prop_pos, prop) in kind.properties.iter().enumerate() {
            let prop_pos_i64 = usize_to_i64(prop_pos, "property position")?;
            conn.execute(
                "INSERT INTO _facts_properties
                 (kind_position, position, name, prop_type, keep, role)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    kind_pos_i64,
                    prop_pos_i64,
                    prop.name,
                    encode_property_type(prop.property_type),
                    encode_keep(prop.keep),
                    encode_property_role(prop.role),
                ],
            )
            .map_err(map_sqlite_error)?;
        }
    }
    Ok(())
}

fn create_kind_tables(
    conn: &Connection,
    kind_pos: usize,
    kind: &Kind,
) -> Result<(), DatabaseError> {
    let prefix = kind_table_prefix(kind_pos);
    let facts_table = kind_facts_table(kind_pos);
    let versions_table = kind_versions_table(kind_pos);
    let current_view = kind_current_view(kind_pos);

    let mut prop_defs = String::new();
    for (prop_index, property) in kind.properties.iter().enumerate() {
        prop_defs.push_str(",\n");
        append_property_sql_def(prop_index, property, &mut prop_defs)?;
    }

    let sql = format!(
        "CREATE TABLE {facts_table} (
             fact_id INTEGER PRIMARY KEY,
             partition_id INTEGER NOT NULL REFERENCES _facts_partitions(partition_id),
             key_blob BLOB NOT NULL,
             current_version_id INTEGER,
             UNIQUE (partition_id, key_blob)
         );
         CREATE INDEX idx_{facts_table}_part_id ON {facts_table}(partition_id, fact_id);
         CREATE TABLE {versions_table} (
             version_id INTEGER PRIMARY KEY,
             fact_id INTEGER NOT NULL REFERENCES {facts_table}(fact_id),
             partition_id INTEGER NOT NULL REFERENCES _facts_partitions(partition_id),
             retracted INTEGER NOT NULL,
             note TEXT NOT NULL,
             recorded_at INTEGER NOT NULL,
             integrity BLOB NOT NULL{prop_defs}
         );
         CREATE INDEX idx_{versions_table}_fact ON {versions_table}(fact_id);
         CREATE VIEW {current_view} AS
             SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.*
             FROM {facts_table} f
             JOIN {versions_table} v ON v.version_id = f.current_version_id
             WHERE v.retracted = 0;
         -- prefix: {prefix}"
    );

    conn.execute_batch(&sql).map_err(map_sqlite_error)
}

fn append_property_sql_def(
    prop_index: usize,
    property: &Property,
    out: &mut String,
) -> Result<(), DatabaseError> {
    let write_res = match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, Keep::Value) => {
            write!(out, "p{prop_index} INTEGER")
        }
        (PropertyType::Text, Keep::Value) => {
            write!(out, "p{prop_index} TEXT, p{prop_index}_fp BLOB")
        }
        (PropertyType::Bytes, Keep::Value) => {
            write!(out, "p{prop_index} BLOB, p{prop_index}_fp BLOB")
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => {
            write!(out, "p{prop_index} BLOB")
        }
        (PropertyType::File, Keep::Value) => write!(
            out,
            "p{prop_index}_folder TEXT, p{prop_index}_path TEXT, p{prop_index}_size INTEGER, \
             p{prop_index}_mtime INTEGER, p{prop_index}_hash BLOB"
        ),
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Fingerprint | Keep::Hash,
        ) => return Err(invalid_property_combo(property)),
    };
    write_res.map_err(|err| DatabaseError::Failed {
        code: 0,
        message: format!("failed to build SQL definition: {err}"),
    })
}

pub(crate) fn read_schema(conn: &Connection) -> Result<Option<Schema>, DatabaseError> {
    let meta_tables = list_meta_tables(conn)?;
    let has_meta = meta_tables.iter().any(|name| name == "_facts_meta");
    if !has_meta {
        if meta_tables.is_empty() {
            return Ok(None);
        }
        return Err(damaged(format!(
            "missing _facts_meta table while stray metadata tables exist: {}",
            meta_tables.join(", ")
        )));
    }

    for expected in META_TABLE_NAMES {
        if !meta_tables.iter().any(|name| name == expected) {
            return Err(damaged(format!("missing metadata table '{expected}'")));
        }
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

    let next_id = read_meta_i64(conn, "next_id")?;
    match next_id {
        Some(id) if id >= 1 => {}
        _ => return Err(damaged(format!("invalid next_id metadata: {next_id:?}"))),
    }

    let mut schema = Schema::default();
    load_input_folders(conn, &mut schema)?;
    load_partition_properties(conn, &mut schema)?;
    let kind_ids = load_kinds(conn, &mut schema)?;
    load_properties(conn, &mut schema, &kind_ids)?;
    verify_kind_structure(conn, schema.kinds())?;

    Ok(Some(schema))
}

fn read_meta_i64(conn: &Connection, key: &str) -> Result<Option<i64>, DatabaseError> {
    let mut stmt = conn
        .prepare("SELECT int_value FROM _facts_meta WHERE key = ?1")
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query(params![key]).map_err(map_sqlite_error)?;
    let Some(row) = rows.next().map_err(map_sqlite_error)? else {
        return Ok(None);
    };
    crate::encoding::read_opt_i64(row, &mut 0, key)
}

fn verify_kind_structure(conn: &Connection, kinds: &[Kind]) -> Result<(), DatabaseError> {
    const FACTS_COLUMNS: [&str; 4] = ["fact_id", "partition_id", "key_blob", "current_version_id"];
    const VERSION_META_COLUMNS: [&str; 7] = [
        "version_id",
        "fact_id",
        "partition_id",
        "retracted",
        "note",
        "recorded_at",
        "integrity",
    ];

    for (kind_pos, kind) in kinds.iter().enumerate() {
        let facts_table = kind_facts_table(kind_pos);
        let versions_table = kind_versions_table(kind_pos);
        let current_view = kind_current_view(kind_pos);

        for (obj_type, name) in [
            ("table", facts_table.as_str()),
            ("table", versions_table.as_str()),
            ("view", current_view.as_str()),
        ] {
            let exists: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = ?1 AND name = ?2",
                    params![obj_type, name],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite_error)?;
            if exists.is_none() {
                return Err(damaged(format!("missing {obj_type} '{name}'")));
            }
        }

        let facts_cols = list_pragma_names(conn, &format!("PRAGMA table_info({facts_table})"))?;
        require_names(&facts_cols, &FACTS_COLUMNS, "column", &facts_table)?;

        let mut expected_version_cols: Vec<String> = VERSION_META_COLUMNS
            .iter()
            .map(|&col| col.to_owned())
            .collect();
        for (prop_index, property) in kind.properties.iter().enumerate() {
            expected_version_cols.extend(property_column_names(prop_index, property)?);
        }
        let expected_version_refs: Vec<&str> =
            expected_version_cols.iter().map(String::as_str).collect();
        let versions_cols =
            list_pragma_names(conn, &format!("PRAGMA table_info({versions_table})"))?;
        require_names(
            &versions_cols,
            &expected_version_refs,
            "column",
            &versions_table,
        )?;

        let facts_index = format!("idx_{facts_table}_part_id");
        let facts_indexes = list_pragma_names(conn, &format!("PRAGMA index_list({facts_table})"))?;
        require_names(&facts_indexes, &[&facts_index], "index", &facts_table)?;

        let versions_index = format!("idx_{versions_table}_fact");
        let versions_indexes =
            list_pragma_names(conn, &format!("PRAGMA index_list({versions_table})"))?;
        require_names(
            &versions_indexes,
            &[&versions_index],
            "index",
            &versions_table,
        )?;
    }
    Ok(())
}

fn list_pragma_names(conn: &Connection, sql: &str) -> Result<Vec<String>, DatabaseError> {
    let mut stmt = conn.prepare(sql).map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(map_sqlite_error)?;
    let mut names = Vec::new();
    for row in rows {
        names.push(row.map_err(map_sqlite_error)?);
    }
    Ok(names)
}

fn require_names(
    actual: &[String],
    expected: &[&str],
    what: &str,
    table: &str,
) -> Result<(), DatabaseError> {
    for &name in expected {
        if !actual.iter().any(|item| item == name) {
            return Err(damaged(format!(
                "missing {what} '{name}' on table '{table}'"
            )));
        }
    }
    Ok(())
}

fn list_meta_tables(conn: &Connection) -> Result<Vec<String>, DatabaseError> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name GLOB '_facts_*'
             ORDER BY name ASC",
        )
        .map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(map_sqlite_error)?;
    let mut tables = Vec::new();
    for row in rows {
        tables.push(row.map_err(map_sqlite_error)?);
    }
    Ok(tables)
}

fn load_input_folders(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    let mut stmt = conn
        .prepare("SELECT position, name FROM _facts_input_folders ORDER BY position ASC")
        .map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(map_sqlite_error)?;
    let mut expected_pos: i64 = 0;
    for row in rows {
        let (pos, name) = row.map_err(map_sqlite_error)?;
        if pos != expected_pos {
            return Err(damaged(format!(
                "non-contiguous input folder position {pos}, expected {expected_pos}"
            )));
        }
        expected_pos = expected_pos
            .checked_add(1)
            .ok_or_else(|| damaged("input folder position overflow".to_owned()))?;
        schema
            .add_input_folder(&name)
            .map_err(|err| damaged(format!("invalid saved input folder: {err}")))?;
    }
    Ok(())
}

fn load_partition_properties(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    let mut stmt = conn
        .prepare(
            "SELECT position, name, prop_type, keep, role
             FROM _facts_partition_properties
             ORDER BY position ASC",
        )
        .map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(map_sqlite_error)?;
    let mut expected_pos: i64 = 0;
    for row in rows {
        let (pos, name, prop_type, keep, role) = row.map_err(map_sqlite_error)?;
        if pos != expected_pos {
            return Err(damaged(format!(
                "non-contiguous partition property position {pos}, expected {expected_pos}"
            )));
        }
        expected_pos = expected_pos
            .checked_add(1)
            .ok_or_else(|| damaged("partition property position overflow".to_owned()))?;
        let property = Property {
            name,
            property_type: decode_property_type(prop_type)?,
            keep: decode_keep(keep)?,
            role: decode_property_role(role)?,
        };
        schema
            .add_partition_property(property)
            .map_err(|err| damaged(format!("invalid saved partition property: {err}")))?;
    }
    Ok(())
}

fn load_kinds(conn: &Connection, schema: &mut Schema) -> Result<Vec<KindId>, DatabaseError> {
    let mut stmt = conn
        .prepare(
            "SELECT position, name, table_name, declaration_version
             FROM _facts_kinds
             ORDER BY position ASC",
        )
        .map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(map_sqlite_error)?;
    let mut kind_ids = Vec::new();
    let mut expected_pos: usize = 0;
    for row in rows {
        let (pos, name, table_name, decl_version) = row.map_err(map_sqlite_error)?;
        let expected_i64 = usize_to_i64(expected_pos, "kind position")?;
        if pos != expected_i64 {
            return Err(damaged(format!(
                "non-contiguous kind position {pos}, expected {expected_i64}"
            )));
        }
        let expected_table = kind_table_prefix(expected_pos);
        if table_name != expected_table {
            return Err(damaged(format!(
                "kind '{name}' has unexpected table_name '{table_name}', expected '{expected_table}'"
            )));
        }
        if decl_version < 1 {
            return Err(damaged(format!(
                "kind '{name}' has invalid declaration_version {decl_version}"
            )));
        }
        let kind_id = schema
            .add_kind(&name)
            .map_err(|err| damaged(format!("invalid saved kind: {err}")))?;
        kind_ids.push(kind_id);
        expected_pos = expected_pos
            .checked_add(1)
            .ok_or_else(|| damaged("kind count overflow".to_owned()))?;
    }
    Ok(kind_ids)
}

fn load_properties(
    conn: &Connection,
    schema: &mut Schema,
    kind_ids: &[KindId],
) -> Result<(), DatabaseError> {
    let mut stmt = conn
        .prepare(
            "SELECT kind_position, position, name, prop_type, keep, role
             FROM _facts_properties
             ORDER BY kind_position ASC, position ASC",
        )
        .map_err(map_sqlite_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(map_sqlite_error)?;

    let mut next_positions = vec![0_i64; kind_ids.len()];
    for row in rows {
        let (kind_pos, prop_pos, name, prop_type, keep, role) = row.map_err(map_sqlite_error)?;
        let kind_index = usize::try_from(kind_pos).map_err(|err| {
            damaged(format!(
                "invalid kind_position {kind_pos} in _facts_properties: {err}"
            ))
        })?;
        let kind_id = kind_ids.get(kind_index).copied().ok_or_else(|| {
            damaged(format!(
                "unknown kind_position {kind_pos} in _facts_properties"
            ))
        })?;
        let expected_prop_pos = next_positions
            .get_mut(kind_index)
            .ok_or_else(|| damaged("property position tracking out of bounds".to_owned()))?;
        if prop_pos != *expected_prop_pos {
            return Err(damaged(format!(
                "non-contiguous property position {prop_pos} for kind {kind_pos}, expected {expected_prop_pos}"
            )));
        }
        *expected_prop_pos = expected_prop_pos
            .checked_add(1)
            .ok_or_else(|| damaged("property position overflow".to_owned()))?;

        let property = Property {
            name,
            property_type: decode_property_type(prop_type)?,
            keep: decode_keep(keep)?,
            role: decode_property_role(role)?,
        };
        schema
            .add_property(kind_id, property)
            .map_err(|err| damaged(format!("invalid saved property: {err}")))?;
    }
    Ok(())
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

fn usize_to_i64(value: usize, label: &str) -> Result<i64, DatabaseError> {
    i64::try_from(value).map_err(|err| DatabaseError::Failed {
        code: 0,
        message: format!("{label} exceeds i64 ({value}): {err}"),
    })
}

fn invalid_property_combo(property: &Property) -> DatabaseError {
    damaged(format!(
        "invalid property storage combination for '{}': {:?}/{:?}",
        property.name, property.property_type, property.keep
    ))
}

pub(crate) fn damaged(what: String) -> DatabaseError {
    DatabaseError::Damaged { what }
}
