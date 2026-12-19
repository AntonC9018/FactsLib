//! The error that C callers see.

use std::fmt;
use std::mem::MaybeUninit;

use facts_sqlite_init::SqliteTooOld;

use crate::sqlite::FactsSqliteVersion;

/// UTF-8 with a length and no terminating zero.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsText {
    pub data: *const u8,
    pub length: usize,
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
    /// The process already uses another copy of SQLite.
    FactsErrorSqliteAlreadyChosen = 0x0002_0001,
    /// Sets `data.sqlite_too_old`.
    FactsErrorSqliteTooOld = 0x0003_0001,
    /// A bug in the engine.
    FactsErrorInternal = 0x00FF_0001,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsSqliteTooOld {
    pub found: FactsSqliteVersion,
    pub required: FactsSqliteVersion,
}

/// The code that the function returned tells which member is set. Most errors set none.
#[repr(C)]
#[derive(Clone, Copy)]
pub union FactsErrorData {
    pub sqlite_too_old: FactsSqliteTooOld,
    /// Room for later errors.
    pub reserved: [u64; 8],
}

impl FactsErrorData {
    const NONE: Self = Self { reserved: [0; 8] };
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

    pub(crate) fn invalid_argument(message: &'static str) -> Self {
        Self::new(FactsErrorCode::FactsErrorInvalidArgument, message)
    }

    pub(crate) fn internal(detail: String) -> Self {
        Self {
            detail,
            ..Self::new(FactsErrorCode::FactsErrorInternal, "A bug in the engine")
        }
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
