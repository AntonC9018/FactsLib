//! Files that jobs and change sets write, and what the engine knows about files.

use std::fs;
#[cfg(unix)]
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use facts_core::{
    ChangedFile, CheckedFiles, CompletedFile, DeletedFiles, FileCheck,
    FileHashing::{self, Always, IfSizeOrTimeChanged},
    FileProblem, InputFile, InputFolders, Need, OutputFolders, RelativePath, WrittenFiles,
};

use super::*;

pub(super) const SCAN: KindId = KindId(0);
pub(super) const IMAGE: KindId = KindId(1);
/// Also recorded by the host.
const LETTER: KindId = KindId(2);
pub(super) const SCANS: &str = "scans";
pub(super) const DRAW: RuleId = RuleId(0);
pub(super) const FILE: PropertyId = PropertyId(1);

/// `draw` makes images of each scan. The host records the scans.
pub(super) fn schema() -> Result<Schema, Box<dyn Error>> {
    let mut schema = Schema::default();
    for name in ["scan", "image", "letter"] {
        let kind = schema.add_kind(name)?;
        schema.add_property(
            kind,
            prop("name", PropertyType::Text, Keep::Value, PropertyRole::Key),
        )?;
        schema.add_property(
            kind,
            prop(
                "file",
                PropertyType::File,
                Keep::Value,
                PropertyRole::Optional,
            ),
        )?;
    }
    schema.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    schema.add_input_folder(SCANS)?;
    let draw = schema.add_rule("draw", ImplementationVersion(1))?;
    schema.add_output(draw, IMAGE, Cardinality::Many)?;
    schema.add_anchor(draw, "Scan", SCAN)?;
    let images = schema.add_output_folder("images")?;
    schema.add_published_file(images, IMAGE, FILE)?;
    Ok(schema)
}

pub(super) struct Files {
    pub(super) test: Fixture,
    /// The input folder. It is deleted with the rest of the test's files.
    pub(super) scans: PathBuf,
}

impl Files {
    pub(super) fn new() -> Result<Self, Box<dyn Error>> {
        let file = TempDbFile::new("files");
        let test = Fixture::on(file, schema()?)?;
        let scans = facts_folder(&test)?.join("scans of the test");
        fs::create_dir_all(&scans)?;
        Ok(Self { test, scans })
    }

    fn folders(&self) -> Result<InputFolders, Box<dyn Error>> {
        Ok(InputFolders::new(
            self.test.engine.schema(),
            &[self.scans.to_str()],
        )?)
    }

    pub(super) fn root(&self) -> Result<PathBuf, Box<dyn Error>> {
        facts_folder(&self.test)
    }

    /// Writes a scan and records it.
    pub(super) fn record_scan(
        &mut self,
        name: &str,
        content: &str,
    ) -> Result<facts_core::ChangeCounts, Box<dyn Error>> {
        fs::write(self.scans.join(name), content)?;
        self.record_as_it_is(name)
    }

    fn record_as_it_is(&mut self, name: &str) -> Result<facts_core::ChangeCounts, Box<dyn Error>> {
        self.record_as(SCAN, name)
    }

    fn record_as(
        &mut self,
        kind: KindId,
        name: &str,
    ) -> Result<facts_core::ChangeCounts, Box<dyn Error>> {
        let root = self.scans.to_str().ok_or("not text")?;
        let meta = InputFile::open(root, RelativePath::new(name)?)?.hash(&NEVER)?;
        let mut facts = FactBatch::new(self.test.engine.schema());
        facts.add(RowKind::Kind(kind))?;
        facts.set(NAME, Value::Text(name))?;
        let origin = FileOrigin::InputFolder(SCANS);
        facts.set(
            FILE,
            Value::File {
                origin,
                path: RelativePath::new(name)?,
                meta,
            },
        )?;
        let mut changes = ChangeSet::new(self.test.engine.schema());
        changes.record(&facts, "")?;
        Ok(self
            .test
            .engine
            .save(self.test.partition, &changes, NOW, &NEVER)?)
    }

    pub(super) fn images(
        &self,
        images: &[(&str, &CompletedFile)],
    ) -> Result<FactBatch, Box<dyn Error>> {
        let mut facts = FactBatch::new(self.test.engine.schema());
        for (name, file) in images {
            facts.add(RowKind::Kind(IMAGE))?;
            facts.set(NAME, Value::Text(name))?;
            facts.set(FILE, file.value())?;
        }
        Ok(facts)
    }

    pub(super) fn save(
        &mut self,
        changes: &ChangeSet,
    ) -> Result<facts_core::ChangeCounts, EngineError> {
        self.test
            .engine
            .save(self.test.partition, changes, NOW, &NEVER)
    }

    /// Adds an image by hand whose file has its name as content.
    pub(super) fn enter(
        &mut self,
        changes: &mut ChangeSet,
        name: &str,
    ) -> Result<PathBuf, Box<dyn Error>> {
        let files = self.test.engine.change_set_files(changes)?;
        let file = write(&files, name, name)?;
        changes.add_manual_entries(&self.images(&[(name, &file)])?, "")?;
        Ok(file.full_path.clone())
    }

    /// Runs `draw`, and gives each scan an image with this content.
    fn draw(&mut self, run: RunId, content: &str) -> Result<Vec<PathBuf>, Box<dyn Error>> {
        let mut chunk = self.test.require_claim(run, DRAW)?;
        let mut paths = Vec::new();
        for (name, attempt) in named_attempts(&chunk)? {
            let files = job_files(&mut self.test, &mut chunk, attempt)?;
            let file = write(&files, "pages/1.png", content)?;
            chunk.complete(attempt, &self.images(&[(&name, &file)])?)?;
            paths.push(file.full_path.clone());
        }
        self.test.finish(&mut chunk)?;
        Ok(paths)
    }

    fn clean_up(&mut self) -> TestResult {
        let deleted = self.delete_unused()?;
        assert!(deleted.not_deleted.is_empty());
        Ok(())
    }

    fn delete_unused(&mut self) -> Result<DeletedFiles, EngineError> {
        self.test.engine.find_unused_files()?.delete(&NEVER)
    }

    /// Checks all files, one fact at a time.
    fn check(&mut self, hashing: FileHashing) -> Result<Vec<ChangedFile>, Box<dyn Error>> {
        let folders = self.folders()?;
        self.check_in(&folders, hashing)
    }

    fn check_in(
        &mut self,
        folders: &InputFolders,
        hashing: FileHashing,
    ) -> Result<Vec<ChangedFile>, Box<dyn Error>> {
        let partition = self.test.partition;
        let count = self.test.engine.count_recorded_files(partition, &NEVER)?;
        let mut check = FileCheck::default();
        let mut changed = Vec::new();
        loop {
            let recorded =
                self.test
                    .engine
                    .recorded_files(self.test.partition, &check, 1, &NEVER)?;
            let checked: CheckedFiles = recorded.check(folders, hashing, &NEVER)?;
            let page =
                self.test
                    .engine
                    .changed_files(self.test.partition, &mut check, checked, &NEVER)?;
            changed.extend(page.files);
            if page.is_last {
                assert_eq!(check.checked_count(), count);
                return Ok(changed);
            }
        }
    }

    fn known(&mut self, name: &str) -> Result<Vec<FileMeta>, Box<dyn Error>> {
        Ok(self.test.engine.known_input_files(
            self.test.partition,
            SCANS,
            RelativePath::new(name)?,
        )?)
    }

    fn facts_by(&mut self, path: &Path) -> Result<Vec<(KindId, String)>, Box<dyn Error>> {
        self.facts_by_file_in(&OutputFolders::default(), path)
    }

    /// Returns the kind and the name of each fact that has the file.
    pub(super) fn facts_by_file_in(
        &mut self,
        outputs: &OutputFolders,
        path: &Path,
    ) -> Result<Vec<(KindId, String)>, Box<dyn Error>> {
        let folders = self.folders()?;
        let found = self
            .test
            .engine
            .facts_by_file(self.test.partition, &folders, outputs, path)?;
        let mut names = Vec::new();
        for (kind, facts) in found {
            for row in 0..facts.len() {
                names.push((kind, text(&facts, row, NAME)?));
            }
        }
        Ok(names)
    }
}

fn facts_folder(test: &Fixture) -> Result<PathBuf, Box<dyn Error>> {
    Ok(PathBuf::from(format!("{}.facts", test.file.path_str()?)))
}

pub(super) fn job_files(
    test: &mut Fixture,
    chunk: &mut Chunk,
    attempt: AttemptId,
) -> Result<Arc<WrittenFiles>, EngineError> {
    let folder = test.engine.prepare_files_folder()?;
    chunk.job_files(&folder, attempt)
}

pub(super) fn write(
    files: &Arc<WrittenFiles>,
    name: &str,
    content: &str,
) -> Result<Arc<CompletedFile>, Box<dyn Error>> {
    let mut writer = files.create(name)?;
    writer.write(content.as_bytes())?;
    Ok(writer.complete()?)
}

/// Gives a file a time that is long ago, which differs for each `age`.
pub(super) fn make_old(path: &Path, age: u64) -> TestResult {
    let hours = Duration::from_secs(age.checked_mul(3600).ok_or("too old")?);
    let time = SystemTime::now().checked_sub(hours).ok_or("too old")?;
    File::options().write(true).open(path)?.set_modified(time)?;
    Ok(())
}

/// The paths of the files in `folder`, relative to it.
pub(super) fn files_in(folder: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(&next)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(
                    path.strip_prefix(folder)?
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    files.sort();
    Ok(files)
}

#[test]
fn a_manual_entry_keeps_the_file_that_its_change_set_wrote() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let written = files.test.engine.change_set_files(&mut changes)?;
    // The same name can be used twice, because the index is part of the name on disk.
    let first = write(&written, "Popescu Ion.pdf", "one")?;
    let second = write(&written, "Popescu Ion.pdf", "two")?;
    let unused = write(&written, "notes/draft.txt", "three")?;
    assert!(first.full_path.ends_with("0_Popescu Ion.pdf"));
    assert!(second.full_path.ends_with("1_Popescu Ion.pdf"));
    assert!(unused.full_path.ends_with("notes/2_draft.txt"));
    assert_eq!(fs::read_to_string(&second.full_path)?, "two");

    // Two facts can have the same file.
    let images = files.images(&[("a", &first), ("b", &first), ("c", &second)])?;
    changes.add_manual_entries(&images, "")?;
    assert_eq!(files.save(&changes)?.manual_entries, 3);
    assert!(unused.full_path.exists());
    drop((written, changes));

    assert!(first.full_path.exists());
    assert!(second.full_path.exists());
    assert!(!unused.full_path.exists());
    assert_eq!(
        files_in(&files.root()?.join("locks"))?,
        Vec::<String>::new()
    );
    assert!(files.check(Always)?.is_empty());

    assert_eq!(
        files.facts_by(&first.full_path)?,
        [(IMAGE, "a".to_owned()), (IMAGE, "b".to_owned())]
    );
    assert_eq!(files.facts_by(&unused.full_path)?, []);
    Ok(())
}

#[test]
fn a_change_set_that_is_not_saved_leaves_nothing() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let path = files.enter(&mut changes, "a")?;
    let folder = path.parent().ok_or("no folder")?.to_owned();
    {
        let written = files.test.engine.change_set_files(&mut changes)?;
        let mut writer = written.create("b")?;
        writer.write(b"half")?;
        assert_eq!(files_in(&folder)?, ["0_a", "1_b"]);
    }
    assert_eq!(files_in(&folder)?, ["0_a"]);
    drop(changes);
    assert!(!folder.exists());
    Ok(())
}

#[test]
fn names_that_a_system_cannot_hold_are_refused() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let written = files.test.engine.change_set_files(&mut changes)?;
    for name in ["", "a:b", "NUL.txt", "a.", "../a", "/a", "a\\b"] {
        assert!(written.create(name).is_err(), "{name}");
    }
    Ok(())
}

#[test]
fn facts_only_take_files_that_were_written_for_them() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "scan")?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let mut other = ChangeSet::new(files.test.engine.schema());
    let written = files.test.engine.change_set_files(&mut changes)?;
    files.test.engine.change_set_files(&mut other)?;
    let file = write(&written, "a.png", "a")?;
    let entry = files.images(&[("a", &file)])?;
    assert!(message(other.add_manual_entries(&entry, "")).contains("copy it"));

    // What it says about the file must be right too.
    let mut wrong = CompletedFile::clone(&file);
    wrong.meta.size = 7;
    let entry_with_wrong_size = files.images(&[("a", &wrong)])?;
    assert!(
        changes
            .add_manual_entries(&entry_with_wrong_size, "")
            .is_err()
    );

    let mut scan = FactBatch::new(files.test.engine.schema());
    scan.add(RowKind::Kind(SCAN))?;
    scan.set(NAME, Value::Text("a"))?;
    scan.set(FILE, file.value())?;
    assert!(message(changes.record(&scan, "")).contains("input folder"));

    let run = files.test.start()?;
    let mut chunk = files.test.require_claim(run, DRAW)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    assert!(message(chunk.complete(attempt, &entry)).contains("copy it"));

    // A copy belongs to the job.
    let of_job = job_files(&mut files.test, &mut chunk, attempt)?;
    let copy = of_job.copy(&file.full_path, file.meta.hash, "a.png", &NEVER)?;
    assert_eq!(copy.meta.hash, file.meta.hash);
    assert!(message(of_job.create("A.PNG")).contains("already"));
    chunk.complete(attempt, &files.images(&[("a", &copy)])?)?;
    assert_eq!(files.test.finish(&mut chunk)?, accepted(1));
    drop((written, changes));
    assert!(copy.full_path.exists());
    Ok(())
}

#[test]
fn a_copy_of_a_file_that_changed_is_refused() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let written = files.test.engine.change_set_files(&mut changes)?;
    let file = write(&written, "a", "a")?;
    fs::write(&file.full_path, "b")?;
    let copy = written.copy(&file.full_path, file.meta.hash, "b", &NEVER);
    assert!(message(copy).contains("changed"));
    let folder = file.full_path.parent().ok_or("no folder")?;
    assert_eq!(files_in(folder)?, ["0_a"]);
    Ok(())
}

#[test]
fn a_rerun_with_the_same_content_has_its_own_file() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    let first = files.draw(run, "same")?;
    files.test.end(run)?;
    files.record_scan("s", "two")?;
    let run = files.test.start()?;
    let second = files.draw(run, "same")?;
    files.test.end(run)?;

    files.clean_up()?;
    assert!(first.iter().all(|path| !path.exists()));
    assert!(second.iter().all(|path| path.exists()));
    assert!(files.check(Always)?.is_empty());
    Ok(())
}

#[test]
fn a_cleanup_waits_for_runs_and_leaves_open_change_sets_alone() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    assert!(matches!(
        files.test.engine.find_unused_files(),
        Err(EngineError::RunAlreadyOpen { .. })
    ));
    let drawn = files.draw(run, "one")?;
    files.test.end(run)?;

    let mut open_changes = ChangeSet::new(files.test.engine.schema());
    let of_open = files.enter(&mut open_changes, "open")?;
    // A crashed process leaves the folder of its change set, and maybe the lock.
    let crashed = files.root()?.join("manual/1");
    fs::create_dir_all(&crashed)?;
    fs::write(crashed.join("0_a"), "")?;
    let old_lock = files.root()?.join("locks/manual-2");
    fs::write(&old_lock, "")?;

    files.clean_up()?;
    assert!(of_open.exists());
    assert!(!crashed.exists());
    assert!(!old_lock.exists());
    assert!(drawn.iter().all(|path| path.exists()));

    // The files of an entry that was replaced are not needed any more.
    assert_eq!(files.save(&open_changes)?.manual_entries, 1);
    drop(open_changes);
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let newer = files.enter(&mut changes, "open")?;
    files.save(&changes)?;
    drop(changes);
    files.clean_up()?;
    assert!(!of_open.exists());
    assert!(newer.exists());
    Ok(())
}

#[test]
fn a_cleanup_tells_what_it_deleted() -> TestResult {
    let mut files = Files::new()?;
    let counts = |deleted: &DeletedFiles| (deleted.deleted_count, deleted.deleted_bytes);
    assert_eq!(counts(&files.delete_unused()?), (0, 0));
    for content in ["one", "three"] {
        files.record_scan("s", content)?;
        let run = files.test.start()?;
        files.draw(run, content)?;
        files.test.end(run)?;
    }
    let crashed = files.root()?.join("manual/1/folder");
    fs::create_dir_all(&crashed)?;
    fs::write(crashed.join("0_a"), "abcd")?;
    fs::write(crashed.join("unknown"), "")?;

    let deleted = files.delete_unused()?;
    assert!(deleted.not_deleted.is_empty());
    assert_eq!(counts(&deleted), (3, 7));
    assert_eq!(counts(&files.delete_unused()?), (0, 0));
    Ok(())
}

/// A path that is too long fails for every user. Permissions do not stop an administrator.
#[cfg(unix)]
#[test]
fn a_cleanup_tells_what_it_could_not_delete() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    files.draw(run, "one")?;
    files.test.end(run)?;
    let folder = files.root()?.join("manual/1");
    let deep = PathBuf::from_iter(vec!["long".repeat(50); 15]);
    // Only the parts of such a path can be created, and then be joined.
    let lower = folder.join("lower");
    fs::create_dir_all(lower.join(&deep))?;
    let upper = folder.join("upper").join(&deep);
    fs::create_dir_all(&upper)?;
    fs::rename(&lower, upper.join("lower"))?;
    fs::write(folder.join("0_a"), "a")?;

    let deleted = files.delete_unused()?;
    assert_eq!((deleted.deleted_count, deleted.deleted_bytes), (1, 1));
    let [not_deleted] = &*deleted.not_deleted else {
        return Err("expected one folder".into());
    };
    assert!(not_deleted.path.starts_with(&upper));
    assert_eq!(not_deleted.cause.kind(), ErrorKind::InvalidFilename);
    assert!(!folder.join("0_a").exists());
    assert!(upper.exists());
    Ok(())
}

#[test]
fn a_cleanup_waits_for_the_change_sets_and_runs_of_others() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let mut other = Engine::open(open_database(&files.test.file)?, Arc::new(schema()?), None)?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let of_open = files.enter(&mut changes, "a")?;
    other.find_unused_files()?.delete(&NEVER)?;
    assert!(of_open.exists());

    // A change set can be saved after the cleanup has looked.
    let unused = other.find_unused_files()?;
    files.save(&changes)?;
    drop(changes);
    unused.delete(&NEVER)?;
    assert!(of_open.exists());

    files.test.start()?;
    assert!(matches!(
        other.find_unused_files(),
        Err(EngineError::RunAlreadyOpen { .. })
    ));
    Ok(())
}

#[test]
fn a_cleanup_leaves_runs_that_started_after_it_looked_alone() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    files.draw(run, "one")?;
    files.test.end(run)?;

    files.record_scan("s", "two")?;
    let unused = files.test.engine.find_unused_files()?;
    let run = files.test.start()?;
    let drawn = files.draw(run, "two")?;
    unused.delete(&NEVER)?;
    assert!(drawn.iter().all(|path| path.exists()));
    Ok(())
}

#[test]
fn a_cleanup_does_not_delete_what_a_new_change_set_wrote_in_an_old_folder() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    files.enter(&mut changes, "a")?;
    // A newer copy of the database may have left these behind, and their ids are given out again.
    for id in 0..50 {
        let folder = files.root()?.join(format!("manual/{id}"));
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("0_old"), "old")?;
    }
    let unused = files.test.engine.find_unused_files()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let path = files.enter(&mut changes, "new")?;
    files.save(&changes)?;
    drop(changes);
    unused.delete(&NEVER)?;
    assert!(path.exists());
    Ok(())
}

#[test]
fn a_cleanup_deletes_nothing_if_it_cannot_tell_which_files_facts_have() -> TestResult {
    for damage in [
        "UPDATE facts_k1_versions SET p1_attempt = NULL",
        "UPDATE facts_k1_versions SET p1_attempt = 999999",
        "UPDATE facts_k1_versions SET p1_index = 7",
        "UPDATE facts_k1_versions SET p1_path = NULL",
        "UPDATE facts_k1_versions SET p1_folder = 'scans'",
        "DELETE FROM facts_k1_facts",
    ] {
        let mut files = Files::new()?;
        files.record_scan("s", "one")?;
        let run = files.test.start()?;
        files.draw(run, "one")?;
        files.test.end(run)?;

        let conn = Connection::open(files.test.file.path_str()?)?;
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.execute(damage, [])?;
        let found = files.test.engine.find_unused_files();
        assert!(
            matches!(
                found,
                Err(EngineError::Database(DatabaseError::Damaged { .. }))
            ),
            "{damage}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_file_that_something_else_wrote_to_is_not_completed() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let written = files.test.engine.change_set_files(&mut changes)?;
    let mut writer = written.create("a")?;
    writer.write(b"one")?;
    let [name] = &*files_in(&files.root()?.join("manual"))? else {
        return Err("expected one file".into());
    };
    fs::write(files.root()?.join("manual").join(name), "something else")?;
    assert!(matches!(
        writer.complete(),
        Err(EngineError::EngineFile { .. })
    ));
    Ok(())
}

#[test]
fn a_file_of_several_facts_is_reported_once() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    files.record_as(LETTER, "s")?;
    fs::remove_file(files.scans.join("s"))?;
    assert_eq!(files.check(IfSizeOrTimeChanged)?.len(), 1);
    Ok(())
}

#[test]
fn a_check_leaves_out_files_that_were_recorded_anew_meanwhile() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    files.record_scan("t", "one")?;
    let mut check = FileCheck::default();
    let partition = files.test.partition;
    let recorded = files
        .test
        .engine
        .recorded_files(partition, &check, 10, &NEVER)?;
    files.record_scan("s", "another")?;
    fs::write(files.scans.join("t"), "changed")?;
    let checked = recorded.check(&files.folders()?, IfSizeOrTimeChanged, &NEVER)?;
    let page = files
        .test
        .engine
        .changed_files(partition, &mut check, checked, &NEVER)?;
    let paths: Vec<_> = page.files.iter().map(|it| it.file.path.as_str()).collect();
    assert_eq!(paths, ["t"]);
    Ok(())
}

#[test]
fn a_check_goes_on_if_it_cannot_save_the_new_times() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let before = files.known("s")?;
    make_old(&files.scans.join("s"), 3)?;
    let other = Connection::open(files.test.file.path_str()?)?;
    other.execute_batch("BEGIN IMMEDIATE")?;
    assert!(files.check(IfSizeOrTimeChanged)?.is_empty());
    assert_eq!(files.known("s")?, before);

    other.execute_batch("ROLLBACK")?;
    assert!(files.check(IfSizeOrTimeChanged)?.is_empty());
    assert_ne!(files.known("s")?, before);
    Ok(())
}

#[test]
fn a_cleanup_keeps_the_files_of_outputs_that_are_held_back() -> TestResult {
    let mut files = Files::new()?;
    for scan in ["a", "b"] {
        files.record_scan(scan, scan)?;
    }
    let run = files.test.start()?;
    let mut chunk = files.test.require_claim(run, DRAW)?;
    let mut paths = Vec::new();
    for (scan, attempt) in named_attempts(&chunk)? {
        let written = job_files(&mut files.test, &mut chunk, attempt)?;
        let image = write(&written, "image", &scan)?;
        chunk.complete(attempt, &files.images(&[("same", &image)])?)?;
        paths.push(image.full_path.clone());
    }
    files.test.finish(&mut chunk)?;
    files.test.end(run)?;

    files.clean_up()?;
    assert_eq!(paths.len(), 2);
    assert!(paths.iter().all(|path| path.exists()));
    Ok(())
}

#[test]
fn ids_that_a_restored_database_gives_again_have_no_old_files() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    files.enter(&mut changes, "a")?;
    // The folders that a newer copy of the database may have left behind.
    for folder in ["attempts", "manual"] {
        for id in 0..50 {
            let folder = files.root()?.join(format!("{folder}/{id}"));
            fs::create_dir_all(folder.join("pages"))?;
            fs::write(folder.join("0_s"), "old")?;
            fs::write(folder.join("pages/0_1.png"), "old")?;
        }
    }
    let run = files.test.start()?;
    for path in files.draw(run, "one")? {
        assert_eq!(fs::read_to_string(path)?, "one");
    }
    files.test.end(run)?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let path = files.enter(&mut changes, "s")?;
    assert_eq!(fs::read_to_string(path)?, "s");
    Ok(())
}

#[test]
fn the_next_run_deletes_what_an_interrupted_one_wrote() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    let mut chunk = files.test.require_claim(run, DRAW)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    let written = job_files(&mut files.test, &mut chunk, attempt)?;
    let file = write(&written, "1.png", "one")?;
    files.test.engine = Engine::open(open_database(&files.test.file)?, Arc::new(schema()?), None)?;
    files.test.start()?;
    assert!(!file.full_path.exists());
    Ok(())
}

#[test]
fn a_run_deletes_nothing_in_the_folder_of_another_database() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    let chunk = files.test.require_claim(run, DRAW)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    files.test.engine.cancel_run(run, NOW)?;

    // Another database has the same folder by mistake, and an attempt with the same number.
    let theirs = files
        .root()?
        .join(format!("attempts/{}/0_1.png", attempt.0));
    fs::create_dir_all(theirs.parent().ok_or("no parent")?)?;
    fs::write(&theirs, "")?;
    fs::write(files.root()?.join("facts-files-id"), "another")?;
    files.test.start()?;
    assert!(theirs.exists());
    Ok(())
}

#[test]
fn nothing_is_written_once_the_folder_was_replaced() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    let mut chunk = files.test.require_claim(run, DRAW)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    let folder = files.test.engine.prepare_files_folder()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let by_hand = files.test.engine.change_set_files(&mut changes)?;

    let root = files.root()?;
    let theirs = root.join(format!("attempts/{}/0_1.png", attempt.0));
    fs::create_dir_all(theirs.parent().ok_or("no parent")?)?;
    fs::write(&theirs, "")?;
    let id_file = root.join("facts-files-id");
    let id = fs::read_to_string(&id_file)?;
    let refuse = |chunk: &mut Chunk| {
        let of_job = chunk.job_files(&folder, attempt);
        assert!(matches!(of_job, Err(EngineError::NeedsFilesFolder { .. })));
        let of_change_set = by_hand.create("a.png");
        assert!(matches!(
            of_change_set,
            Err(EngineError::NeedsFilesFolder { .. })
        ));
        assert!(theirs.exists());
    };
    fs::write(&id_file, "another")?;
    refuse(&mut chunk);
    fs::remove_file(&id_file)?;
    refuse(&mut chunk);

    // It works again once the folder is back.
    fs::write(&id_file, id)?;
    write(&chunk.job_files(&folder, attempt)?, "a.png", "a")?;
    write(&by_hand, "a.png", "a")?;
    Ok(())
}

#[test]
fn a_new_time_is_saved_for_every_fact_with_the_file() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    make_old(&files.scans.join("s"), 3)?;
    files.record_as_it_is("s")?;
    files.record_as(LETTER, "s")?;
    let times = |files: &mut Files| -> Result<Vec<_>, Box<dyn Error>> {
        let known = files.known("s")?;
        Ok(known.iter().map(|meta| meta.modified_at).collect())
    };
    let [first, second] = *times(&mut files)? else {
        return Err("expected two facts".into());
    };
    assert_eq!(first, second);

    make_old(&files.scans.join("s"), 2)?;
    assert!(files.check(IfSizeOrTimeChanged)?.is_empty());
    let checked = times(&mut files)?;
    assert_ne!(checked.first(), Some(&first));
    assert_eq!(checked.first(), checked.last());

    make_old(&files.scans.join("s"), 1)?;
    files.record_as_it_is("s")?;
    let saved = times(&mut files)?;
    assert_ne!(saved.first(), checked.first());
    assert_eq!(saved.first(), saved.last());
    Ok(())
}

#[test]
fn the_next_run_deletes_what_a_cancelled_one_wrote() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("s", "one")?;
    let run = files.test.start()?;
    let mut chunk = files.test.require_claim(run, DRAW)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    let written = job_files(&mut files.test, &mut chunk, attempt)?;
    let file = write(&written, "1.png", "one")?;
    files.test.engine.cancel_run(run, NOW)?;
    assert!(file.full_path.exists());
    files.test.start()?;
    assert!(!file.full_path.exists());
    Ok(())
}

#[test]
fn an_input_file_that_only_got_another_time_does_not_change_its_fact() -> TestResult {
    let mut files = Files::new()?;
    let path = files.scans.join("s");
    // It is so new that it could change again within the same tick.
    files.record_scan("s", "one")?;
    let [meta] = *files.known("s")? else {
        return Err("expected one fact".into());
    };
    assert!(meta.hash_again);
    assert!(
        !InputFile::open(
            files.scans.to_str().ok_or("not text")?,
            RelativePath::new("s")?
        )?
        .matches(&meta)
    );

    make_old(&path, 5)?;
    let counts = files.record_as_it_is("s")?;
    assert_eq!((counts.unchanged, counts.changed), (1, 0));
    let [meta] = *files.known("s")? else {
        return Err("expected one fact".into());
    };
    assert!(!meta.hash_again);
    assert!(
        InputFile::open(
            files.scans.to_str().ok_or("not text")?,
            RelativePath::new("s")?
        )?
        .matches(&meta)
    );

    // A check saves the new time too.
    make_old(&path, 6)?;
    assert!(files.check(IfSizeOrTimeChanged)?.is_empty());
    assert!(!files.known("s")?.contains(&meta));
    assert_eq!(files.known("s")?.len(), 1);
    assert_eq!(files.known("other")?, []);
    Ok(())
}

#[test]
fn a_check_finds_missing_and_changed_files() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("a", "a")?;
    files.record_scan("b", "b")?;
    let run = files.test.start()?;
    let drawn = files.draw(run, "x")?;
    files.test.end(run)?;
    let [of_a, of_b] = &*drawn else {
        return Err("expected two images".into());
    };
    let mut changes = ChangeSet::new(files.test.engine.schema());
    let entered = files.enter(&mut changes, "m")?;
    files.save(&changes)?;
    drop(changes);
    assert!(files.check(IfSizeOrTimeChanged)?.is_empty());

    fs::remove_file(files.scans.join("a"))?;
    fs::write(files.scans.join("b"), "other")?;
    fs::remove_file(of_a)?;
    fs::write(&entered, "other")?;
    // This one kept its size and time.
    let time = fs::metadata(of_b)?.modified()?;
    fs::write(of_b, "y")?;
    File::options().write(true).open(of_b)?.set_modified(time)?;

    let problems = |changed: &[ChangedFile]| {
        changed
            .iter()
            .map(|it| (it.full_path.clone(), it.problem, it.job.is_some()))
            .collect::<Vec<_>>()
    };
    let mut expected = vec![
        (files.scans.join("a"), FileProblem::Missing, false),
        (files.scans.join("b"), FileProblem::Changed, false),
        (of_a.clone(), FileProblem::Missing, true),
        (entered, FileProblem::Changed, false),
    ];
    assert_eq!(problems(&files.check(IfSizeOrTimeChanged)?), expected);
    expected.insert(3, (of_b.clone(), FileProblem::Changed, true));
    assert_eq!(problems(&files.check(Always)?), expected);

    // Nobody can tell what is in a folder that is not configured.
    let unknown = InputFolders::new(files.test.engine.schema(), &[None])?;
    let unreadable = files.check_in(&unknown, IfSizeOrTimeChanged)?;
    let first = unreadable.first().ok_or("no problem")?;
    assert_eq!(first.problem, FileProblem::CannotRead);
    assert_eq!(first.full_path, PathBuf::new());
    Ok(())
}

#[test]
fn a_cancelled_check_can_go_on() -> TestResult {
    let mut files = Files::new()?;
    files.record_scan("a", "a")?;
    fs::remove_file(files.scans.join("a"))?;
    let folders = files.folders()?;
    let partition = files.test.partition;
    let engine = &mut files.test.engine;
    let mut check = FileCheck::default();

    let recorded = engine.recorded_files(partition, &check, 10, &NEVER)?;
    let checked = recorded.check(&folders, IfSizeOrTimeChanged, &NEVER)?;
    let cancelled = AtomicBool::new(true);
    let stopped = engine.changed_files(partition, &mut check, checked, &cancelled);
    assert!(matches!(stopped, Err(EngineError::Cancelled)));

    let recorded = engine.recorded_files(partition, &check, 10, &NEVER)?;
    let checked = recorded.check(&folders, IfSizeOrTimeChanged, &NEVER)?;
    let page = engine.changed_files(partition, &mut check, checked, &NEVER)?;
    assert_eq!(page.files.len(), 1);
    Ok(())
}

#[test]
fn facts_are_found_by_their_input_file() -> TestResult {
    let mut files = Files::new()?;
    fs::create_dir_all(files.scans.join("deep"))?;
    files.record_scan("deep/s", "one")?;
    let expected = [(SCAN, "deep/s".to_owned())];
    let path = files.scans.join("deep/s");
    assert_eq!(files.facts_by(&path)?, expected);
    // The fact is still there when the file is not.
    fs::remove_file(&path)?;
    assert_eq!(files.facts_by(&path)?, expected);
    assert_eq!(files.facts_by(Path::new("/elsewhere"))?, []);
    Ok(())
}

#[test]
fn a_database_finds_only_its_own_files_folder() -> TestResult {
    let mut files = Files::new()?;
    // No files yet, so nothing can be missing.
    let reopen = |files: &mut Files, folder: Option<&Path>| -> TestResult {
        let database = open_database(&files.test.file)?;
        files.test.engine = Engine::open(database, Arc::new(schema()?), folder)?;
        Ok(())
    };
    let moved = files.root()?.join("moved");
    reopen(&mut files, Some(&moved))?;
    assert_eq!(files.test.engine.need(), None);
    assert!(!moved.exists());

    let mut changes = ChangeSet::new(files.test.engine.schema());
    let path = files.enter(&mut changes, "a")?;
    assert!(path.starts_with(&moved));
    files.save(&changes)?;
    drop(changes);

    // The folder is not saved, so without it the files are not found.
    reopen(&mut files, None)?;
    let engine = &mut files.test.engine;
    assert_eq!(engine.need(), Some(Need::FilesFolder));
    assert!(matches!(
        engine.start_run(files.test.partition, NOW),
        Err(EngineError::NeedsFilesFolder { .. })
    ));
    let wrong = moved.join("manual");
    assert!(message(engine.use_files_folder(&wrong)).contains("no files"));
    assert_eq!(engine.need(), Some(Need::FilesFolder));
    engine.use_files_folder(&moved)?;
    assert_eq!(engine.need(), None);
    assert!(files.check(Always)?.is_empty());

    // A new folder is empty, and the old one is then that of nobody.
    reopen(&mut files, None)?;
    files.test.engine.create_files_folder()?;
    assert_eq!(files.test.engine.need(), None);
    let [ref lost] = *files.check(Always)? else {
        return Err("expected one lost file".into());
    };
    assert_eq!(lost.problem, FileProblem::Missing);
    reopen(&mut files, Some(&moved))?;
    assert_eq!(files.test.engine.need(), Some(Need::FilesFolder));
    let refused = message(files.test.engine.create_files_folder());
    assert!(refused.contains("another database"), "{refused}");

    // Another process may create the folder first.
    fs::remove_dir_all(files.root()?)?;
    reopen(&mut files, None)?;
    let mut other = Engine::open(open_database(&files.test.file)?, Arc::new(schema()?), None)?;
    assert_eq!(other.need(), Some(Need::FilesFolder));
    other.create_files_folder()?;
    files.test.engine.create_files_folder()?;
    assert_eq!(files.test.engine.need(), None);
    files.enter(&mut ChangeSet::new(files.test.engine.schema()), "b")?;
    Ok(())
}

#[test]
fn an_engine_notices_when_another_one_replaced_the_files_folder() -> TestResult {
    let mut files = Files::new()?;
    let mut changes = ChangeSet::new(files.test.engine.schema());
    files.enter(&mut changes, "a")?;

    let empty = files.root()?.join("empty");
    let database = open_database(&files.test.file)?;
    let mut other = Engine::open(database, Arc::new(schema()?), Some(&empty))?;
    assert_eq!(other.need(), Some(Need::FilesFolder));
    other.create_files_folder()?;

    assert!(matches!(
        files.save(&changes),
        Err(EngineError::NeedsFilesFolder { .. })
    ));
    assert!(matches!(
        files.test.engine.find_unused_files(),
        Err(EngineError::NeedsFilesFolder { .. })
    ));
    Ok(())
}

#[test]
fn a_database_in_memory_keeps_its_files_until_it_closes() -> TestResult {
    init_sqlite()?;
    let open = |folder: Option<&Path>| -> Result<_, Box<dyn Error>> {
        let database = SqliteDatabase::open(&OpenOptions {
            path: ":memory:",
            password: "",
            vfs: None,
            mode: OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        })?;
        Ok(Engine::open(database, Arc::new(schema()?), folder))
    };
    assert!(message(open(Some(Path::new("files")))?).contains("memory"));

    let mut engine = open(None)??;
    let folder = engine.files_folder().ok_or("no folder")?.to_owned();
    assert!(!folder.exists());
    let mut changes = ChangeSet::new(engine.schema());
    let file = write(&engine.change_set_files(&mut changes)?, "a", "a")?;
    assert!(file.full_path.starts_with(&folder));
    engine.find_unused_files()?.delete(&NEVER)?;
    assert!(file.full_path.exists());
    drop((changes, engine));
    assert!(!folder.exists());
    Ok(())
}
