//! How failures become [`DatabaseError`]s.

use std::fmt::Display;

use facts_core::DatabaseError;
use rusqlite::ErrorCode;

/// Reports that the engine itself went wrong.
pub(crate) fn internal(problem: impl Display) -> DatabaseError {
    DatabaseError::Internal(problem.to_string())
}

/// Reports that the database file does not hold what the engine wrote.
pub(crate) fn damaged(what: impl Into<String>) -> DatabaseError {
    DatabaseError::Damaged { what: what.into() }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "map_err passes the error by value"
)]
pub(crate) fn map_sqlite_error(error: rusqlite::Error) -> DatabaseError {
    let message = error.to_string();
    let cause = if let rusqlite::Error::SqlInputError { error, .. } = &error {
        // An error in the SQL that SQLite can point at. `sqlite_error` leaves these out.
        error
    } else if let Some(cause) = error.sqlite_error() {
        cause
    } else {
        // The others are wrong uses of rusqlite.
        return internal(message);
    };
    if matches!(
        cause.code,
        ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
    ) {
        DatabaseError::Busy
    } else if cause.code == ErrorCode::OperationInterrupted {
        DatabaseError::Cancelled
    } else if matches!(
        cause.code,
        ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
    ) {
        damaged(message)
    } else {
        DatabaseError::Failed {
            code: cause.extended_code.get(),
            message,
        }
    }
}

/// An error for options or declarations that cannot be used, found before SQLite was called.
pub(crate) fn refused(message: &str) -> DatabaseError {
    DatabaseError::Failed {
        code: 0,
        message: message.to_owned(),
    }
}
