//! SQLite metadata tables, per-kind tables/views, and schema persistence.

use std::collections::HashSet;
use std::fmt::Write as _;

use facts_core::{DatabaseError, Keep, Kind, KindId, Property, PropertyRole, PropertyType, Schema};
use rusqlite::{Connection, params};

use crate::encoding::{read_i64, read_opt_i64, read_text};
use crate::map_sqlite_error;

const FORMAT_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 1;
const DECLARATION_VERSION: i64 = 1;

const META_TABLE_NAMES: [&str; 6] = [
    "facts_meta",
    "facts_input_folders",
    "facts_partition_properties",
    "facts_kinds",
    "facts_properties",
    "facts_partitions",
];

type ColumnSpec<'a> = (&'a str, &'a str, i64);

const META_TABLE_SPECS: [(&str, &[ColumnSpec<'static>]); 6] = [
    (
        "facts_meta",
        &[
            ("key", "TEXT", 1),
            ("int_value", "INTEGER", 0),
            ("text_value", "TEXT", 0),
        ],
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
        "facts_partitions",
        &[("partition_id", "INTEGER", 1), ("key_blob", "BLOB", 0)],
    ),
];

const FACTS_TABLE_COLUMNS: [ColumnSpec<'static>; 4] = [
    ("fact_id", "INTEGER", 1),
    ("partition_id", "INTEGER", 0),
    ("key_blob", "BLOB", 0),
    ("current_version_id", "INTEGER", 0),
];

const VERSION_META_COLUMNS: [ColumnSpec<'static>; 7] = [
    ("version_id", "INTEGER", 1),
    ("fact_id", "INTEGER", 0),
    ("partition_id", "INTEGER", 0),
    ("retracted", "INTEGER", 0),
    ("note", "TEXT", 0),
    ("recorded_at", "INTEGER", 0),
    ("integrity", "BLOB", 0),
];

pub(crate) fn kind_facts_table(kind_position: usize) -> String {
    format!("facts_k{kind_position}_facts")
}

pub(crate) fn kind_versions_table(kind_position: usize) -> String {
    format!("facts_k{kind_position}_versions")
}

pub(crate) fn kind_current_view(kind_position: usize) -> String {
    format!("facts_k{kind_position}_current")
}

pub(crate) fn kind_table_prefix(kind_position: usize) -> String {
    format!("facts_k{kind_position}")
}

fn kind_facts_part_key_index(kind_position: usize) -> String {
    format!("facts_idx_k{kind_position}_facts_part_key")
}

fn kind_facts_current_ver_index(kind_position: usize) -> String {
    format!("facts_idx_k{kind_position}_facts_current_ver")
}

fn kind_versions_fact_index(kind_position: usize) -> String {
    format!("facts_idx_k{kind_position}_versions_fact")
}

pub(crate) fn property_column_names(
    prop_index: usize,
    property: &Property,
) -> Result<Vec<String>, DatabaseError> {
    Ok(property_column_specs(prop_index, property)?
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

fn property_column_specs(
    prop_index: usize,
    property: &Property,
) -> Result<Vec<(String, &'static str)>, DatabaseError> {
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, Keep::Value) => {
            Ok(vec![(format!("p{prop_index}"), "INTEGER")])
        }
        (PropertyType::Text, Keep::Value) => Ok(vec![
            (format!("p{prop_index}"), "TEXT"),
            (format!("p{prop_index}_fp"), "BLOB"),
        ]),
        (PropertyType::Bytes, Keep::Value) => Ok(vec![
            (format!("p{prop_index}"), "BLOB"),
            (format!("p{prop_index}_fp"), "BLOB"),
        ]),
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => {
            Ok(vec![(format!("p{prop_index}"), "BLOB")])
        }
        (PropertyType::File, Keep::Value) => Ok(vec![
            (format!("p{prop_index}_folder"), "TEXT"),
            (format!("p{prop_index}_path"), "TEXT"),
            (format!("p{prop_index}_size"), "INTEGER"),
            (format!("p{prop_index}_mtime"), "INTEGER"),
            (format!("p{prop_index}_hash"), "BLOB"),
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
        "CREATE TABLE facts_meta (
             key TEXT PRIMARY KEY,
             int_value INTEGER,
             text_value TEXT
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
         );
         CREATE TABLE facts_partitions (
             partition_id INTEGER PRIMARY KEY,
             key_blob BLOB NOT NULL UNIQUE
         );",
    )
    .map_err(map_sqlite_error)?;

    conn.execute(
        "INSERT INTO facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["format_version", FORMAT_VERSION],
    )
    .map_err(map_sqlite_error)?;
    conn.execute(
        "INSERT INTO facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["next_id", 1_i64],
    )
    .map_err(map_sqlite_error)?;
    conn.execute(
        "INSERT INTO facts_meta (key, int_value, text_value) VALUES (?1, ?2, NULL)",
        params!["schema_version", SCHEMA_VERSION],
    )
    .map_err(map_sqlite_error)?;
    Ok(())
}

fn insert_declaration_rows(conn: &Connection, schema: &Schema) -> Result<(), DatabaseError> {
    for (pos, name) in schema.input_folders().iter().enumerate() {
        let pos_i64 = usize_to_i64(pos, "input folder position")?;
        conn.execute(
            "INSERT INTO facts_input_folders (position, name) VALUES (?1, ?2)",
            params![pos_i64, name],
        )
        .map_err(map_sqlite_error)?;
    }

    for (pos, prop) in schema.partition_properties().iter().enumerate() {
        let pos_i64 = usize_to_i64(pos, "partition property position")?;
        conn.execute(
            "INSERT INTO facts_partition_properties (position, name, prop_type, keep, role)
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
            "INSERT INTO facts_kinds (position, name, table_name, declaration_version)
             VALUES (?1, ?2, ?3, ?4)",
            params![kind_pos_i64, kind.name, table_prefix, DECLARATION_VERSION],
        )
        .map_err(map_sqlite_error)?;

        for (prop_pos, prop) in kind.properties.iter().enumerate() {
            let prop_pos_i64 = usize_to_i64(prop_pos, "property position")?;
            conn.execute(
                "INSERT INTO facts_properties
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

fn kind_current_view_sql(kind_pos: usize) -> String {
    let facts_table = kind_facts_table(kind_pos);
    let versions_table = kind_versions_table(kind_pos);
    let current_view = kind_current_view(kind_pos);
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
    kind_pos: usize,
    kind: &Kind,
) -> Result<(), DatabaseError> {
    let facts_table = kind_facts_table(kind_pos);
    let versions_table = kind_versions_table(kind_pos);
    let idx_part_key = kind_facts_part_key_index(kind_pos);
    let idx_current_ver = kind_facts_current_ver_index(kind_pos);
    let idx_versions_fact = kind_versions_fact_index(kind_pos);

    let mut prop_defs = String::new();
    for (prop_index, property) in kind.properties.iter().enumerate() {
        for (col_name, sql_type) in property_column_specs(prop_index, property)? {
            write!(prop_defs, ",\n{col_name} {sql_type}").map_err(|err| DatabaseError::Failed {
                code: 0,
                message: format!("failed to build SQL definition: {err}"),
            })?;
        }
    }

    let current_view_sql = kind_current_view_sql(kind_pos);

    let sql = format!(
        "CREATE TABLE {facts_table} (
             fact_id INTEGER PRIMARY KEY,
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
             key_blob BLOB NOT NULL,
             current_version_id INTEGER
         );
         CREATE UNIQUE INDEX {idx_part_key} ON {facts_table}(partition_id, key_blob);
         CREATE INDEX {idx_current_ver} ON {facts_table}(current_version_id);
         CREATE TABLE {versions_table} (
             version_id INTEGER PRIMARY KEY,
             fact_id INTEGER NOT NULL REFERENCES {facts_table}(fact_id),
             partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
             retracted INTEGER NOT NULL,
             note TEXT NOT NULL,
             recorded_at INTEGER NOT NULL,
             integrity BLOB NOT NULL{prop_defs}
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

    for expected in META_TABLE_NAMES {
        if !facts_objects
            .iter()
            .any(|(obj_type, name)| obj_type == "table" && name == expected)
        {
            return Err(damaged(format!("missing metadata table '{expected}'")));
        }
    }
    for (table, expected_cols) in META_TABLE_SPECS {
        verify_table_columns(conn, table, expected_cols)?;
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
    for kind in schema.kinds() {
        if !kind
            .properties
            .iter()
            .any(|property| property.role == PropertyRole::Key)
        {
            return Err(damaged(format!(
                "kind '{}' has no key properties",
                kind.name
            )));
        }
    }
    verify_structure(conn, &facts_objects, schema.kinds())?;

    Ok(Some(schema))
}

fn read_meta_i64(conn: &Connection, key: &str) -> Result<Option<i64>, DatabaseError> {
    let mut stmt = conn
        .prepare("SELECT int_value FROM facts_meta WHERE key = ?1")
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query(params![key]).map_err(map_sqlite_error)?;
    let Some(row) = rows.next().map_err(map_sqlite_error)? else {
        return Ok(None);
    };
    read_opt_i64(row, &mut 0, key)
}

fn verify_structure(
    conn: &Connection,
    facts_objects: &[(String, String)],
    kinds: &[Kind],
) -> Result<(), DatabaseError> {
    let mut expected_objects: HashSet<(&str, String)> = HashSet::new();
    for table in META_TABLE_NAMES {
        expected_objects.insert(("table", table.to_owned()));
    }

    for (kind_pos, kind) in kinds.iter().enumerate() {
        let facts_table = kind_facts_table(kind_pos);
        let versions_table = kind_versions_table(kind_pos);
        let current_view = kind_current_view(kind_pos);
        let idx_part_key = kind_facts_part_key_index(kind_pos);
        let idx_current_ver = kind_facts_current_ver_index(kind_pos);
        let idx_versions_fact = kind_versions_fact_index(kind_pos);

        for (obj_type, name) in [
            ("table", &facts_table),
            ("table", &versions_table),
            ("view", &current_view),
            ("index", &idx_part_key),
            ("index", &idx_current_ver),
            ("index", &idx_versions_fact),
        ] {
            if !facts_objects
                .iter()
                .any(|(actual_type, actual_name)| actual_type == obj_type && actual_name == name)
            {
                return Err(damaged(format!("missing {obj_type} '{name}'")));
            }
            expected_objects.insert((obj_type, name.clone()));
        }

        verify_table_columns(conn, &facts_table, &FACTS_TABLE_COLUMNS)?;

        let mut expected_version_owned: Vec<(String, &'static str, i64)> = VERSION_META_COLUMNS
            .iter()
            .map(|&(name, sql_type, pk)| (name.to_owned(), sql_type, pk))
            .collect();
        for (prop_index, property) in kind.properties.iter().enumerate() {
            for (col_name, sql_type) in property_column_specs(prop_index, property)? {
                expected_version_owned.push((col_name, sql_type, 0));
            }
        }
        let expected_version_refs: Vec<ColumnSpec<'_>> = expected_version_owned
            .iter()
            .map(|(name, sql_type, pk)| (name.as_str(), *sql_type, *pk))
            .collect();
        verify_table_columns(conn, &versions_table, &expected_version_refs)?;

        let mut expected_view_owned: Vec<(String, &'static str, i64)> = vec![
            ("_partition_id".to_owned(), "INTEGER", 0),
            ("_fact_id".to_owned(), "INTEGER", 0),
        ];
        for (name, sql_type, _) in &expected_version_owned {
            expected_view_owned.push((name.clone(), *sql_type, 0));
        }
        let expected_view_refs: Vec<ColumnSpec<'_>> = expected_view_owned
            .iter()
            .map(|(name, sql_type, pk)| (name.as_str(), *sql_type, *pk))
            .collect();
        verify_table_columns(conn, &current_view, &expected_view_refs)?;
        verify_view_sql(conn, &current_view, &kind_current_view_sql(kind_pos))?;

        verify_index(
            conn,
            &facts_table,
            &idx_part_key,
            true,
            &["partition_id", "key_blob"],
        )?;
        verify_index(
            conn,
            &facts_table,
            &idx_current_ver,
            false,
            &["current_version_id"],
        )?;
        verify_index(
            conn,
            &versions_table,
            &idx_versions_fact,
            false,
            &["fact_id"],
        )?;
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
    let mut stmt = conn
        .prepare("SELECT sql FROM sqlite_master WHERE type = 'view' AND name = ?1")
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query(params![view_name]).map_err(map_sqlite_error)?;
    let Some(row) = rows.next().map_err(map_sqlite_error)? else {
        return Err(damaged(format!("missing view '{view_name}'")));
    };
    let actual_sql = read_text(row, &mut 0, "sqlite_master.sql")?;
    if normalize_sql(&actual_sql) != normalize_sql(expected_sql) {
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
    expected: &[ColumnSpec<'_>],
) -> Result<(), DatabaseError> {
    let sql = format!("PRAGMA table_xinfo({table})");
    let mut stmt = conn.prepare(&sql).map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut actual: Vec<(String, String, i64)> = Vec::new();
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut name_col = 1;
        let name = read_text(row, &mut name_col, "table_xinfo.name")?;
        let mut type_col = 2;
        let col_type = read_text(row, &mut type_col, "table_xinfo.type")?.to_ascii_uppercase();
        let mut pk_col = 5;
        let pk = read_i64(row, &mut pk_col, "table_xinfo.pk")?;
        let mut hidden_col = 6;
        let hidden = read_i64(row, &mut hidden_col, "table_xinfo.hidden")?;
        if hidden != 0 {
            return Err(damaged(format!(
                "unexpected hidden or generated column '{name}' on object '{table}'"
            )));
        }
        actual.push((name, col_type, pk));
    }

    if actual.len() != expected.len() {
        return Err(damaged(format!(
            "object '{table}' has {} columns, expected {}",
            actual.len(),
            expected.len()
        )));
    }

    for &(exp_name, exp_type, exp_pk) in expected {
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
        if *actual_pk != exp_pk {
            return Err(damaged(format!(
                "column '{exp_name}' on object '{table}' has primary key position {actual_pk}, expected {exp_pk}"
            )));
        }
    }
    Ok(())
}

fn verify_index(
    conn: &Connection,
    table: &str,
    index_name: &str,
    expected_unique: bool,
    expected_columns: &[&str],
) -> Result<(), DatabaseError> {
    let list_sql = format!("PRAGMA index_list({table})");
    let mut list_stmt = conn.prepare(&list_sql).map_err(map_sqlite_error)?;
    let mut list_rows = list_stmt.query([]).map_err(map_sqlite_error)?;
    let mut found: Option<(bool, bool)> = None;
    while let Some(row) = list_rows.next().map_err(map_sqlite_error)? {
        let mut name_col = 1;
        let name = read_text(row, &mut name_col, "index_list.name")?;
        if name == index_name {
            let mut unique_col = 2;
            let unique_flag = read_i64(row, &mut unique_col, "index_list.unique")?;
            let mut partial_col = 4;
            let partial_flag = read_i64(row, &mut partial_col, "index_list.partial")?;
            found = Some((unique_flag != 0, partial_flag != 0));
            break;
        }
    }
    let Some((actual_unique, actual_partial)) = found else {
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

    let info_sql = format!("PRAGMA index_info({index_name})");
    let mut info_stmt = conn.prepare(&info_sql).map_err(map_sqlite_error)?;
    let mut info_rows = info_stmt.query([]).map_err(map_sqlite_error)?;
    let mut actual_cols: Vec<(i64, String)> = Vec::new();
    while let Some(row) = info_rows.next().map_err(map_sqlite_error)? {
        let mut seq_col = 0;
        let seq = read_i64(row, &mut seq_col, "index_info.seqno")?;
        let mut name_col = 2;
        let name = read_text(row, &mut name_col, "index_info.name")?;
        actual_cols.push((seq, name));
    }
    actual_cols.sort_by_key(|(seq, _)| *seq);
    let actual_names: Vec<&str> = actual_cols.iter().map(|(_, name)| name.as_str()).collect();
    if actual_names != expected_columns {
        return Err(damaged(format!(
            "index '{index_name}' on table '{table}' has columns {actual_names:?}, expected {expected_columns:?}"
        )));
    }
    Ok(())
}

fn list_facts_objects(conn: &Connection) -> Result<Vec<(String, String)>, DatabaseError> {
    let mut stmt = conn
        .prepare(
            "SELECT type, name FROM sqlite_master
             WHERE LOWER(name) LIKE 'facts\\_%' ESCAPE '\\'
             ORDER BY name ASC",
        )
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut objects = Vec::new();
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut col = 0;
        let obj_type = read_text(row, &mut col, "sqlite_master.type")?;
        let name = read_text(row, &mut col, "sqlite_master.name")?;
        objects.push((obj_type, name));
    }
    Ok(objects)
}

fn load_input_folders(conn: &Connection, schema: &mut Schema) -> Result<(), DatabaseError> {
    let mut stmt = conn
        .prepare("SELECT position, name FROM facts_input_folders ORDER BY position ASC")
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut expected_pos: i64 = 0;
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut col = 0;
        let pos = read_i64(row, &mut col, "facts_input_folders.position")?;
        let name = read_text(row, &mut col, "facts_input_folders.name")?;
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
             FROM facts_partition_properties
             ORDER BY position ASC",
        )
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut expected_pos: i64 = 0;
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut col = 0;
        let pos = read_i64(row, &mut col, "facts_partition_properties.position")?;
        let name = read_text(row, &mut col, "facts_partition_properties.name")?;
        let prop_type = read_i64(row, &mut col, "facts_partition_properties.prop_type")?;
        let keep = read_i64(row, &mut col, "facts_partition_properties.keep")?;
        let role = read_i64(row, &mut col, "facts_partition_properties.role")?;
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
             FROM facts_kinds
             ORDER BY position ASC",
        )
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut kind_ids = Vec::new();
    let mut expected_pos: usize = 0;
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut col = 0;
        let pos = read_i64(row, &mut col, "facts_kinds.position")?;
        let name = read_text(row, &mut col, "facts_kinds.name")?;
        let table_name = read_text(row, &mut col, "facts_kinds.table_name")?;
        let decl_version = read_i64(row, &mut col, "facts_kinds.declaration_version")?;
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
             FROM facts_properties
             ORDER BY kind_position ASC, position ASC",
        )
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;

    let mut next_positions = vec![0_i64; kind_ids.len()];
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        let mut col = 0;
        let kind_pos = read_i64(row, &mut col, "facts_properties.kind_position")?;
        let prop_pos = read_i64(row, &mut col, "facts_properties.position")?;
        let name = read_text(row, &mut col, "facts_properties.name")?;
        let prop_type = read_i64(row, &mut col, "facts_properties.prop_type")?;
        let keep = read_i64(row, &mut col, "facts_properties.keep")?;
        let role = read_i64(row, &mut col, "facts_properties.role")?;
        let kind_index = usize::try_from(kind_pos).map_err(|err| {
            damaged(format!(
                "invalid kind_position {kind_pos} in facts_properties: {err}"
            ))
        })?;
        let kind_id = kind_ids.get(kind_index).copied().ok_or_else(|| {
            damaged(format!(
                "unknown kind_position {kind_pos} in facts_properties"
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
