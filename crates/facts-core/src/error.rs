//! The error of the engine's operations.

use std::error::Error;
use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::batch::ValueError;
use crate::database::DatabaseError;
use crate::rules::RuleId;
use crate::runs::RunId;
use crate::schema::DeclarationError;

/// An error returned by [`Engine`](crate::Engine) operations.
#[derive(Debug)]
pub enum EngineError {
    Declaration(DeclarationError),
    Value(ValueError),
    /// The call does not fit what happened before, such as a second result for a job.
    OutOfOrder(String),
    NeedsMigration,
    /// The database has files, but this folder is not the one that they are in.
    NeedsFilesFolder {
        folder: PathBuf,
    },
    /// The saved schema differs from the declared one, as described.
    MigrationRefused(String),
    PartitionNotFound,
    PartitionExists,
    /// The partition has this run, which has not ended.
    RunAlreadyOpen(RunId),
    /// A rerun was requested of a job of this rule that does not exist.
    JobNotFound(RuleId),
    /// A file in the engine's own folder could not be used.
    EngineFile {
        path: PathBuf,
        cause: io::Error,
    },
    /// A file of an input folder, or a file to check, could not be read.
    InputFile {
        path: PathBuf,
        /// `None` if it is not a file inside its folder, or changed while it was read.
        cause: Option<io::Error>,
    },
    Cancelled,
    Database(DatabaseError),
    /// The operation failed with `cause`, and then undoing its transaction failed too.
    RollBackFailed {
        cause: Box<EngineError>,
        roll_back: DatabaseError,
    },
    Internal(String),
}

impl EngineError {
    /// Reports a broken invariant.
    pub(crate) fn internal(problem: impl fmt::Display) -> Self {
        Self::Internal(problem.to_string())
    }

    pub(crate) fn out_of_order(problem: impl fmt::Display) -> Self {
        Self::OutOfOrder(problem.to_string())
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declaration(err) => fmt::Display::fmt(err, f),
            Self::Value(err) => fmt::Display::fmt(err, f),
            Self::OutOfOrder(problem) => f.write_str(problem),
            Self::NeedsMigration => f.write_str("database needs migration"),
            Self::NeedsFilesFolder { folder } => write!(
                f,
                "the files of the database are not in '{}'",
                folder.display()
            ),
            Self::MigrationRefused(difference) => write!(f, "migration refused: {difference}"),
            Self::PartitionNotFound => f.write_str("partition not found"),
            Self::PartitionExists => f.write_str("partition already exists"),
            Self::RunAlreadyOpen(run) => {
                write!(f, "run {} is still open in this partition", run.0)
            }
            Self::JobNotFound(rule) => {
                write!(f, "rule {} has no job for this key", rule.0)
            }
            Self::EngineFile { path, cause } => {
                write!(f, "cannot use '{}': {cause}", path.display())
            }
            Self::InputFile { path, cause } => {
                write!(f, "cannot read '{}'", path.display())?;
                match cause {
                    Some(cause) => write!(f, ": {cause}"),
                    None => f.write_str(
                        ": it is not a file inside its folder, or it changed while it was read",
                    ),
                }
            }
            Self::Cancelled => f.write_str("operation was cancelled"),
            Self::Database(err) => fmt::Display::fmt(err, f),
            Self::RollBackFailed { cause, roll_back } => {
                write!(f, "{cause}; rolling back failed too: {roll_back}")
            }
            Self::Internal(message) => write!(f, "internal error: {message}"),
        }
    }
}

impl Error for EngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Declaration(err) => Some(err),
            Self::Value(err) => Some(err),
            Self::Database(err) => Some(err),
            Self::EngineFile { cause, .. }
            | Self::InputFile {
                cause: Some(cause), ..
            } => Some(cause),
            Self::RollBackFailed { cause, .. } => Some(cause),
            Self::OutOfOrder(_)
            | Self::NeedsMigration
            | Self::NeedsFilesFolder { .. }
            | Self::InputFile { cause: None, .. }
            | Self::MigrationRefused(_)
            | Self::PartitionNotFound
            | Self::PartitionExists
            | Self::RunAlreadyOpen(_)
            | Self::JobNotFound(_)
            | Self::Cancelled
            | Self::Internal(_) => None,
        }
    }
}

impl From<DeclarationError> for EngineError {
    fn from(error: DeclarationError) -> Self {
        Self::Declaration(error)
    }
}

impl From<ValueError> for EngineError {
    fn from(error: ValueError) -> Self {
        Self::Value(error)
    }
}

impl From<DatabaseError> for EngineError {
    fn from(error: DatabaseError) -> Self {
        match error {
            DatabaseError::Cancelled => Self::Cancelled,
            DatabaseError::Internal(message) => Self::Internal(message),
            DatabaseError::Busy | DatabaseError::Failed { .. } | DatabaseError::Damaged { .. } => {
                Self::Database(error)
            }
        }
    }
}
