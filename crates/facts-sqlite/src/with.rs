//! The named queries at the start of a query.

use std::fmt;

/// How many facts a query reads, which decides how it is fastest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reads {
    /// Some, which it finds by index.
    Some,
    /// All of partition `?1`. An anchor in another partition, which only damage can cause, counts as
    /// missing.
    Partition,
}

/// It is written before the query that reads the named ones.
#[derive(Debug, Default)]
pub(crate) struct With(Vec<(String, String)>);

impl With {
    pub(crate) fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(other, _)| other == name)
    }

    /// Adds the query `sql`, which can read those added before it. Only one other may read it.
    pub(crate) fn add(&mut self, name: &str, sql: &str) {
        self.push(name, "", sql);
    }

    /// Adds a query that others may read several times.
    pub(crate) fn add_shared(&mut self, name: &str, reads: Reads, sql: &str) {
        // SQLite works out a materialized query once, and the others for each row that needs them.
        let hint = match reads {
            Reads::Some => "NOT MATERIALIZED ",
            Reads::Partition => "MATERIALIZED ",
        };
        self.push(name, hint, sql);
    }

    fn push(&mut self, name: &str, hint: &str, sql: &str) {
        let sql = format!("{name} AS {hint}(\n    {}\n)", nested(sql, 4));
        self.0.push((name.to_owned(), sql));
    }
}

impl fmt::Display for With {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, (_, sql)) in self.0.iter().enumerate() {
            f.write_str(if position == 0 { "WITH\n" } else { ",\n" })?;
            f.write_str(sql)?;
        }
        if self.0.is_empty() {
            Ok(())
        } else {
            f.write_str("\n")
        }
    }
}

/// Moves all lines of `sql` but the first to the right.
pub(crate) fn nested(sql: &str, spaces: usize) -> String {
    sql.replace('\n', &format!("\n{}", " ".repeat(spaces)))
}
