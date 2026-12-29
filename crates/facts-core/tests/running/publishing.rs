//! Publishing the files of current facts to a folder.

use std::fs;
use std::path::PathBuf;
use std::thread;

use facts_core::{
    EditedFiles, FileHashing, InputFolders, OutputFolderId, OutputFolders, PartitionFolders,
    PublishLock, PublishOptions, PublishResult,
    PublishStatus::{
        self, Added, Deleted, Edited, Failed, NameCollision, Overwritten, Replaced, Unchanged,
    },
};

use super::files::{DRAW, FILE, Files, IMAGE, SCAN, files_in, job_files, make_old, write};
use super::*;

const IMAGES: OutputFolderId = OutputFolderId(0);
const OVERWRITE: PublishOptions = PublishOptions {
    edited_files: EditedFiles::Overwrite,
    hashing: FileHashing::IfSizeOrTimeChanged,
    dry_run: false,
};

type Statuses = Vec<(String, PublishStatus)>;

struct Publishing {
    files: Files,
    /// The output folder. It is deleted with the rest of the test's files.
    folder: PathBuf,
    /// How often the job ran.
    runs: u32,
}

impl Publishing {
    fn new() -> Result<Self, Box<dyn Error>> {
        let files = Files::new()?;
        let folder = files.root()?.join("output of the test");
        Ok(Self {
            files,
            folder,
            runs: 0,
        })
    }

    /// Makes the job output exactly these images: the name of each fact, its path and its content.
    fn output(&mut self, images: &[(&str, &str, &str)]) -> TestResult {
        self.runs = self.runs.checked_add(1).ok_or("too many runs")?;
        self.files
            .record_scan("scan", &format!("scan {}", self.runs))?;
        let run = self.files.test.start()?;
        let mut chunk = self.files.test.require_claim(run, DRAW)?;
        let (_, attempt) = named_attempts(&chunk)?.remove(0);
        let written = job_files(&mut self.files.test, &mut chunk, attempt)?;
        // Facts can share a file.
        let mut completed = std::collections::HashMap::new();
        for (_, path, content) in images {
            if !completed.contains_key(path) {
                completed.insert(*path, write(&written, path, content)?);
            }
        }
        let images: Vec<_> = images
            .iter()
            .filter_map(|(name, path, _)| Some((*name, &**completed.get(path)?)))
            .collect();
        chunk.complete(attempt, &self.files.images(&images)?)?;
        self.files.test.finish(&mut chunk)?;
        self.files.test.end(run)
    }

    /// Runs a job for each of these scans, which outputs one image: the name of the scan, the name of
    /// the fact and its path. The content is the name of the scan.
    fn output_each(&mut self, images: &[(&str, &str, &str)]) -> TestResult {
        for (scan, _, _) in images {
            self.files.record_scan(scan, scan)?;
        }
        let run = self.files.test.start()?;
        let mut chunk = self.files.test.require_claim(run, DRAW)?;
        for (scan, attempt) in named_attempts(&chunk)? {
            let (_, name, path) = images
                .iter()
                .find(|(of, _, _)| *of == scan)
                .ok_or("a job for another scan")?;
            let written = job_files(&mut self.files.test, &mut chunk, attempt)?;
            let image = write(&written, path, &scan)?;
            chunk.complete(attempt, &self.files.images(&[(name, &image)])?)?;
        }
        self.files.test.finish(&mut chunk)?;
        self.files.test.end(run)
    }

    fn result(&mut self, options: PublishOptions) -> Result<PublishResult, EngineError> {
        let engine = &mut self.files.test.engine;
        let files = engine.files_to_publish(self.files.test.partition, IMAGES, &NEVER)?;
        let compared = files.compare(&self.folder, options, &NEVER)?;
        let elsewhere = engine.recorded_elsewhere(&compared, &NEVER)?;
        compared.publish(&elsewhere, &NEVER)
    }

    /// Publishes, after checking that a dry run says the same and changes nothing.
    fn publish_with(&mut self, options: PublishOptions) -> Result<Statuses, Box<dyn Error>> {
        let before = contents(&self.folder)?;
        let dry_run = self.result(PublishOptions {
            dry_run: true,
            ..options
        })?;
        assert_eq!(contents(&self.folder)?, before);
        let result = self.result(options)?;
        let statuses = statuses(&result);
        assert_eq!(self::statuses(&dry_run), statuses);
        Ok(statuses)
    }

    fn publish(&mut self) -> Result<Statuses, Box<dyn Error>> {
        self.publish_with(PublishOptions::default())
    }

    fn write(&self, path: &str, content: &str) -> TestResult {
        let path = self.folder.join(path);
        fs::create_dir_all(path.parent().ok_or("no folder")?)?;
        Ok(fs::write(path, content)?)
    }

    fn contents(&self) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        contents(&self.folder)
    }
}

fn statuses(result: &PublishResult) -> Statuses {
    result
        .files
        .iter()
        .map(|file| (file.path.to_string(), file.status))
        .collect()
}

fn contents(folder: &Path) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    if !folder.exists() {
        return Ok(Vec::new());
    }
    files_in(folder)?
        .into_iter()
        .map(|path| {
            let content = fs::read_to_string(folder.join(&path)).unwrap_or_default();
            Ok((path, content))
        })
        .collect()
}

/// Returns the names of the facts of a file.
fn facts_of(result: &PublishResult, file: usize) -> Result<Vec<String>, Box<dyn Error>> {
    let position = |position: &facts_core::RowPosition| {
        let (kind, facts) = result.facts.get(position.batch).ok_or("no batch")?;
        assert_eq!(*kind, IMAGE);
        text(facts, position.row, NAME)
    };
    let file = result.files.get(file).ok_or("no file")?;
    file.facts.iter().map(position).collect()
}

fn status(path: &str, status: PublishStatus) -> (String, PublishStatus) {
    (path.to_owned(), status)
}

fn content(path: &str, content: &str) -> (String, String) {
    (path.to_owned(), content.to_owned())
}

#[test]
fn a_folder_gets_what_changed_since() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "pages/b.png", "two")])?;
    assert_eq!(
        test.publish()?,
        [status("a.png", Added), status("pages/b.png", Added)]
    );
    test.write("notes.txt", "of the user")?;
    assert_eq!(
        test.publish()?,
        [status("a.png", Unchanged), status("pages/b.png", Unchanged)]
    );

    test.output(&[("a", "a.png", "three"), ("c", "c.png", "four")])?;
    assert_eq!(
        test.publish()?,
        [
            status("a.png", Replaced),
            status("c.png", Added),
            status("pages/b.png", Deleted)
        ]
    );
    assert_eq!(
        test.contents()?,
        [
            content("a.png", "three"),
            content("c.png", "four"),
            content("notes.txt", "of the user")
        ]
    );
    assert!(!test.folder.join("pages").exists());
    // Nothing is left to report about the old file.
    assert_eq!(
        test.publish()?,
        [status("a.png", Unchanged), status("c.png", Unchanged)]
    );
    Ok(())
}

#[test]
fn edited_files_belong_to_the_user() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "x/b.png", "two")])?;
    test.publish()?;
    test.write("a.png", "edited")?;
    // It has the same size.
    test.write("x/b.png", "owt")?;
    assert_eq!(
        test.publish()?,
        [status("a.png", Edited), status("x/b.png", Edited)]
    );

    test.output(&[("a", "a.png", "three")])?;
    assert_eq!(
        test.publish()?,
        [status("a.png", Edited), status("x/b.png", Edited)]
    );
    let result = test.result(PublishOptions::default())?;
    assert_eq!(facts_of(&result, 0)?, ["a"]);
    assert_eq!(facts_of(&result, 1)?, Vec::<String>::new());

    // A file without a fact is never overwritten or deleted.
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [status("a.png", Overwritten), status("x/b.png", Edited)]
    );
    assert_eq!(
        test.contents()?,
        [content("a.png", "three"), content("x/b.png", "owt")]
    );
    Ok(())
}

#[test]
fn an_edit_with_the_same_size_and_time_is_found_by_hashing_only() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    test.publish()?;
    let path = test.folder.join("a.png");
    let time = fs::metadata(&path)?.modified()?;
    fs::write(&path, "two")?;
    File::options()
        .write(true)
        .open(&path)?
        .set_modified(time)?;
    assert_eq!(test.publish()?, [status("a.png", Unchanged)]);
    let always = PublishOptions {
        hashing: FileHashing::Always,
        ..PublishOptions::default()
    };
    assert_eq!(test.publish_with(always)?, [status("a.png", Edited)]);
    Ok(())
}

#[test]
fn a_file_with_the_same_content_gets_its_time_back() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    test.publish()?;
    let path = test.folder.join("a.png");
    let time = fs::metadata(&path)?.modified()?;
    make_old(&path, 1)?;
    assert_eq!(test.publish()?, [status("a.png", Unchanged)]);
    assert_eq!(fs::metadata(&path)?.modified()?, time);
    Ok(())
}

#[test]
fn a_name_that_several_facts_have_is_not_published() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "b.png", "two")])?;
    test.publish()?;
    // Both facts have the very same file. The other name is a file and a folder.
    test.output(&[
        ("a", "a.png", "one"),
        ("b", "a.png", "one"),
        ("c", "b.png", "two"),
        ("d", "B.png/x.png", "three"),
    ])?;
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [
            status("a.png", NameCollision),
            status("b.png", NameCollision),
            status("B.png/x.png", NameCollision)
        ]
    );
    assert_eq!(test.contents()?, []);
    let result = test.result(PublishOptions::default())?;
    assert_eq!(facts_of(&result, 0)?, ["a", "b"]);
    assert_eq!(facts_of(&result, 1)?, ["c"]);

    test.write("a.png", "edited")?;
    assert_eq!(
        test.publish_with(OVERWRITE)?[0],
        status("a.png", NameCollision)
    );
    assert_eq!(test.contents()?, [content("a.png", "edited")]);
    Ok(())
}

#[test]
fn a_file_of_another_partition_stays() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "of 2026"), ("b", "b.png", "of 2026 too")])?;
    test.publish()?;

    test.files.test.partition = open_year(&mut test.files.test.engine, 2027)?;
    test.output(&[("a", "a.png", "of 2027")])?;
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [status("a.png", NameCollision)]
    );
    assert_eq!(test.contents()?.len(), 2);

    // Once it is edited, it is no longer a file of 2026.
    test.write("a.png", "edited")?;
    assert_eq!(test.publish()?, [status("a.png", Edited)]);
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [status("a.png", Overwritten)]
    );
    // An old file of ours that has the content of 2026 now is not reported.
    test.output(&[])?;
    test.write("a.png", "of 2026")?;
    assert_eq!(test.publish()?, []);
    Ok(())
}

#[test]
fn files_and_folders_can_trade_names() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "x", "a file"), ("b", "y/1/b.png", "in a folder")])?;
    test.publish()?;
    test.output(&[("a", "x/a.png", "in a folder"), ("b", "y", "a file")])?;
    assert_eq!(
        test.publish()?,
        [
            status("x", Deleted),
            status("x/a.png", Added),
            status("y", Added),
            status("y/1/b.png", Deleted)
        ]
    );
    assert_eq!(
        test.contents()?,
        [content("x/a.png", "in a folder"), content("y", "a file")]
    );
    Ok(())
}

#[test]
fn what_the_user_put_in_the_way_stays() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[
        ("a", "x/a.png", "one"),
        ("b", "y", "two"),
        ("c", "z.png", "three"),
    ])?;
    test.write("x", "a file")?;
    test.write("y/notes.txt", "a file")?;
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [
            status("x/a.png", Failed),
            status("y", Failed),
            status("z.png", Added)
        ]
    );
    let result = test.result(OVERWRITE)?;
    for file in result.files.iter().take(2) {
        let error = file.error.as_ref().ok_or("no error")?;
        assert!(
            error
                .message
                .contains(&test.folder.join("x").display().to_string())
                || error
                    .message
                    .contains(&test.folder.join("y").display().to_string())
        );
        assert!(error.cause.is_none());
    }
    assert_eq!(facts_of(&result, 1)?, ["b"]);
    assert_eq!(
        test.contents()?,
        [
            content("x", "a file"),
            content("y/notes.txt", "a file"),
            content("z.png", "three")
        ]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_are_never_followed() -> TestResult {
    use std::os::unix::fs::symlink;

    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "x/b.png", "two")])?;
    test.publish()?;
    let elsewhere = test.files.root()?.join("elsewhere");
    fs::create_dir_all(&elsewhere)?;
    fs::rename(test.folder.join("a.png"), elsewhere.join("a.png"))?;
    fs::rename(test.folder.join("x/b.png"), elsewhere.join("b.png"))?;
    fs::remove_dir(test.folder.join("x"))?;
    symlink(elsewhere.join("a.png"), test.folder.join("a.png"))?;
    symlink(&elsewhere, test.folder.join("x"))?;

    assert_eq!(
        test.publish()?,
        [status("a.png", Edited), status("x/b.png", Failed)]
    );
    test.output(&[("a", "a.png", "three")])?;
    // The old file could be behind the link, but that is not ours.
    assert_eq!(
        test.publish_with(OVERWRITE)?,
        [status("a.png", Overwritten)]
    );
    assert!(fs::symlink_metadata(test.folder.join("a.png"))?.is_file());
    assert_eq!(
        contents(&elsewhere)?,
        [content("a.png", "one"), content("b.png", "two")]
    );
    assert!(test.folder.join("x").is_symlink());
    Ok(())
}

#[test]
fn a_name_can_change_its_case() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "Pages/A.png", "one")])?;
    test.publish()?;
    test.output(&[("a", "Pages/a.png", "one")])?;
    assert_eq!(test.publish()?, [status("Pages/a.png", Replaced)]);
    assert_eq!(test.contents()?, [content("Pages/a.png", "one")]);
    test.output(&[("a", "Pages/A.png", "two")])?;
    assert_eq!(test.publish()?, [status("Pages/A.png", Replaced)]);
    assert_eq!(test.contents()?, [content("Pages/A.png", "two")]);
    assert_eq!(test.publish()?, [status("Pages/A.png", Unchanged)]);
    Ok(())
}

#[test]
fn a_folder_can_change_its_case() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "Pages/a.png", "one"), ("b", "Pages/b.png", "two")])?;
    test.publish()?;
    test.output(&[("a", "pages/a.png", "one"), ("b", "pages/b.png", "new two")])?;
    let files = test.publish()?;
    let names: Vec<_> = files.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(names, ["pages/a.png", "pages/b.png"]);

    // Where case does not matter, the folder keeps its name.
    let contents = test.contents()?;
    let folder = if test.folder.join("PAGES").exists() {
        assert_eq!(files[0].1, Unchanged);
        "Pages"
    } else {
        "pages"
    };
    assert_eq!(
        contents,
        [
            content(&format!("{folder}/a.png"), "one"),
            content(&format!("{folder}/b.png"), "new two")
        ]
    );
    assert_eq!(
        test.publish()?,
        [
            status("pages/a.png", Unchanged),
            status("pages/b.png", Unchanged)
        ]
    );
    Ok(())
}

#[test]
fn greek_names_can_differ_only_in_case() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "ΟΔΟΣ.png", "one")])?;
    test.publish()?;
    test.output(&[("a", "οδος.png", "one")])?;
    assert_eq!(test.publish()?, [status("οδος.png", Replaced)]);
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn the_file_with_an_old_name_stays_if_the_new_one_fails() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "x/a.png", "one")])?;
    test.publish()?;
    test.write("X", "of the user")?;
    test.output(&[("a", "X/a.png", "one")])?;
    assert_eq!(test.publish()?, [status("X/a.png", Failed)]);
    assert_eq!(
        test.contents()?,
        [content("X", "of the user"), content("x/a.png", "one")]
    );
    Ok(())
}

#[test]
fn an_older_copy_with_another_name_stays_if_the_new_one_fails() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[
        ("a", "old.png", "one"),
        ("b", "x", "two"),
        ("c", "c.png", "three"),
    ])?;
    test.publish()?;
    test.output(&[
        ("a", "new.png", "new one"),
        ("b", "y.png", "new two"),
        // The file `x` must go for this one.
        ("d", "x/d.png", "four"),
    ])?;
    let attempts = test.files.root()?.join("attempts");
    for file in files_in(&attempts)? {
        if file.ends_with("new.png") || file.ends_with("y.png") {
            fs::remove_file(attempts.join(file))?;
        }
    }
    assert_eq!(
        test.publish()?,
        [
            status("c.png", Deleted),
            status("new.png", Failed),
            status("x", Deleted),
            status("x/d.png", Added),
            status("y.png", Failed)
        ]
    );
    assert_eq!(
        test.contents()?,
        [content("old.png", "one"), content("x/d.png", "four")]
    );
    Ok(())
}

#[test]
fn an_older_copy_stays_if_the_new_one_cannot_be_written() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "x/b.png", "two")])?;
    test.publish()?;
    // Nothing can be copied to `x` with a folder in place of the unfinished copy.
    let id = fs::read_to_string(test.files.root()?.join("facts-files-id"))?;
    fs::create_dir(test.folder.join(format!("x/.facts-{}.tmp", id.trim())))?;
    test.output(&[("a", "x/a.png", "one"), ("b", "x/b.png", "two")])?;
    assert_eq!(
        statuses(&test.result(PublishOptions::default())?),
        [status("x/a.png", Failed), status("x/b.png", Unchanged)]
    );
    assert_eq!(
        test.contents()?,
        [content("a.png", "one"), content("x/b.png", "two")]
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn names_that_collide_have_one_entry() -> TestResult {
    let mut test = Publishing::new()?;
    test.output_each(&[("one", "one", "A.png"), ("two", "two", "a.png")])?;
    for edited in ["A.png", "a.png"] {
        test.write(edited, "edited")?;
        let [(_, NameCollision)] = &*test.publish()? else {
            return Err("there is not exactly one name collision".into());
        };
        assert_eq!(test.contents()?, [content(edited, "edited")]);
        fs::remove_file(test.folder.join(edited))?;
    }
    Ok(())
}

#[test]
#[cfg(unix)]
fn a_folder_that_gets_other_files_keeps_its_permissions() -> TestResult {
    use std::os::unix::fs::PermissionsExt as _;

    let mut test = Publishing::new()?;
    test.output(&[("a", "x/a.png", "one")])?;
    test.publish()?;
    let folder = test.folder.join("x");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
    test.output(&[("a", "x/b.png", "one")])?;
    test.publish()?;
    assert_eq!(fs::metadata(&folder)?.permissions().mode() & 0o777, 0o700);
    Ok(())
}

#[test]
fn a_cancelled_publish_can_be_finished_later() -> TestResult {
    let mut test = Publishing::new()?;
    let names: Vec<String> = (0..200).map(|index| format!("{index:03}.png")).collect();
    let images: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), name.as_str(), "one"))
        .collect();
    test.output(&images)?;
    let last = test.folder.join("199.png");
    let mut was_cancelled = false;
    // It is cancelled in time in nearly every try.
    for _ in 0..50 {
        let files =
            test.files
                .test
                .engine
                .files_to_publish(test.files.test.partition, IMAGES, &NEVER)?;
        let elsewhere = facts_core::RecordedElsewhere::default();
        let compared = files.compare(&test.folder, PublishOptions::default(), &NEVER)?;
        let cancelled = AtomicBool::new(false);
        let first = test.folder.join("000.png");
        let result = thread::scope(|scope| {
            let publishing = scope.spawn(|| compared.publish(&elsewhere, &cancelled));
            while !first.exists() && !publishing.is_finished() {
                thread::yield_now();
            }
            cancelled.store(true, std::sync::atomic::Ordering::Release);
            publishing.join()
        });
        if matches!(result, Ok(Err(EngineError::Cancelled))) && first.exists() {
            was_cancelled = true;
            break;
        }
        fs::remove_dir_all(&test.folder)?;
    }
    assert!(was_cancelled);
    assert!(!last.exists());
    let copied = test.contents()?;
    assert!(
        copied
            .iter()
            .all(|(name, content)| names.contains(name) && content == "one")
    );

    let files = test.publish()?;
    let added = files.iter().filter(|(_, status)| *status == Added).count();
    assert_eq!(added + copied.len(), names.len());
    assert_eq!(test.contents()?.len(), names.len());
    Ok(())
}

#[test]
fn a_lost_file_of_the_engine_fails_alone() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[
        ("a", "a.png", "one"),
        ("b", "b.png", "two"),
        ("c", "c.png", "three"),
    ])?;
    test.publish()?;
    test.output(&[
        ("a", "a.png", "new one"),
        ("b", "b.png", "new two"),
        ("c", "c.png", "three"),
    ])?;
    let attempts = test.files.root()?.join("attempts");
    for file in files_in(&attempts)? {
        let path = attempts.join(&file);
        let is_new = fs::read_to_string(&path)?.starts_with("new");
        if file.ends_with("0_a.png") && is_new {
            fs::remove_file(path)?;
        } else if file.ends_with("1_b.png") && is_new {
            fs::write(path, "changed")?;
        } else if file.ends_with("c.png") {
            // It is not needed, because the copy is current.
            fs::remove_file(path)?;
        }
    }
    assert_eq!(
        test.publish()?,
        [
            status("a.png", Failed),
            status("b.png", Failed),
            status("c.png", Unchanged)
        ]
    );
    let result = test.result(PublishOptions::default())?;
    let error = result.files[0].error.as_ref().ok_or("no error")?;
    assert!(
        error
            .cause
            .as_ref()
            .and_then(std::io::Error::raw_os_error)
            .is_some()
    );
    assert!(
        result.files[1]
            .error
            .as_ref()
            .ok_or("no error")?
            .cause
            .is_none()
    );
    // The older copies stay.
    assert_eq!(
        test.contents()?,
        [
            content("a.png", "one"),
            content("b.png", "two"),
            content("c.png", "three")
        ]
    );
    Ok(())
}

#[test]
fn nothing_changes_if_the_files_of_the_engine_are_gone() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one"), ("b", "b.png", "two")])?;
    test.publish()?;
    test.output(&[("a", "a.png", "three")])?;
    let id = test.files.root()?.join("facts-files-id");
    let saved_id = fs::read(&id)?;
    fs::remove_file(&id)?;
    assert!(matches!(
        test.result(PublishOptions::default()),
        Err(EngineError::NeedsFilesFolder { .. })
    ));
    assert_eq!(test.contents()?.len(), 2);

    // The published copies could be the last ones.
    fs::write(&id, saved_id)?;
    test.output(&[])?;
    fs::remove_file(&id)?;
    assert!(matches!(
        test.result(PublishOptions::default()),
        Err(EngineError::NeedsFilesFolder { .. })
    ));
    assert_eq!(test.contents()?.len(), 2);
    Ok(())
}

#[test]
fn freshness_says_what_may_change() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    let result = test.result(PublishOptions::default())?;
    assert_eq!(result.files[0].freshness, facts_core::Freshness::default());

    test.files.record_scan("scan", "another scan")?;
    let result = test.result(PublishOptions::default())?;
    assert!(result.files[0].freshness.job_may_run);
    assert!(!result.files[0].freshness.is_outdated_manual_entry);

    let mut changes = ChangeSet::new(test.files.test.engine.schema());
    test.files.enter(&mut changes, "a")?;
    test.files.save(&changes)?;
    drop(changes);
    let result = test.result(PublishOptions::default())?;
    assert_eq!(
        statuses(&result),
        [status("a", Added), status("a.png", Deleted)]
    );
    assert_eq!(result.files[0].freshness, facts_core::Freshness::default());

    test.output(&[("a", "a.png", "two")])?;
    let result = test.result(PublishOptions::default())?;
    assert_eq!(statuses(&result), [status("a", Unchanged)]);
    assert!(!result.files[0].freshness.job_may_run);
    assert!(result.files[0].freshness.is_outdated_manual_entry);
    Ok(())
}

#[test]
fn a_crash_leaves_nothing_that_the_next_publish_keeps() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "x/a.png", "one"), ("b", "b.png", "two")])?;
    test.publish()?;
    let id = fs::read_to_string(test.files.root()?.join("facts-files-id"))?;
    let unfinished = format!(".facts-{}.tmp", id.trim());
    test.write(&unfinished, "half")?;
    test.write(&format!("x/{unfinished}"), "half")?;
    test.write(".facts-0123.tmp", "of another database")?;
    test.output(&[("b", "b.png", "two")])?;
    test.publish()?;
    assert_eq!(
        test.contents()?,
        [
            content(".facts-0123.tmp", "of another database"),
            content("b.png", "two")
        ]
    );
    assert!(!test.folder.join("x").exists());
    Ok(())
}

#[test]
fn a_second_publish_waits_for_the_first() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    let files_folder = test.files.test.engine.written_files_folder()?;
    let first = PublishLock::take(&files_folder, &test.folder, &NEVER)?;
    let other = PublishLock::take(&files_folder, &test.files.root()?.join("other"), &NEVER)?;
    drop(other);
    let cancelled = AtomicBool::new(false);
    thread::scope(|scope| -> TestResult {
        let second = scope.spawn(|| PublishLock::take(&files_folder, &test.folder, &cancelled));
        thread::sleep(Duration::from_millis(30));
        assert!(!second.is_finished());
        cancelled.store(true, std::sync::atomic::Ordering::Release);
        let second = second.join().map_err(|_panic| "panicked")?;
        assert!(matches!(second, Err(EngineError::Cancelled)));
        Ok(())
    })?;
    drop(first);
    PublishLock::take(&files_folder, &test.folder, &NEVER)?;
    Ok(())
}

#[test]
fn the_facts_of_a_published_file_are_found_by_its_name() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[
        ("a", "x/Ă.png", "one"),
        ("b", "b.png", "two"),
        ("c", "b.png", "two"),
    ])?;
    test.publish()?;
    test.write("x/Ă.png", "edited")?;
    let folders = OutputFolders::new(test.files.test.engine.schema(), &[test.folder.to_str()])?;
    let mut facts_of = |path: &str| {
        test.files
            .facts_by_file_in(&folders, &test.folder.join(path))
    };
    let image = |name: &str| (IMAGE, name.to_owned());
    assert_eq!(facts_of("x/Ă.png")?, [image("a")]);
    assert_eq!(facts_of("x/ă.png")?, [image("a")]);
    assert_eq!(facts_of("b.png")?, [image("b"), image("c")]);
    assert_eq!(facts_of("c.png")?, []);
    assert_eq!(facts_of("../b.png")?, []);
    Ok(())
}

#[test]
fn only_what_a_current_fact_has_is_found_by_its_name() -> TestResult {
    let mut test = Publishing::new()?;
    // One of the two is held back.
    test.output_each(&[("one", "same", "one.png"), ("two", "same", "two.png")])?;
    let published = test.publish()?;
    let [(published, Added)] = &*published else {
        return Err("not one file was added".into());
    };
    let held_back = if published == "one.png" {
        "two.png"
    } else {
        "one.png"
    };

    let folders = OutputFolders::new(test.files.test.engine.schema(), &[test.folder.to_str()])?;
    let folder = test.folder.clone();
    let facts_of = |test: &mut Publishing, path: &str| {
        test.files.facts_by_file_in(&folders, &folder.join(path))
    };
    let image = [(IMAGE, "same".to_owned())];
    assert_eq!(facts_of(&mut test, published)?, image);
    assert_eq!(facts_of(&mut test, held_back)?, []);

    let mut changes = ChangeSet::new(test.files.test.engine.schema());
    test.files.enter(&mut changes, "same")?;
    test.files.save(&changes)?;
    drop(changes);
    assert_eq!(facts_of(&mut test, published)?, []);
    assert_eq!(facts_of(&mut test, "same")?, image);
    Ok(())
}

#[test]
fn a_fact_without_its_scan_is_not_found_by_its_name() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    test.publish()?;
    let folders = OutputFolders::new(test.files.test.engine.schema(), &[test.folder.to_str()])?;
    test.files.test.retract(SCAN, "scan")?;
    let path = test.folder.join("a.png");
    assert_eq!(test.files.facts_by_file_in(&folders, &path)?, []);
    assert_eq!(test.publish()?, [status("a.png", Deleted)]);
    assert_eq!(test.files.facts_by_file_in(&folders, &path)?, []);
    Ok(())
}

#[test]
fn only_files_that_rules_output_can_be_published() -> TestResult {
    let mut schema = files::schema()?;
    let folder = schema.add_output_folder("scans")?;
    assert!(message(schema.add_output_folder("scans")).contains("duplicate output folder"));
    assert!(message(schema.add_published_file(folder, IMAGE, NAME)).contains("is not a file"));
    assert!(message(schema.add_published_file(IMAGES, IMAGE, FILE)).contains("twice"));
    schema.add_published_file(folder, SCAN, FILE)?;
    assert!(message(schema.validate()).contains("no rule outputs it"));
    Ok(())
}

#[test]
fn output_folders_are_not_saved() -> TestResult {
    let mut test = Publishing::new()?;
    test.output(&[("a", "a.png", "one")])?;
    let file = test.files.test.file;
    drop(test.files.test.engine);
    let mut schema = files::schema()?;
    schema.add_output_folder("more")?;
    let engine = open(schema, &file)?;
    assert!(engine.need().is_none());
    Ok(())
}

#[test]
fn an_output_folder_is_apart_from_other_folders() -> TestResult {
    let test = Publishing::new()?;
    let schema = Arc::clone(test.files.test.engine.schema());
    let files_folder = test.files.test.engine.written_files_folder()?;
    let root = test.files.root()?.with_extension("elsewhere");
    let path = |name: &str| root.join(name).to_string_lossy().into_owned();
    let input = |name: &str| InputFolders::new(&schema, &[Some(&path(name))]);
    let output = |name: &str| OutputFolders::new(&schema, &[Some(&path(name))]);
    let check = |new: (&str, &str),
                 open: (&str, &str),
                 partition: i64|
     -> Result<Result<(), String>, Box<dyn Error>> {
        let find = |(in_name, out_name)| -> Result<_, EngineError> {
            Ok(PartitionFolders::find(
                &input(in_name)?,
                &output(out_name)?,
                &files_folder,
            ))
        };
        Ok(find(new)?
            .check(
                Some(PartitionId(1)),
                &[(PartitionId(partition), &find(open)?)],
            )
            .map_err(|error| error.to_string()))
    };
    assert_eq!(check(("in", "out"), ("in", "out 2"), 2)?, Ok(()));
    let overlaps = |result: Result<(), String>, folders: &str| {
        let error = result
            .err()
            .unwrap_or_default()
            .replace(&*root.to_string_lossy(), "");
        assert_eq!(error, folders);
    };
    overlaps(
        check(("in", "in/out"), ("in", "out 2"), 2)?,
        &format!(
            "output folder 'images' at '{0}in{0}out' overlaps input folder 'scans' at '{0}in'",
            std::path::MAIN_SEPARATOR
        ),
    );
    for (new, open) in [
        (("in", "out"), ("in", "out")),
        (("in", "out/2027"), ("in", "out")),
        (("in", "other/../out"), ("in", "out")),
        (("in", "out"), ("in", "out/2027")),
        (("in", "out"), ("out", "out 2")),
        (("out", "out 2"), ("in", "out")),
    ] {
        assert!(check(new, open, 2)?.is_err(), "{new:?} {open:?}");
    }
    // The same partition is open twice.
    assert_eq!(check(("in", "out"), ("in", "out"), 1)?, Ok(()));
    assert!(check(("in", "out/x"), ("in", "out"), 1)?.is_err());

    let inside = test.files.root()?.join("published");
    let new = PartitionFolders::find(
        &InputFolders::new(&schema, &[None])?,
        &OutputFolders::new(&schema, &[inside.to_str()])?,
        &files_folder,
    );
    assert!(message(new.check(None, &[])).contains("the folder of the engine's files"));
    Ok(())
}
