//! The C functions of the engine.
//!
//! The pointers of the C functions are references here, so that the compiler checks their use:
//! `Option<&mut MaybeUninit<T>>` is a pointer that may be NULL, to a `T` that may not be set yet.
//! `FactsError` in the C comments is set only if the call fails.

#![expect(
    clippy::doc_markdown,
    reason = "Doxygen does not recognize names in backticks after its tags"
)]

mod error;
mod guard;
mod sqlite;
#[cfg(windows)]
mod windows;

pub use error::{
    FACTS_DETAIL_SIZE, FactsError, FactsErrorCode, FactsErrorData, FactsSqliteTooOld, FactsText,
};
pub use sqlite::{
    FactsSqliteSource, FactsSqliteVersion, facts_sqlite_info, facts_use_bundled_sqlite,
    sqlite3_facts_init,
};
