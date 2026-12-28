//! Files on disk: those that jobs and change sets write, and those of input folders. Only this module
//! touches them. Nothing here holds the engine, so that a host can write and hash on many threads.

mod cleanup;
mod folder;
mod input;
mod names;
mod writer;

pub(crate) use cleanup::{Unused, delete_attempts, find_change_sets};
pub use folder::FilesFolder;
pub(crate) use folder::FoundFolder;
pub use input::{InputFile, InputFolders};
pub use names::check_relative_path;
pub(crate) use names::{WrittenPath, parse_written_path};
pub(crate) use writer::check_written_files;
pub use writer::{CompletedFile, FileWriter, WrittenFiles};
