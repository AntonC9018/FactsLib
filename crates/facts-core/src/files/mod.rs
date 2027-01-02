//! Files on disk: those that jobs and change sets write, and those of input and
//! output folders. Only this module
//! touches them. Nothing here holds the engine, so that a host can write and hash on many threads.

mod cleanup;
mod folder;
mod input;
mod names;
mod output;
mod writer;

pub use cleanup::{DeletedFiles, NotDeletedFile};
pub(crate) use cleanup::{Unused, delete_attempts, find_change_sets};
pub use folder::FilesFolder;
pub(crate) use folder::FoundFolder;
pub use input::{FileHashing, InputFile, InputFolders};
pub(crate) use names::{WrittenPath, parse_written_path};
pub(crate) use output::{
    Look, Obstacle, OutputDisk, Seen, SourceFile, Stop, as_on_disk, in_folder, name_of, parent_of,
    parents_of, per_file,
};
pub use output::{OutputFolders, PartitionFolders, PublishError, PublishLock};
pub(crate) use writer::check_written_files;
pub use writer::{CompletedFile, FileWriter, WrittenFiles};
