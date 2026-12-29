//! The error that C callers see.

use std::fmt;
use std::io;
use std::mem::MaybeUninit;

use facts_core::{DatabaseError, DeclarationError, EngineError, ValueError};
use facts_sqlite_init::SqliteTooOld;

use crate::sqlite::FactsSqliteVersion;
use crate::types::{FactsPropertyId, FactsRuleId, FactsRunId};

/// UTF-8 with a length and no terminating zero.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsText {
    pub data: *const u8,
    pub length: usize,
}

/// A list of texts.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsTexts {
    /// The first of `count` texts. May be NULL if there are none.
    pub items: *const FactsText,
    pub count: u32,
}

impl FactsTexts {
    /// # Safety
    /// If `count > 0`, `items` must be valid for reading `count` texts for `'a`.
    pub(crate) unsafe fn read<'a>(
        self,
        null_message: &'static str,
    ) -> Result<&'a [FactsText], Failure> {
        // SAFETY: forwarded from caller.
        unsafe { read_list(self.items, self.count, null_message) }
    }
}

/// # Safety
/// If `count > 0`, `items` must be NULL or valid for reading `count` items for `'a`.
pub(crate) unsafe fn read_list<'a, T>(
    items: *const T,
    count: impl TryInto<usize>,
    null_message: &'static str,
) -> Result<&'a [T], Failure> {
    let count = count
        .try_into()
        .ok()
        .filter(|count| {
            count
                .checked_mul(size_of::<T>())
                .is_some_and(|bytes| isize::try_from(bytes).is_ok())
        })
        .ok_or_else(|| Failure::invalid_argument("`count` is out of range"))?;
    if count == 0 {
        return Ok(&[]);
    }
    if items.is_null() {
        return Err(Failure::invalid_argument(null_message));
    }
    // SAFETY: `items` is not NULL, the list has at most `isize::MAX` bytes, and the caller guarantees
    // that it is valid for reading.
    Ok(unsafe { std::slice::from_raw_parts(items, count) })
}

impl From<&'static str> for FactsText {
    fn from(text: &'static str) -> Self {
        Self {
            data: text.as_ptr(),
            length: text.len(),
        }
    }
}

/// The result of every function that can fail. Bits 16 to 23 are the category, and 0xFF there means
/// a bug in the engine. Bits 0 to 15 are the exact error. A newer engine can return codes that are
/// not listed here.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsErrorCode {
    FactsOk = 0,
    FactsErrorInvalidArgument = 0x0001_0001,
    /// A handle is 0, was closed, or belongs to a closed parent.
    FactsErrorInvalidHandle = 0x0001_0002,
    /// A schema declaration is invalid.
    FactsErrorInvalidDeclaration = 0x0001_0003,
    /// A fact value, batch, key, filter, or change set is invalid.
    FactsErrorInvalidValue = 0x0001_0004,
    /// The change set was already saved.
    FactsErrorAlreadySaved = 0x0001_0005,
    /// The database schema differs and must be migrated before use.
    FactsErrorNeedsMigration = 0x0001_0006,
    /// Calls were still running when what they use was closed. It is closed anyway. `detail` names
    /// the calls, such as `facts_change_set_save`.
    FactsErrorCallsRunning = 0x0001_0007,
    /// The call does not fit what happened before, such as a second result for a job.
    FactsErrorOutOfOrder = 0x0001_0008,
    /// The files of jobs and change sets are not in their folder, or it belongs to another database.
    /// `detail` holds its path. See `facts_get_need`.
    FactsErrorNeedsFilesFolder = 0x0001_0009,
    /// The process already uses another copy of SQLite.
    FactsErrorSqliteAlreadyChosen = 0x0002_0001,
    /// The requested partition does not exist.
    FactsErrorPartitionNotFound = 0x0002_0002,
    /// A partition with that key already exists.
    FactsErrorPartitionExists = 0x0002_0003,
    /// The saved schema cannot be migrated automatically to the requested schema.
    FactsErrorMigrationRefused = 0x0002_0004,
    /// The partition already has an open run. Sets `data.run_already_open`.
    FactsErrorRunAlreadyOpen = 0x0002_0005,
    /// A rerun was requested of a job that does not exist. Sets `data.job_not_found`.
    FactsErrorJobNotFound = 0x0002_0006,
    /// Sets `data.sqlite_too_old`.
    FactsErrorSqliteTooOld = 0x0003_0001,
    /// A SQLite operation failed, or SQLite cannot be used with these options or declarations. Sets
    /// `data.database`.
    FactsErrorDatabase = 0x0003_0002,
    /// The database was busy or locked past the busy timeout.
    FactsErrorDatabaseBusy = 0x0003_0003,
    /// Stored database contents failed integrity or format checks.
    FactsErrorDamagedData = 0x0003_0004,
    /// An input file could not be read. `detail` holds the path. Sets `data.file`.
    FactsErrorInputFile = 0x0003_0005,
    /// A file that the engine writes or locks could not be used, or a file to copy. `detail` holds the
    /// path. Sets `data.file`.
    FactsErrorEngineFile = 0x0003_0006,
    /// The operation was cancelled.
    FactsErrorCancelled = 0x0005_0001,
    /// A bug in the engine.
    FactsErrorInternal = 0x00FF_0001,
}

/// Set for `FACTS_ERROR_SQLITE_TOO_OLD`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsSqliteTooOld {
    /// The version of the host's SQLite.
    pub found: FactsSqliteVersion,
    /// The oldest version that the engine works with.
    pub required: FactsSqliteVersion,
}

/// Set for `FACTS_ERROR_DATABASE`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsDatabaseError {
    /// SQLite's extended result code, such as 787 for `SQLITE_CONSTRAINT_FOREIGNKEY`. It is 0 if the
    /// engine refused options or declarations before calling SQLite.
    pub sqlite_error_code: i32,
}

/// Set for `FACTS_ERROR_RUN_ALREADY_OPEN`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRunAlreadyOpen {
    /// The run that is open.
    pub run: FactsRunId,
}

/// Set for `FACTS_ERROR_JOB_NOT_FOUND`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsJobNotFound {
    /// The rule of the job.
    pub rule: FactsRuleId,
}

/// An error code of the operating system: `errno` on Linux, `GetLastError()` on Windows. 0 if the
/// operating system reported none, such as for an input file that changed while it was read.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsOsErrorCode {
    pub value: i32,
}

impl From<&io::Error> for FactsOsErrorCode {
    fn from(cause: &io::Error) -> Self {
        Self {
            value: cause.raw_os_error().unwrap_or(0),
        }
    }
}

/// Set for `FACTS_ERROR_INPUT_FILE` and `FACTS_ERROR_ENGINE_FILE`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsFileError {
    pub os_error_code: FactsOsErrorCode,
}

/// The code that the function returned tells which member is set. Most errors set none.
#[repr(C)]
#[derive(Clone, Copy)]
pub union FactsErrorData {
    pub sqlite_too_old: FactsSqliteTooOld,
    pub database: FactsDatabaseError,
    pub run_already_open: FactsRunAlreadyOpen,
    pub job_not_found: FactsJobNotFound,
    pub file: FactsFileError,
    /// Room for later errors.
    pub reserved: [u64; 8],
}

impl FactsErrorData {
    const NONE: Self = Self { reserved: [0; 8] };

    fn file(cause: &io::Error) -> Self {
        Self {
            file: FactsFileError {
                os_error_code: cause.into(),
            },
        }
    }
}

impl fmt::Debug for FactsErrorData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FactsErrorData")
    }
}

/// How many bytes of `FactsError.detail` there are.
pub const FACTS_DETAIL_SIZE: usize = 424;

/// More about an error. Set only by a call that fails. The caller creates it and has nothing to
/// free.
#[repr(C)]
#[derive(Debug)]
pub struct FactsError {
    /// What went wrong. Stays valid as long as the library is loaded.
    pub message: FactsText,
    pub data: FactsErrorData,
    pub detail_length: usize,
    /// What the message is about, such as a path, as UTF-8 without a terminating zero. Cut off if
    /// it is too long. The bytes after `detail_length` are not set.
    pub detail: [MaybeUninit<u8>; FACTS_DETAIL_SIZE],
}

// Compiled hosts rely on these.
const _: () = assert!(size_of::<FactsError>() == 512);
const _: () = assert!(std::mem::offset_of!(FactsError, data) == 16);

/// An error on its way to the caller.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) code: FactsErrorCode,
    message: &'static str,
    data: FactsErrorData,
    detail: String,
}

impl Failure {
    pub(crate) fn new(code: FactsErrorCode, message: &'static str) -> Self {
        Self {
            code,
            message,
            data: FactsErrorData::NONE,
            detail: String::new(),
        }
    }

    pub(crate) fn with_detail(code: FactsErrorCode, message: &'static str, detail: String) -> Self {
        Self {
            detail,
            ..Self::new(code, message)
        }
    }

    pub(crate) fn invalid_argument(message: &'static str) -> Self {
        Self::new(FactsErrorCode::FactsErrorInvalidArgument, message)
    }

    pub(crate) fn invalid_property(message: &'static str, property: FactsPropertyId) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorInvalidArgument,
            message,
            format!("property {}", property.number),
        )
    }

    pub(crate) fn invalid_handle(message: &'static str) -> Self {
        Self::new(FactsErrorCode::FactsErrorInvalidHandle, message)
    }

    pub(crate) fn invalid_declaration(detail: String) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorInvalidDeclaration,
            "Invalid schema declaration",
            detail,
        )
    }

    pub(crate) fn invalid_value(detail: String) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorInvalidValue,
            "Invalid value",
            detail,
        )
    }

    pub(crate) fn out_of_order(detail: String) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorOutOfOrder,
            "The call is out of order",
            detail,
        )
    }

    pub(crate) fn already_saved() -> Self {
        Self::new(
            FactsErrorCode::FactsErrorAlreadySaved,
            "The change set was already saved",
        )
    }

    /// The engine itself refuses the input file.
    pub(crate) fn refused_input_file(path: &str) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorInputFile,
            "Could not read input file",
            path.to_owned(),
        )
    }

    pub(crate) fn unreadable_input_file(path: &str, cause: &io::Error) -> Self {
        Self {
            data: FactsErrorData::file(cause),
            ..Self::refused_input_file(path)
        }
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(
            FactsErrorCode::FactsErrorCancelled,
            "The operation was cancelled",
        )
    }

    /// `names` are the C functions that were running.
    pub(crate) fn calls_running(message: &'static str, names: String) -> Self {
        Self::with_detail(FactsErrorCode::FactsErrorCallsRunning, message, names)
    }

    /// For a call that stopped because something it used was closed, and not because the host
    /// cancelled it.
    pub(crate) fn into_closed_during_call(self) -> Self {
        Self {
            code: FactsErrorCode::FactsErrorInvalidHandle,
            message: "Something that the call used was closed while it ran",
            ..self
        }
    }

    pub(crate) fn internal(detail: String) -> Self {
        Self::with_detail(
            FactsErrorCode::FactsErrorInternal,
            "A bug in the engine",
            detail,
        )
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)?;
        if !self.detail.is_empty() {
            write!(formatter, ": {}", self.detail)?;
        }
        Ok(())
    }
}

impl From<SqliteTooOld> for Failure {
    fn from(SqliteTooOld { found, required }: SqliteTooOld) -> Self {
        Self {
            data: FactsErrorData {
                sqlite_too_old: FactsSqliteTooOld {
                    found: found.into(),
                    required: required.into(),
                },
            },
            ..Self::new(
                FactsErrorCode::FactsErrorSqliteTooOld,
                "The SQLite of this program is too old for the engine",
            )
        }
    }
}

impl From<DeclarationError> for Failure {
    fn from(error: DeclarationError) -> Self {
        Self::invalid_declaration(error.to_string())
    }
}

impl From<ValueError> for Failure {
    fn from(error: ValueError) -> Self {
        Self::invalid_value(error.to_string())
    }
}

impl From<DatabaseError> for Failure {
    fn from(error: DatabaseError) -> Self {
        match error {
            DatabaseError::Busy => Self::new(
                FactsErrorCode::FactsErrorDatabaseBusy,
                "The database is busy",
            ),
            DatabaseError::Cancelled => Self::cancelled(),
            DatabaseError::Damaged { what } => Self::with_detail(
                FactsErrorCode::FactsErrorDamagedData,
                "The database data is damaged",
                what,
            ),
            DatabaseError::Failed { code, message } => Self {
                data: FactsErrorData {
                    database: FactsDatabaseError {
                        sqlite_error_code: code,
                    },
                },
                ..Self::with_detail(
                    FactsErrorCode::FactsErrorDatabase,
                    "A database error occurred",
                    message,
                )
            },
            DatabaseError::Internal(detail) => Self::internal(detail),
        }
    }
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::Declaration(err) => err.into(),
            EngineError::Value(err) => err.into(),
            EngineError::OutOfOrder(problem) => Self::out_of_order(problem),
            EngineError::NeedsMigration => Self::new(
                FactsErrorCode::FactsErrorNeedsMigration,
                "The database needs migration",
            ),
            EngineError::NeedsFilesFolder { folder } => Self::with_detail(
                FactsErrorCode::FactsErrorNeedsFilesFolder,
                "The files of the database are not in their folder",
                folder.display().to_string(),
            ),
            EngineError::InputFile { path, cause } => {
                let path = path.display().to_string();
                match cause {
                    Some(cause) => Self::unreadable_input_file(&path, &cause),
                    None => Self::refused_input_file(&path),
                }
            }
            EngineError::MigrationRefused(difference) => Self::with_detail(
                FactsErrorCode::FactsErrorMigrationRefused,
                "The database schema cannot be migrated",
                difference,
            ),
            EngineError::PartitionNotFound => Self::new(
                FactsErrorCode::FactsErrorPartitionNotFound,
                "The partition was not found",
            ),
            EngineError::PartitionExists => Self::new(
                FactsErrorCode::FactsErrorPartitionExists,
                "The partition already exists",
            ),
            EngineError::RunAlreadyOpen(run) => Self {
                data: FactsErrorData {
                    run_already_open: FactsRunAlreadyOpen { run: run.into() },
                },
                ..Self::new(
                    FactsErrorCode::FactsErrorRunAlreadyOpen,
                    "The partition already has an open run",
                )
            },
            EngineError::JobNotFound(rule) => Self {
                data: FactsErrorData {
                    job_not_found: FactsJobNotFound { rule: rule.into() },
                },
                ..Self::new(
                    FactsErrorCode::FactsErrorJobNotFound,
                    "The job does not exist, because its anchor fact is not current",
                )
            },
            EngineError::EngineFile { path, cause } => Self {
                data: FactsErrorData::file(&cause),
                ..Self::with_detail(
                    FactsErrorCode::FactsErrorEngineFile,
                    "A file of the engine could not be used",
                    path.display().to_string(),
                )
            },
            EngineError::Cancelled => Self::cancelled(),
            EngineError::Database(err) => err.into(),
            // The caller handles the original error. The other one goes first, since a long detail is
            // cut off at its end.
            EngineError::RollBackFailed { cause, roll_back } => {
                let cause = Self::from(*cause);
                let mut detail = format!("rolling back failed too ({roll_back})");
                if !cause.detail.is_empty() {
                    detail.push_str("; ");
                    detail.push_str(&cause.detail);
                }
                Self { detail, ..cause }
            }
            EngineError::Internal(detail) => Self::internal(detail),
        }
    }
}

impl From<Failure> for FactsError {
    fn from(failure: Failure) -> Self {
        let end = failure.detail.floor_char_boundary(FACTS_DETAIL_SIZE);
        let mut detail = [MaybeUninit::uninit(); FACTS_DETAIL_SIZE];
        for (target, byte) in detail.iter_mut().zip(failure.detail.bytes().take(end)) {
            target.write(byte);
        }
        Self {
            message: failure.message.into(),
            data: failure.data,
            detail_length: end,
            detail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_roll_back_keeps_the_code_and_the_detail() {
        let failure = Failure::from(EngineError::RollBackFailed {
            cause: Box::new(EngineError::Database(DatabaseError::Damaged {
                what: "bad row".to_owned(),
            })),
            roll_back: DatabaseError::Busy,
        });
        assert_eq!(failure.code, FactsErrorCode::FactsErrorDamagedData);
        assert_eq!(
            failure.detail,
            "rolling back failed too (database is busy); bad row"
        );

        let failure = Failure::from(EngineError::RollBackFailed {
            cause: Box::new(EngineError::Cancelled),
            roll_back: DatabaseError::Busy,
        });
        assert_eq!(failure.code, FactsErrorCode::FactsErrorCancelled);
        assert_eq!(failure.detail, "rolling back failed too (database is busy)");
    }
}
