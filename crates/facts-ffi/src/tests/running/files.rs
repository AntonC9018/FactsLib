//! Files of jobs and change sets.

use super::*;
use crate::changes::{facts_change_set_add_manual_entries, facts_change_set_prepare_files};
use crate::cleanup::{
    FactsDeletedFileCounts, FactsDeletedFiles, FactsNotDeletedFile, facts_delete_unused_files,
    facts_deleted_file_counts, facts_deleted_files_free, facts_get_not_deleted_file,
};
use crate::data::{facts_row_set_count, facts_row_set_kind};
use crate::engine::{facts_create_files_folder, facts_use_files_folder};
use crate::query::{
    FactsChangedFilesOptions, facts_query_changed_files, facts_query_facts_by_file,
};
use crate::reports::{
    FactsChangedFile, FactsChangedFilePage, FactsFileCheckProgress, FactsFileProblem,
    facts_changed_file_page_count, facts_changed_file_page_facts, facts_changed_file_page_free,
    facts_changed_file_page_progress, facts_get_changed_file, facts_query_next_changed_files,
};
use crate::written_files::{
    FactsFileWriter, facts_change_set_copy_file, facts_change_set_create_file,
    facts_file_writer_complete, facts_file_writer_free, facts_file_writer_write,
    facts_job_copy_file, facts_job_create_file,
};

pub(super) const SCAN: FactsKindId = FactsKindId { number: 3 };
pub(super) const FILE: FactsPropertyId = FactsPropertyId { number: 1 };
const SCANS: FactsRuleId = FactsRuleId { number: 2 };

/// `scan` outputs a file for each page.
pub(super) fn schema_with_files() -> *mut FactsSchema {
    let pointer = build_schema();
    let schema = as_mut(pointer);
    let kind = read(|kind, error| facts_schema_add_kind(Some(schema), txt("scan"), kind, error));
    assert_eq!(kind, SCAN);
    let value = FactsKeep::FactsKeepValue;
    add_prop(schema, kind, "name", FactsType::FactsText, value, KEY);
    add_prop(schema, kind, "file", FactsType::FactsFile, value, 0);
    let rule =
        read(|id, error| facts_schema_add_rule(Some(schema), Some(&rule_named("scan")), id, error));
    assert_eq!(rule, SCANS);
    let one = MaybeUninit::new(FactsCardinality::FactsOne);
    let added = outcome(|error| facts_rule_add_output(Some(schema), rule, SCAN, one, error));
    assert_eq!(added, OK);
    let anchor = page_input(MaybeUninit::new(FactsInputRole::FactsAnchor));
    let _ =
        read(|input, error| facts_rule_add_input(Some(schema), rule, Some(&anchor), input, error));
    pointer
}

fn free_writer(writer: *mut FactsFileWriter) {
    // SAFETY: the tests free every writer once.
    unsafe { facts_file_writer_free(writer) };
}

/// Writes `content` and completes the file.
fn fill(writer: *mut FactsFileWriter, content: &str) -> FactsFileValue {
    let writer = as_mut(writer);
    let (start, rest) = content.split_at(1);
    for part in [start, rest] {
        let written = outcome(|error| facts_file_writer_write(Some(writer), txt(part), error));
        assert_eq!(written, OK);
    }
    read(|file, error| facts_file_writer_complete(Some(writer), file, error))
}

fn full_path(file: &FactsFileValue) -> PathBuf {
    PathBuf::from(read_text(file.full_path))
}

impl Host {
    fn with_files(name: &str) -> Self {
        Self::create_with(name, schema_with_files())
    }

    /// A change set that can have files.
    fn change_set(&self) -> *mut FactsChangeSet {
        let changes = self.unprepared_change_set();
        assert_eq!(prepare_files(changes), OK);
        changes
    }

    fn unprepared_change_set(&self) -> *mut FactsChangeSet {
        read(|changes, error| facts_change_set_create(self.partition, changes, error))
    }

    fn scan(&self, name: &str, file: &FactsFileValue) -> *mut FactsBatch {
        let pointer = read(|batch, error| facts_batch_create(self.engine, batch, error));
        let batch = as_mut(pointer);
        assert_eq!(outcome(|e| facts_batch_add(Some(batch), SCAN, e)), OK);
        let set = outcome(|error| facts_batch_set_text(Some(batch), NAME, txt(name), error));
        assert_eq!(set, OK);
        let set = outcome(|error| {
            let meta = Some(&file.file);
            facts_batch_set_file(Some(batch), FILE, file.folder, file.path, meta, error)
        });
        assert_eq!(set, OK);
        pointer
    }

    fn enter(
        &self,
        changes: *mut FactsChangeSet,
        name: &str,
        file: &FactsFileValue,
    ) -> (FactsErrorCode, String) {
        let facts = self.scan(name, file);
        let entered = outcome(|error| {
            let (changes, facts) = (Some(as_mut(changes)), Some(as_ref(facts)));
            facts_change_set_add_manual_entries(changes, facts, empty_txt(), error)
        });
        free_batch(facts);
        entered
    }

    /// Enters a scan of a page by hand and returns where its file is.
    pub(super) fn save_entry(&self, name: &str, content: &str) -> PathBuf {
        let changes = self.change_set();
        let writer = create_file(changes, "scan.png");
        let file = fill(writer, content);
        let path = full_path(&file);
        assert_eq!(self.enter(changes, name, &file), OK);
        free_writer(writer);
        save(changes);
        free_change_set(changes);
        path
    }
}

fn prepare_files(changes: *mut FactsChangeSet) -> (FactsErrorCode, String) {
    outcome(|error| facts_change_set_prepare_files(Some(as_mut(changes)), NO_CANCEL, error))
}

fn create_file(changes: *mut FactsChangeSet, name: &str) -> *mut FactsFileWriter {
    read(|writer, error| {
        facts_change_set_create_file(Some(as_mut(changes)), txt(name), writer, error)
    })
}

fn save(changes: *mut FactsChangeSet) {
    let counts = read(|counts, error| {
        facts_change_set_save(Some(as_mut(changes)), NO_CANCEL, counts, error)
    });
    assert_eq!(counts.manual_entries, 1);
}

fn file_at(data: *const FactsData, row: FactsRow) -> FactsFileValue {
    let mut present = poisoned_uninit();
    let data = Some(as_ref(data));
    let file = read_code(|file| facts_get_file(data, row, FILE, file, Some(&mut present)));
    assert!(assume_init(present));
    file
}

fn refuse_to_delete_files(engine: FactsEngine) -> (FactsErrorCode, String) {
    let mut result = poisoned_uninit();
    outcome(|error| facts_delete_unused_files(engine, NO_CANCEL, Some(&mut result), error))
}

fn delete_unused_files(engine: FactsEngine) -> *mut FactsDeletedFiles {
    read(|result, error| facts_delete_unused_files(engine, NO_CANCEL, result, error))
}

/// Frees `deleted`.
fn counts_of(deleted: *mut FactsDeletedFiles) -> FactsDeletedFileCounts {
    let counts = read_code(|counts| facts_deleted_file_counts(Some(as_ref(deleted)), counts));
    // SAFETY: the tests free every result once.
    unsafe { facts_deleted_files_free(deleted) };
    counts
}

const NOTHING_DELETED: FactsDeletedFileCounts = FactsDeletedFileCounts {
    deleted_bytes: 0,
    deleted_count: 0,
    not_deleted_count: 0,
};

/// A path that is too long fails for every user. Permissions do not stop an administrator.
#[cfg(unix)]
#[test]
fn a_cleanup_tells_what_it_could_not_delete() {
    let host = Host::with_files("not-deleted");
    let scan = host.save_entry("a", "scan");
    let folder = scan.parent().expect("exists");
    let deep = PathBuf::from_iter(vec!["long".repeat(50); 15]);
    // Only the parts of such a path can be created, and then be joined.
    let (lower, upper) = (folder.join("lower"), folder.join("upper").join(&deep));
    fs::create_dir_all(lower.join(&deep)).expect("is short enough");
    fs::create_dir_all(&upper).expect("is short enough");
    fs::rename(&lower, upper.join("lower")).expect("nobody uses it");
    fs::write(folder.join("1_a"), "unused").expect("exists");

    let deleted = delete_unused_files(host.engine);
    let result = Some(as_ref(deleted));
    let file: FactsNotDeletedFile = read_code(|file| facts_get_not_deleted_file(result, 0, file));
    assert!(Path::new(&read_text(file.full_path)).starts_with(&upper));
    assert_ne!(read_text(file.message), "");
    assert_ne!(file.os_error_code.value, 0);
    let mut none = poisoned_uninit();
    assert_eq!(
        facts_get_not_deleted_file(result, 1, Some(&mut none)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let expected = FactsDeletedFileCounts {
        deleted_bytes: 6,
        deleted_count: 1,
        not_deleted_count: 1,
    };
    assert_eq!(counts_of(deleted), expected);
    host.delete();
}

#[test]
fn files_of_a_change_set_stay_only_if_an_entry_has_them() {
    let host = Host::with_files("change-set-files");
    let changes = host.change_set();
    let used = create_file(changes, "pages/scan.png");
    let file = fill(used, "scan");
    assert_eq!(read_text(file.path), "pages/scan.png");
    assert_eq!(read_text(file.folder), "");
    assert_eq!(file.file.size, 4);
    assert_eq!(file.file.hash, hash_str("scan"));
    let again = read(|file, error| facts_file_writer_complete(Some(as_mut(used)), file, error));
    assert_eq!(again.file.index, file.file.index);
    let write = outcome(|error| facts_file_writer_write(Some(as_mut(used)), txt("x"), error));
    out_of_order(&write, "complete already");

    let unused = create_file(changes, "pages/scan.png");
    let unused_path = full_path(&fill(unused, "unused"));
    let unfinished = create_file(changes, "unfinished.png");
    let folder = unused_path.parent().and_then(Path::parent).expect("exists");
    let count = || fs::read_dir(folder).expect("exists").count();
    assert_eq!(count(), 2);
    free_writer(unfinished);
    assert_eq!(count(), 1);

    let name = outcome(|error| {
        let writer = Some(&mut MaybeUninit::uninit());
        facts_change_set_create_file(Some(as_mut(changes)), txt("a:b"), writer, error)
    });
    invalid_value(&name, "a:b");

    assert_eq!(host.enter(changes, "a", &file), OK);
    save(changes);
    let late = outcome(|error| {
        let writer = Some(&mut MaybeUninit::uninit());
        facts_change_set_create_file(Some(as_mut(changes)), txt("late"), writer, error)
    });
    assert_eq!(late.0, FactsErrorCode::FactsErrorAlreadySaved);
    let used_path = full_path(&file);
    free_writer(used);
    free_writer(unused);
    // An open change set is left alone.
    assert_eq!(counts_of(delete_unused_files(host.engine)), NOTHING_DELETED);
    assert!(unused_path.exists());
    free_change_set(changes);
    assert!(!unused_path.exists());

    let scans = first_page(host.partition, SCAN);
    let saved = file_at(scans, row_at(0));
    assert_eq!(full_path(&saved), used_path);
    assert_eq!(fs::read(&used_path).expect("exists"), b"scan");

    // A file belongs to one change set. Another one needs a copy.
    let changes = host.change_set();
    invalid_value(&host.enter(changes, "b", &saved), "copy it");
    let copy = read(|writer, error| {
        let changes = Some(as_mut(changes));
        facts_change_set_copy_file(
            changes,
            Some(&saved),
            txt("b.png"),
            NO_CANCEL,
            writer,
            error,
        )
    });
    let copied = read(|file, error| facts_file_writer_complete(Some(as_mut(copy)), file, error));
    assert_eq!(copied.file.hash, saved.file.hash);
    assert_eq!(host.enter(changes, "b", &copied), OK);
    free_writer(copy);
    free_data(scans);
    save(changes);
    free_change_set(changes);
    host.delete();
}

#[test]
fn a_change_set_must_be_prepared_for_files() {
    let host = Host::with_files("prepare-files");
    let changes = host.unprepared_change_set();
    let create = || {
        outcome(|error| {
            let writer = Some(&mut MaybeUninit::uninit());
            facts_change_set_create_file(Some(as_mut(changes)), txt("a.png"), writer, error)
        })
    };
    out_of_order(&create(), "not prepared");

    // A cancelled call changes nothing.
    let cancel = read(|cancel, error| facts_cancel_create(cancel, error));
    assert_eq!(outcome(|error| facts_cancel(cancel, error)), OK);
    let cancelled =
        outcome(|error| facts_change_set_prepare_files(Some(as_mut(changes)), cancel, error));
    assert_eq!(cancelled.0, FactsErrorCode::FactsErrorCancelled);
    assert_eq!(outcome(|error| facts_cancel_close(cancel, error)), OK);
    out_of_order(&create(), "not prepared");

    assert_eq!(prepare_files(changes), OK);
    let first = create_file(changes, "a.png");
    assert_eq!(prepare_files(changes), OK);
    let second = create_file(changes, "a.png");
    let first_path = full_path(&fill(first, "first"));
    let second_path = full_path(&fill(second, "second"));
    // Preparing it again did not give it another folder.
    assert_eq!(first_path.parent(), second_path.parent());
    free_writer(first);
    free_writer(second);
    free_change_set(changes);
    assert!(!first_path.exists());
    host.delete();
}

#[test]
fn a_job_of_a_rule_without_files_cannot_create_one() {
    let host = Host::with_files("no-job-files");
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let attempt = attempt_of(jobs, 0);
    let created = outcome(|error| {
        let writer = Some(&mut MaybeUninit::uninit());
        facts_job_create_file(chunk, attempt, txt("a.png"), writer, error)
    });
    out_of_order(&created, "no kind with a file");
    // Nothing needed the folder for files yet.
    assert!(!host.dir.join("facts.db.facts/facts-files-id").exists());
    free_jobs(jobs);
    host.delete();
}

#[test]
fn a_job_writes_and_copies_files() {
    let host = Host::with_files("job-files");
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, SCANS);
    let attempt = attempt_of(jobs, 0);
    let create = |name: &str, writer: &mut MaybeUninit<*mut FactsFileWriter>| {
        outcome(|error| facts_job_create_file(chunk, attempt, txt(name), Some(writer), error))
    };
    let mut writer = poisoned_uninit();
    assert_eq!(create("1.png", &mut writer), OK);
    let writer = assume_init(writer);
    invalid_value(&create("1.PNG", &mut poisoned_uninit()), "already");
    let file = fill(writer, "scan");

    let facts = host.scan("a", &file);
    assert_eq!(
        outcome(|error| facts_complete(chunk, attempt, Some(as_ref(facts)), error)),
        OK
    );
    free_batch(facts);
    out_of_order(&create("2.png", &mut poisoned_uninit()), "already");

    let second = attempt_of(jobs, 1);
    let copy = read(|writer, error| {
        let source = Some(&file);
        facts_job_copy_file(
            chunk,
            second,
            source,
            txt("copy.png"),
            NO_CANCEL,
            writer,
            error,
        )
    });
    let copied = read(|file, error| facts_file_writer_complete(Some(as_mut(copy)), file, error));
    let facts = host.scan("b", &copied);
    assert_eq!(
        outcome(|error| facts_complete(chunk, second, Some(as_ref(facts)), error)),
        OK
    );
    free_batch(facts);
    let copied_path = full_path(&copied);
    free_writer(copy);
    free_writer(writer);
    assert_eq!(finish(chunk).accepted, 2);
    free_jobs(jobs);

    // Jobs of an open run may still write files.
    assert_eq!(
        refuse_to_delete_files(host.engine).0,
        FactsErrorCode::FactsErrorRunAlreadyOpen
    );
    assert_eq!(outcome(|error| facts_run_finish(run, error)), OK);
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);
    let deleted = counts_of(delete_unused_files(host.engine));
    assert_eq!(deleted.not_deleted_count, 0);
    assert_eq!(fs::read(&copied_path).expect("kept"), b"scan");

    changed_and_found_files(&host, &copied_path);
    host.delete();
}

/// `path` is the file of the scan of page b, which a job wrote.
fn changed_and_found_files(host: &Host, path: &Path) {
    let by_file = read(|query, error| {
        let path = path.to_str().expect("is UTF-8");
        facts_query_facts_by_file(host.partition, txt(path), query, error)
    });
    let page = next_of(by_file);
    let data = Some(as_ref(page));
    assert_eq!(read_code(|count| facts_row_set_count(data, count)), 1);
    assert_eq!(read_code(|kind| facts_row_set_kind(data, 0, kind)), SCAN);
    assert_eq!(read_code(|count| facts_row_count(data, 0, count)), 1);
    assert_eq!(full_path(&file_at(page, row_at(0))), path);
    free_data(page);
    assert!(next_of(by_file).is_null());

    assert!(changed_files(host, FactsFileHashing::FactsHashIfSizeOrTimeChanged).is_null());
    fs::write(path, b"other").expect("exists");
    let pointer = changed_files(host, FactsFileHashing::FactsHashAlways);
    let page = Some(as_ref(pointer));
    let count = read_code(|count| facts_changed_file_page_count(page, count));
    assert_eq!(count, 1);
    let changed: FactsChangedFile = read_code(|file| facts_get_changed_file(page, 0, file));
    assert_eq!(changed.problem, FactsFileProblem::FactsFileChanged);
    assert_eq!(full_path(&changed.file), path);
    assert!(changed.has_job && changed.job.has_key);
    assert_eq!(changed.job.rule, SCANS);
    let facts = read_code(|facts| facts_changed_file_page_facts(page, facts));
    assert_eq!(name_at(facts, changed.job.key), "b");
    let mut none = poisoned_uninit::<FactsChangedFile>();
    assert_eq!(
        facts_get_changed_file(page, 1, Some(&mut none)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    free_changed_files(pointer);
}

fn free_changed_files(page: *mut FactsChangedFilePage) {
    // SAFETY: the tests free every page once.
    unsafe { facts_changed_file_page_free(page) };
}

fn next_of(query: FactsQuery) -> *mut FactsData {
    read(|data, error| facts_query_next(query, 1, NO_CANCEL, data, error))
}

fn open_changed_files(host: &Host, hashing: FactsFileHashing, count_files: bool) -> FactsQuery {
    let options = FactsChangedFilesOptions {
        hashing: MaybeUninit::new(hashing),
        count_files: MaybeUninit::new(count_files),
    };
    read(|query, error| facts_query_changed_files(host.partition, Some(&options), query, error))
}

fn next_changed_files(query: FactsQuery) -> *mut FactsChangedFilePage {
    read(|page, error| facts_query_next_changed_files(query, 1, NO_CANCEL, page, error))
}

/// How many changed files a page has, and how far the check is.
fn progress_of(page: *mut FactsChangedFilePage) -> (u32, FactsFileCheckProgress) {
    let page = Some(as_ref(page));
    (
        read_code(|count| facts_changed_file_page_count(page, count)),
        read_code(|progress| facts_changed_file_page_progress(page, progress)),
    )
}

#[test]
fn a_file_check_tells_how_far_it_is() {
    let host = Host::with_files("check-progress");
    host.save_entry("a", "first");
    fs::write(host.save_entry("b", "second"), "other").expect("exists");
    host.save_entry("c", "third");
    for count_files in [true, false] {
        let query = open_changed_files(&host, FactsFileHashing::FactsHashAlways, count_files);
        let total_count = if count_files { 3 } else { 0 };
        for (checked_count, changed) in [(1, 0), (2, 1), (3, 0)] {
            let page = next_changed_files(query);
            let expected = FactsFileCheckProgress {
                checked_count,
                total_count,
            };
            assert_eq!(progress_of(page), (changed, expected));
            free_changed_files(page);
        }
        let end = next_changed_files(query);
        if !end.is_null() {
            assert_eq!(progress_of(end).1.checked_count, 3);
            free_changed_files(end);
            assert!(next_changed_files(query).is_null());
        }
        assert_eq!(outcome(|error| facts_query_close(query, error)), OK);
    }
    host.delete();
}

/// The first page with a changed file, or NULL.
fn changed_files(host: &Host, hashing: FactsFileHashing) -> *mut FactsChangedFilePage {
    let query = open_changed_files(host, hashing, false);
    let mut page = next_changed_files(query);
    while !page.is_null() && progress_of(page).0 == 0 {
        free_changed_files(page);
        page = next_changed_files(query);
    }
    assert_eq!(outcome(|error| facts_query_close(query, error)), OK);
    page
}

#[test]
fn a_missing_files_folder_must_be_settled() {
    let mut host = Host::with_files("missing-folder");
    let scan = host.save_entry("a", "scan");
    // It is in `manual/<id>` of the folder.
    let folder = scan.ancestors().nth(3).expect("is in it").to_owned();
    assert!(folder.ends_with("facts.db.facts"), "{}", scan.display());
    let moved = host.dir.join("moved");
    assert_eq!(close(host.engine), OK);
    fs::rename(&folder, &moved).expect("nobody uses it");

    let reopen = |host: &Host| {
        open_engine(
            &host.path,
            FactsOpenMode::FactsOpenExisting,
            as_ref(host.schema),
        )
    };
    host.engine = reopen(&host);
    let expected = folder.to_str().expect("is UTF-8").to_owned();
    assert_eq!(
        need_of(host.engine),
        (FactsNeed::FactsNeedFilesFolder, expected.clone())
    );
    let refused = refuse_to_delete_files(host.engine);
    assert_eq!(
        refused,
        (FactsErrorCode::FactsErrorNeedsFilesFolder, expected)
    );
    let use_folder = |folder: &Path| {
        let folder = txt(folder.to_str().expect("is UTF-8"));
        outcome(|error| facts_use_files_folder(host.engine, folder, error))
    };
    invalid_value(&use_folder(&host.dir), "no files");
    assert_eq!(use_folder(&moved), OK);
    assert_eq!(need_of(host.engine).0, FactsNeed::FactsNeedNothing);
    out_of_order(&use_folder(&moved), "already has");
    assert_eq!(close(host.engine), OK);

    // The path is not saved.
    host.engine = reopen(&host);
    assert_eq!(need_of(host.engine).0, FactsNeed::FactsNeedFilesFolder);
    assert_eq!(
        outcome(|error| facts_create_files_folder(host.engine, error)),
        OK
    );
    assert_eq!(need_of(host.engine).0, FactsNeed::FactsNeedNothing);
    host.partition = open_only_partition(host.engine);
    let page = changed_files(&host, FactsFileHashing::FactsHashIfSizeOrTimeChanged);
    let changed = read_code(|file| facts_get_changed_file(Some(as_ref(page)), 0, file));
    assert_eq!(changed.problem, FactsFileProblem::FactsFileMissing);
    assert!(!changed.has_job && !changed.job.has_key);
    free_changed_files(page);
    assert_eq!(close(host.engine), OK);

    let options = FactsOpenOptions {
        files_folder: txt("anywhere"),
        ..open_options(":memory:")
    };
    let Err((code, _)) = try_open(Some(&options), as_ref(host.schema)) else {
        panic!("a database in memory has a files folder");
    };
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidValue);
    host.engine = reopen(&host);
    host.delete();
}
