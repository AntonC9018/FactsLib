//! Opening an engine, and settling what must be settled first.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::batch::ValueError;
use crate::database::Database;
use crate::engine::{Engine, in_transaction};
use crate::error::EngineError;
use crate::files::{FilesFolder, FoundFolder};
use crate::schema::Schema;
use crate::schema_difference::check_same_declarations;

/// What the host must settle before it can use the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The saved schema differs: [`Engine::migrate`].
    Migration,
    /// The files are not in their folder: [`Engine::use_files_folder`] or
    /// [`Engine::create_files_folder`].
    FilesFolder,
}

/// Whether the engine can be used.
#[derive(Debug)]
pub(crate) enum Readiness {
    NeedsMigration,
    /// The folder where the files should have been.
    NeedsFilesFolder(Arc<FilesFolder>),
    Ready(Arc<FilesFolder>),
}

impl Drop for Readiness {
    /// Pages of a closed engine still refer to the folder, so it cannot wait for them.
    fn drop(&mut self) {
        if let Self::Ready(folder) = self {
            folder.delete_if_temporary();
        }
    }
}

/// Where the engine keeps what is not in the database.
#[derive(Debug)]
pub(crate) enum Folders {
    /// Nobody else can use the data, and it is gone when the engine closes.
    Temporary,
    OnDisk {
        files: PathBuf,
        locks: PathBuf,
    },
}

impl Folders {
    fn new(engine_folder: Option<PathBuf>, files: Option<&Path>) -> Result<Self, EngineError> {
        match (engine_folder, files) {
            (None, None) => Ok(Self::Temporary),
            (None, Some(_)) => Err(ValueError::new(
                "a database in memory keeps its files in a temporary folder, because they are \
                 useless without it, so it cannot have a files folder",
            )
            .into()),
            (Some(engine_folder), files) => {
                let files = absolute(files.unwrap_or(&engine_folder))?;
                Ok(Self::OnDisk {
                    files,
                    locks: locks_in(&engine_folder),
                })
            }
        }
    }
}

/// The folder of the locks, which everyone who uses the database finds.
pub(crate) fn locks_in(engine_folder: &Path) -> PathBuf {
    engine_folder.join("locks")
}

/// Returns the path that stays right when the current folder of the process changes. The full paths of
/// files are given to the host as text, so it must be one.
fn absolute(path: &Path) -> Result<PathBuf, EngineError> {
    let absolute = std::path::absolute(path).map_err(|cause| EngineError::EngineFile {
        path: path.to_owned(),
        cause,
    })?;
    if absolute.to_str().is_none() {
        return Err(ValueError::new(format!(
            "the path '{}' of the files folder is not valid Unicode",
            absolute.display()
        ))
        .into());
    }
    Ok(absolute)
}

impl<D: Database> Engine<D> {
    /// Opens an engine over `database` for `schema`, and creates the tables if there are none. The
    /// files are in `files_folder`, or in the engine's own folder if that is `None`. Check
    /// [`Self::need`] afterwards.
    pub fn open(
        mut database: D,
        schema: Arc<Schema>,
        files_folder: Option<&Path>,
    ) -> Result<Self, EngineError> {
        schema.validate()?;
        let folders = Folders::new(database.engine_folder(), files_folder)?;
        let mut saved = database.read_schema()?;
        if saved.is_none() {
            in_transaction(&mut database, |database| {
                // Another process may have created them just now.
                saved = database.read_schema()?;
                if saved.is_none() {
                    database.create_tables(&schema)?;
                }
                Ok(())
            })?;
        }
        let is_same = saved.is_none_or(|saved| check_same_declarations(&schema, &saved).is_ok());
        let mut engine = Self::new(database, schema, folders);
        if is_same {
            engine.find_files()?;
        }
        Ok(engine)
    }

    /// Returns what the host must settle first, one thing at a time. Until then, every other call fails.
    #[must_use]
    pub fn need(&self) -> Option<Need> {
        match self.readiness {
            Readiness::NeedsMigration => Some(Need::Migration),
            Readiness::NeedsFilesFolder(_) => Some(Need::FilesFolder),
            Readiness::Ready(_) => None,
        }
    }

    /// Returns the folder of the files, once the database is migrated.
    #[must_use]
    pub fn files_folder(&self) -> Option<&Path> {
        match &self.readiness {
            Readiness::NeedsMigration => None,
            Readiness::NeedsFilesFolder(folder) | Readiness::Ready(folder) => Some(folder.root()),
        }
    }

    /// Returns where the files of jobs and change sets are, for as long as this engine is open.
    pub fn written_files_folder(&self) -> Result<Arc<FilesFolder>, EngineError> {
        self.require_ready().cloned()
    }

    /// Refuses if a different schema is saved. Does nothing if migration is not needed.
    pub fn migrate(&mut self) -> Result<(), EngineError> {
        if self.need() != Some(Need::Migration) {
            return Ok(());
        }
        let schema = &self.schema;
        in_transaction(&mut self.database, |database| {
            let saved = database
                .read_schema()?
                .ok_or_else(|| EngineError::internal("the saved schema is gone"))?;
            check_same_declarations(schema, &saved).map_err(EngineError::MigrationRefused)
        })?;
        self.find_files()
    }

    /// Uses the files in `folder`, which must be those of this database.
    pub fn use_files_folder(&mut self, folder: &Path) -> Result<(), EngineError> {
        self.missing_folder()?;
        let Folders::OnDisk { files, locks } = &mut self.folders else {
            return Err(EngineError::internal("a temporary folder is missing"));
        };
        let state = self.database.files_state()?;
        let chosen = absolute(folder)?;
        let found = FilesFolder::new(chosen.clone(), locks.clone(), state.id);
        let problem = match found.find()? {
            FoundFolder::Ours => {
                *files = chosen;
                self.readiness = Readiness::Ready(Arc::new(found));
                return Ok(());
            }
            FoundFolder::WithoutId => "it has no files of any database",
            FoundFolder::OfAnother => "its files belong to another database",
        };
        Err(ValueError::new(format!(
            "'{}' is not the files folder of this database: {problem}",
            chosen.display()
        ))
        .into())
    }

    /// Creates an empty files folder where the files should have been. Facts stay as they are, also
    /// those whose files are lost. If the old folder turns up again, it no longer belongs to the
    /// database.
    pub fn create_files_folder(&mut self) -> Result<(), EngineError> {
        self.missing_folder()?;
        // Another process may have settled it meanwhile.
        self.find_files()?;
        let Readiness::NeedsFilesFolder(missing) = &self.readiness else {
            return Ok(());
        };
        let missing = Arc::clone(missing);
        in_transaction(&mut self.database, |database| {
            require_files_id(database, &missing)?;
            if missing.find()? != FoundFolder::WithoutId {
                return Err(ValueError::new(format!(
                    "cannot create a files folder at '{}', because it has the files of another \
                     database: move it away, or use another folder",
                    missing.root().display()
                ))
                .into());
            }
            Ok(database.renew_files_id()?)
        })?;
        self.find_files()?;
        self.prepare_files_folder()?;
        Ok(())
    }

    /// Returns the folder of the files, and creates it before the first file.
    pub(crate) fn prepare_files_folder(&mut self) -> Result<Arc<FilesFolder>, EngineError> {
        let folder = Arc::clone(self.require_ready()?);
        let is_ours = folder.find()? == FoundFolder::Ours;
        let state = self.database.files_state()?;
        if is_ours && state.in_use && state.id == folder.id() {
            return Ok(folder);
        }
        in_transaction(&mut self.database, |database| {
            let state = database.files_state()?;
            require_files_id(database, &folder)?;
            match folder.find()? {
                FoundFolder::Ours => {}
                FoundFolder::WithoutId if !state.in_use => folder.create()?,
                FoundFolder::WithoutId | FoundFolder::OfAnother => {
                    return Err(needs_folder(&folder));
                }
            }
            Ok(database.set_files_in_use()?)
        })?;
        Ok(folder)
    }

    /// Returns the folder of the files if everything is settled.
    pub(crate) fn require_ready(&self) -> Result<&Arc<FilesFolder>, EngineError> {
        match &self.readiness {
            Readiness::NeedsMigration => Err(EngineError::NeedsMigration),
            Readiness::NeedsFilesFolder(folder) => Err(needs_folder(folder)),
            Readiness::Ready(folder) => Ok(folder),
        }
    }

    fn missing_folder(&self) -> Result<Arc<FilesFolder>, EngineError> {
        match &self.readiness {
            Readiness::NeedsFilesFolder(folder) => Ok(Arc::clone(folder)),
            Readiness::NeedsMigration => Err(EngineError::NeedsMigration),
            Readiness::Ready(_) => Err(EngineError::out_of_order(
                "the database already has its files folder",
            )),
        }
    }

    /// Finds out whether the files are where they should be.
    fn find_files(&mut self) -> Result<(), EngineError> {
        let state = self.database.files_state()?;
        let folder = Arc::new(match &self.folders {
            Folders::Temporary => FilesFolder::temporary(state.id),
            Folders::OnDisk { files, locks } => {
                FilesFolder::new(files.clone(), locks.clone(), state.id)
            }
        });
        self.readiness = match folder.find()? {
            FoundFolder::Ours => Readiness::Ready(folder),
            FoundFolder::WithoutId if !state.in_use => Readiness::Ready(folder),
            FoundFolder::WithoutId | FoundFolder::OfAnother => Readiness::NeedsFilesFolder(folder),
        };
        Ok(())
    }
}

/// Checks that the database still has its files in `folder`. Another process may have created a new one.
pub(crate) fn require_files_id<D: Database>(
    database: &mut D,
    folder: &FilesFolder,
) -> Result<(), EngineError> {
    if database.files_state()?.id == folder.id() {
        Ok(())
    } else {
        Err(needs_folder(folder))
    }
}

fn needs_folder(folder: &FilesFolder) -> EngineError {
    EngineError::NeedsFilesFolder {
        folder: folder.root().to_owned(),
    }
}
