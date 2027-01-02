//! Publishing files.

use std::sync::atomic::AtomicBool;

use facts_core::PublishLock;

use super::files::{FILE, SCAN, schema_with_files};
use super::*;
use crate::data::facts_row_set_kind;
use crate::engine::facts_partition_close;
use crate::handles::{PARTITIONS, lock};
use crate::publishing::{
    FactsEditedFiles, FactsPublishOptions, FactsPublishResult, FactsPublishStatus,
    FactsPublishedFile, facts_get_published_fact, facts_get_published_file, facts_publish,
    facts_publish_result_facts, facts_publish_result_free, facts_published_file_count,
};
use crate::schema::{facts_schema_add_output_folder, facts_schema_add_published_file};
use crate::types::FactsOutputFolderId;

const IMAGES: FactsOutputFolderId = FactsOutputFolderId { number: 0 };

fn schema_with_output() -> *mut FactsSchema {
    let pointer = schema_with_files();
    let schema = as_mut(pointer);
    let folder = read(|folder, error| {
        facts_schema_add_output_folder(Some(schema), txt("images"), folder, error)
    });
    assert_eq!(folder, IMAGES);
    let add = |schema: &mut FactsSchema, property| {
        outcome(|error| {
            facts_schema_add_published_file(Some(schema), folder, SCAN, property, error)
        })
    };
    assert_eq!(add(schema, FILE), OK);
    let (code, message) = add(schema, NAME);
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidDeclaration);
    assert!(message.contains("name"), "{message}");
    pointer
}

fn publish(
    partition: FactsPartition,
    options: Option<&FactsPublishOptions>,
) -> *mut FactsPublishResult {
    read(|result, error| facts_publish(partition, IMAGES, options, NO_CANCEL, result, error))
}

fn free_result(result: *mut FactsPublishResult) {
    // SAFETY: the tests free every result once.
    unsafe { facts_publish_result_free(result) };
}

/// Returns the only file of a result.
fn only_file(result: *const FactsPublishResult) -> FactsPublishedFile {
    let result = Some(as_ref(result));
    assert_eq!(
        read_code(|count| facts_published_file_count(result, count)),
        1
    );
    assert_eq!(
        facts_get_published_file(result, 1, Some(&mut poisoned_uninit())),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    read_code(|file| facts_get_published_file(result, 0, file))
}

/// Publishes and returns the status of the only file.
fn status_of(
    partition: FactsPartition,
    options: Option<&FactsPublishOptions>,
) -> FactsPublishStatus {
    let result = publish(partition, options);
    let status = only_file(result).status;
    free_result(result);
    status
}

#[test]
fn files_are_published_to_a_folder() {
    let host = Host::create_with("publish", schema_with_output());
    let _ = host.save_entry("a", "scan");
    let output = host.dir.join("images");
    let path = txt(output.to_str().expect("is UTF-8"));

    // This partition was opened without a path for the folder.
    let refused = outcome(|error| {
        let result = Some(&mut poisoned_uninit());
        facts_publish(host.partition, IMAGES, None, NO_CANCEL, result, error)
    });
    invalid_value(&refused, "images");

    let partition =
        read(|partition, error| open_with_outputs(host.engine, &[path], partition, error));
    let dry_run = FactsPublishOptions {
        edited_files: MaybeUninit::new(FactsEditedFiles::FactsKeepEdited),
        hashing: MaybeUninit::new(FactsFileHashing::FactsHashIfSizeOrTimeChanged),
        dry_run: MaybeUninit::new(true),
    };
    assert_eq!(
        status_of(partition, Some(&dry_run)),
        FactsPublishStatus::FactsPublishAdded
    );
    assert!(!output.exists());

    let result = publish(partition, None);
    let file = only_file(result);
    assert_eq!(read_text(file.path), "scan.png");
    assert_eq!(file.status, FactsPublishStatus::FactsPublishAdded);
    assert_eq!(flags_of(&file.freshness), 0);
    assert_eq!(file.fact_count, 1);
    assert_eq!(read_text(file.error.message), "");
    let published = Some(as_ref(result));
    let fact = read_code(|fact| facts_get_published_fact(published, 0, 0, fact));
    let facts = read_code(|data| facts_publish_result_facts(published, data));
    let facts = Some(as_ref(facts));
    assert_eq!(
        read_code(|kind| facts_row_set_kind(facts, fact.row_set, kind)),
        SCAN
    );
    let mut present = poisoned_uninit();
    let name = read_code(|name| facts_get_text(facts, fact, NAME, name, Some(&mut present)));
    assert_eq!(read_text(name), "a");
    assert_eq!(
        facts_get_published_fact(published, 0, 1, Some(&mut poisoned_uninit())),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    free_result(result);

    let image = output.join("scan.png");
    assert_eq!(fs::read(&image).expect("exists"), b"scan");
    fs::write(&image, "edited").expect("exists");
    assert_eq!(
        status_of(partition, None),
        FactsPublishStatus::FactsPublishEdited
    );
    let overwrite = FactsPublishOptions {
        edited_files: MaybeUninit::new(FactsEditedFiles::FactsOverwriteEdited),
        dry_run: MaybeUninit::new(false),
        ..dry_run
    };
    assert_eq!(
        status_of(partition, Some(&overwrite)),
        FactsPublishStatus::FactsPublishOverwritten
    );

    fs::remove_file(&image).expect("exists");
    fs::create_dir(&image).expect("nothing is there");
    let result = publish(partition, Some(&overwrite));
    let file = only_file(result);
    assert_eq!(file.status, FactsPublishStatus::FactsPublishFailed);
    assert!(read_text(file.error.message).contains("scan.png"));
    assert_eq!(file.error.os_error_code.value, 0);
    assert_eq!(close(host.engine), OK);
    assert_eq!(
        facts_published_file_count(Some(as_ref(result)), Some(&mut poisoned_uninit())),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    free_result(result);
    free_schema(host.schema);
    remove_dir_quietly(&host.dir);
}

#[test]
fn closing_the_partition_stops_a_publish() {
    let host = Host::create_with("publish-closing", schema_with_output());
    let _ = host.save_entry("a", "scan");
    let output = host.dir.join("images");
    let path = txt(output.to_str().expect("is UTF-8"));
    let partition =
        read(|partition, error| open_with_outputs(host.engine, &[path], partition, error));
    let handle = lock(&PARTITIONS)
        .expect("not poisoned")
        .get(partition.id)
        .expect("is open");
    // Like another publish to the same folder.
    let first = PublishLock::take(&handle.folders.written, &output, &AtomicBool::new(false))
        .expect("nobody has it");

    let (closed, published) = thread::scope(|scope| {
        let publishing = scope.spawn(|| {
            outcome(|error| {
                let result = Some(&mut poisoned_uninit());
                facts_publish(partition, IMAGES, None, NO_CANCEL, result, error)
            })
        });
        wait_until(|| handle.gate.is_running("facts_publish"));
        let closed = outcome(|error| facts_partition_close(partition, error));
        (
            closed,
            publishing.join().expect("publishing does not panic"),
        )
    });

    assert_eq!(closed, calls_running("facts_publish"));
    assert_eq!(published.0, FactsErrorCode::FactsErrorInvalidHandle);
    assert!(!output.exists());
    drop(first);
    drop(handle);
    host.delete();
}

#[test]
fn overlapping_folders_are_refused_when_a_partition_opens() {
    let host = Host::create_with("overlapping", schema_with_output());
    let open = |path: &Path, partition: &mut MaybeUninit<FactsPartition>| {
        let path = txt(path.to_str().expect("is UTF-8"));
        outcome(|error| open_with_outputs(host.engine, &[path], Some(partition), error))
    };
    let mut partition = poisoned_uninit();
    let images = host.dir.join("images");
    invalid_value(&open(&host.dir, &mut partition), "engine's files");
    assert_eq!(open(&images, &mut partition), OK);
    // The same partition can be open twice.
    assert_eq!(open(&images, &mut poisoned_uninit()), OK);
    invalid_value(&open(&images.join("more"), &mut partition), "overlaps");

    let file = FactsPublishOptions {
        edited_files: unknown_enum(),
        hashing: MaybeUninit::new(FactsFileHashing::FactsHashAlways),
        dry_run: MaybeUninit::new(false),
    };
    let (code, _) = outcome(|error| {
        let result = Some(&mut poisoned_uninit());
        facts_publish(
            host.partition,
            IMAGES,
            Some(&file),
            NO_CANCEL,
            result,
            error,
        )
    });
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidArgument);
    host.delete();
}
