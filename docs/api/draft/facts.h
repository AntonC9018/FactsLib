/* FactsLib C ABI, draft for v1. Decisions: docs/adr, mostly 0011, 0019, 0024 and 0026 to 0028.
 *
 * - What is implemented has moved to the included header, which is generated.
 * - Functions return a code (ADR 0024). On failure nothing changes, except that `error`, which must
 *   not be NULL, tells more, and that refusing an old SQLite stays for the rest of the process.
 *   The small getters and setters return only the code.
 * - Functions block their caller. Handles may be used from any thread.
 * - Objects behind pointers belong to the caller, who frees them. FactsData never changes, may be
 *   read from any thread, and stays valid until freed, even after the engine is closed. The others
 *   are for one thread at a time, and can be freed after the engine is closed. The engine copies
 *   what it needs from them during the call.
 * - Text is UTF-8 with a length and no terminating zero. Text from a getter lives as long as the
 *   object it came from.
 * - Kinds, rules, inputs and properties are numbered from 0 in the order they were added to the
 *   schema. The numbers are never saved.
 */
#ifndef FACTS_DRAFT_H
#define FACTS_DRAFT_H

#include "../../../crates/facts-ffi/include/facts.h"

#ifdef __cplusplus
extern "C" {
#endif

#define FACTS_ALL_KINDS UINT32_MAX
#define FACTS_PARTITION_KEY (UINT32_MAX - 1u) /* used as the kind of a partition key */

/* Handles and saved ids are structs, so that mixing them up does not compile. Positions, such as
 * rows and properties, are plain integers.
 *
 * Handles: id 0 is never valid, and using a closed one is an error, not a crash. */
typedef struct { uint64_t id; } FactsEngine;
typedef struct { uint64_t id; } FactsPartition;
typedef struct { uint64_t id; } FactsRun;
typedef struct { uint64_t id; } FactsFrontier;
typedef struct { uint64_t id; } FactsChunk;
typedef struct { uint64_t id; } FactsQuery;
typedef struct { uint64_t id; } FactsHasher;
typedef struct { uint64_t id; } FactsCancel; /* id 0: cannot be cancelled */

/* Ids saved in the database. Queries return them as integers. */
typedef struct { uint64_t id; } FactsRunId;
typedef struct { uint64_t id; } FactsAttemptId;

/* Objects the caller frees. */
typedef struct FactsSchema FactsSchema;   /* declarations */
typedef struct FactsBatch FactsBatch;       /* facts or keys going in */
typedef struct FactsData FactsData;       /* facts coming out */
typedef struct FactsOptions FactsOptions; /* what a frontier or jobs query returns */
typedef struct FactsFilter FactsFilter;
typedef struct FactsChangeSet FactsChangeSet;

/* The other visible structs. */
typedef struct { uint8_t bytes[32]; } FactsHash;
/* A point in time: 100 ns ticks since 1970 UTC. */
typedef struct { int64_t ticks; } FactsTimestamp;
typedef struct { int64_t size; FactsTimestamp modified_at; FactsHash hash; } FactsFile;
typedef struct { uint32_t added, changed, retracted, unchanged; } FactsChanges;
typedef struct { uint32_t to_run, unchanged, blocked, failed_before, up_to_date; } FactsJobCounts;
typedef struct { uint32_t accepted, rejected, failed, cancelled; } FactsChunkCounts;

/* ---- Reading facts ---- */

/* A row is a table and a position in it. Integers and booleans are read as integers; text and
 * bytes as text. A wrong type, number or row is an error,
 * and so is a property the rule did not declare. `present` is 0 for a missing value. */
FactsErrorCode facts_row_count(const FactsData *data, uint32_t table, uint32_t *count);
FactsErrorCode facts_get_integer(const FactsData *data, uint32_t table, uint32_t property,
                                 uint32_t row, int64_t *value, uint32_t *present);
FactsErrorCode facts_get_timestamp(const FactsData *data, uint32_t table, uint32_t property,
                                   uint32_t row, FactsTimestamp *value, uint32_t *present);
FactsErrorCode facts_get_text(const FactsData *data, uint32_t table, uint32_t property,
                              uint32_t row, FactsText *value, uint32_t *present);
FactsErrorCode facts_get_hash(const FactsData *data, uint32_t table, uint32_t property,
                              uint32_t row, FactsHash *value, uint32_t *present);
/* Under 32 bytes it is the value itself, otherwise its hash. */
FactsErrorCode facts_get_fingerprint(const FactsData *data, uint32_t table, uint32_t property,
                                     uint32_t row, FactsText *value, uint32_t *present);
/* `path` is relative to the folder, `full_path` is where the file is now. */
FactsErrorCode facts_get_file(const FactsData *data, uint32_t table, uint32_t property,
                              uint32_t row, FactsText *folder, FactsText *path,
                              FactsText *full_path, FactsFile *file, uint32_t *present);

void facts_data_free(FactsData *data);

/* The data of a claimed chunk. Jobs are numbered from 0. */
FactsErrorCode facts_job_count(const FactsData *data, uint32_t *count);
FactsErrorCode facts_job_attempt(const FactsData *data, uint32_t job, FactsAttemptId *attempt,
                                 FactsText *folder);
/* How many facts the job reads for an input: 0 or 1 unless it is a set. */
FactsErrorCode facts_input_count(const FactsData *data, uint32_t job, uint32_t input,
                                 uint32_t *count);
FactsErrorCode facts_input_row(const FactsData *data, uint32_t job, uint32_t input, uint32_t index,
                               uint32_t *table, uint32_t *row);

/* ---- Passing facts or keys in ---- */

FactsErrorCode facts_batch_create(FactsEngine engine, FactsBatch **batch, FactsError *error);
/* Starts a row. The setters copy a value into the last one, and what is not set is missing. Where a
 * function takes keys, only the key properties are set. */
FactsErrorCode facts_batch_add(FactsBatch *batch, uint32_t kind);
FactsErrorCode facts_batch_set_integer(FactsBatch *batch, uint32_t property, int64_t value);
FactsErrorCode facts_batch_set_timestamp(FactsBatch *batch, uint32_t property,
                                         FactsTimestamp value);
FactsErrorCode facts_batch_set_text(FactsBatch *batch, uint32_t property, FactsText value);
FactsErrorCode facts_batch_set_hash(FactsBatch *batch, uint32_t property, const FactsHash *value);
FactsErrorCode facts_batch_set_fingerprint(FactsBatch *batch, uint32_t property, FactsText value);
/* `folder` names an input folder, or is empty for a file the job wrote. */
FactsErrorCode facts_batch_set_file(FactsBatch *batch, uint32_t property, FactsText folder,
                                   FactsText path, const FactsFile *file);
/* For facts_change_set_add_manual_entries: saving copies this file and records the copy. */
FactsErrorCode facts_batch_set_file_copy(FactsBatch *batch, uint32_t property, FactsText name,
                                        FactsText source_path);
void facts_batch_clear(FactsBatch *batch);
void facts_batch_free(FactsBatch *batch);

/* ---- Declarations ---- */

typedef enum {
    FACTS_INTEGER = 1,
    FACTS_TIMESTAMP = 2,
    FACTS_BOOLEAN = 3,
    FACTS_TEXT = 4,
    FACTS_BYTES = 5,
    FACTS_FILE = 6
} FactsType;

typedef enum {
    FACTS_KEEP_VALUE = 0,       /* C# T */
    FACTS_KEEP_FINGERPRINT = 1, /* C# Fingerprint<T>: not stored readable */
    FACTS_KEEP_HASH = 2         /* C# Hash<T>: private */
} FactsKeep;

typedef enum {
    FACTS_PROPERTY_KEY = 1,
    FACTS_PROPERTY_OPTIONAL = 2,
    FACTS_PROPERTY_INDEXED = 4
} FactsPropertyFlags;

FactsErrorCode facts_schema_create(FactsSchema **schema, FactsError *error);
void facts_schema_free(FactsSchema *schema);

FactsErrorCode facts_schema_add_input_folder(FactsSchema *schema, FactsText name,
                                             FactsError *error);
FactsErrorCode facts_schema_add_kind(FactsSchema *schema, FactsText name, uint32_t *kind,
                                     FactsError *error);
/* A field of a struct is its own property, such as "Key.Pdf". */
FactsErrorCode facts_schema_add_property(FactsSchema *schema, uint32_t kind, FactsText name,
                                         FactsType type, FactsKeep keep, uint32_t flags,
                                         uint32_t *property, FactsError *error);

/* One call of a host function. It reads the arguments, then returns once. The function is pure, may
 * run on several threads at once, and must not unwind or call any other engine function. */
typedef struct FactsCall FactsCall;
FactsErrorCode facts_call_get_integer(const FactsCall *call, uint32_t argument, int64_t *value,
                                      uint32_t *present);
FactsErrorCode facts_call_get_text(const FactsCall *call, uint32_t argument, FactsText *value,
                                   uint32_t *present);
FactsErrorCode facts_call_get_hash(const FactsCall *call, uint32_t argument, FactsHash *value,
                                   uint32_t *present);
FactsErrorCode facts_call_return_nothing(FactsCall *call);
FactsErrorCode facts_call_return_integer(FactsCall *call, int64_t value);
FactsErrorCode facts_call_return_text(FactsCall *call, FactsText value);
FactsErrorCode facts_call_fail(FactsCall *call, FactsText message);
typedef void (*FactsHostFunction)(void *context, FactsCall *call);

/* `arguments` are properties of the same kind. The host keeps `context` until the engine closes. */
FactsErrorCode facts_schema_add_computed(FactsSchema *schema, uint32_t kind, FactsText name,
                                         FactsType type, uint32_t implementation_version,
                                         const uint32_t *arguments, uint32_t argument_count,
                                         FactsHostFunction function, void *context,
                                         uint32_t *property, FactsError *error);

typedef enum { FACTS_ANCHOR = 1, FACTS_LOOKUP = 2, FACTS_LOOKUP_SET = 3 } FactsInputRole;
typedef enum { FACTS_ONE = 1, FACTS_OPTIONAL = 2, FACTS_MANY = 3 } FactsCardinality;
typedef enum { FACTS_PICK_GREATEST = 1, FACTS_PICK_LEAST = 2 } FactsPick;

typedef enum {
    FACTS_BLOCKED_IF_MISSING = 1,
    FACTS_BLOCKED_IF_EMPTY = 2,
    FACTS_BLOCKED_IF_UNMATCHED = 4
} FactsBlockedIf;

typedef enum {
    FACTS_BLOCKING_CURRENT = 0,
    FACTS_BLOCKING_POSSIBLE = 1,
    FACTS_BLOCKING_POSSIBLE_WITH_FAILED = 2
} FactsBlockingMode;

/* A rule without an anchor has one job per partition. */
FactsErrorCode facts_schema_add_rule(FactsSchema *schema, FactsText name,
                                     uint32_t implementation_version, uint32_t *rule,
                                     FactsError *error);
FactsErrorCode facts_rule_add_output(FactsSchema *schema, uint32_t rule, uint32_t kind,
                                     FactsCardinality cardinality, FactsError *error);
FactsErrorCode facts_rule_add_input(FactsSchema *schema, uint32_t rule, FactsText name,
                                    uint32_t kind, FactsInputRole role, uint32_t *input,
                                    FactsError *error);

/* An input reads the whole fact unless one of these two is called. */
FactsErrorCode facts_input_reads_only(FactsSchema *schema, uint32_t rule, uint32_t input,
                                      const uint32_t *properties, uint32_t property_count,
                                      FactsError *error);
FactsErrorCode facts_input_reads_existence(FactsSchema *schema, uint32_t rule, uint32_t input,
                                           FactsError *error);

/* Search conditions, joined by "and". A match on a set compares with the set's key properties. */
FactsErrorCode facts_input_where_input(FactsSchema *schema, uint32_t rule, uint32_t input,
                                       uint32_t property, uint32_t earlier_input,
                                       uint32_t earlier_property, FactsError *error);
FactsErrorCode facts_input_where_integer(FactsSchema *schema, uint32_t rule, uint32_t input,
                                         uint32_t property, int64_t value, FactsError *error);
FactsErrorCode facts_input_where_text(FactsSchema *schema, uint32_t rule, uint32_t input,
                                      uint32_t property, FactsText value, FactsError *error);
FactsErrorCode facts_input_where_timestamp(FactsSchema *schema, uint32_t rule, uint32_t input,
                                           uint32_t property, FactsTimestamp value,
                                           FactsError *error);
FactsErrorCode facts_input_where_hash(FactsSchema *schema, uint32_t rule, uint32_t input,
                                      uint32_t property, const FactsHash *value, FactsError *error);
FactsErrorCode facts_input_pick(FactsSchema *schema, uint32_t rule, uint32_t input, FactsPick pick,
                                uint32_t property, FactsError *error);

FactsErrorCode facts_input_blocked_if(FactsSchema *schema, uint32_t rule, uint32_t input,
                                      FactsBlockedIf condition, FactsError *error);
FactsErrorCode facts_input_blocking_mode(FactsSchema *schema, uint32_t rule, uint32_t input,
                                         FactsBlockingMode mode, FactsError *error);

/* ---- Opening ---- */

typedef enum { FACTS_OPEN_OR_CREATE = 0, FACTS_OPEN_EXISTING = 1 } FactsOpenMode;

/* An empty password means none; one that this SQLite cannot use is an error. `needs_migrate` is set
 * when the saved declarations differ: only facts_migrate works until then. `shuffle_seed` 0 leaves
 * sets in any order; otherwise sets are shuffled the same way each time, for tests. */
FactsErrorCode facts_open(FactsText path, FactsText password, FactsOpenMode mode,
                          uint32_t busy_timeout_ms, uint64_t shuffle_seed,
                          const FactsSchema *schema, FactsEngine *engine, uint32_t *needs_migrate,
                          FactsError *error);
FactsErrorCode facts_close(FactsEngine engine, FactsError *error);
FactsErrorCode facts_migrate(FactsEngine engine, FactsError *error);

/* For tools and hosts without a generator. */
FactsErrorCode facts_kind_id(FactsEngine engine, FactsText name, uint32_t *kind, FactsError *error);
FactsErrorCode facts_property_id(FactsEngine engine, uint32_t kind, FactsText name,
                                 uint32_t *property, FactsError *error);
FactsErrorCode facts_rule_id(FactsEngine engine, FactsText name, uint32_t *rule, FactsError *error);
/* The rule at a position in dependency order. */
FactsErrorCode facts_rule_count(FactsEngine engine, uint32_t *count, FactsError *error);
FactsErrorCode facts_rule_at(FactsEngine engine, uint32_t position, uint32_t *rule,
                             FactsError *error);

FactsErrorCode facts_cancel_create(FactsCancel *cancel, FactsError *error);
FactsErrorCode facts_cancel(FactsCancel cancel, FactsError *error);
FactsErrorCode facts_cancel_close(FactsCancel cancel, FactsError *error);

/* ---- Partitions ---- */

typedef enum {
    FACTS_PARTITION_OPEN = 0,
    FACTS_PARTITION_CREATE = 1,
    FACTS_PARTITION_OPEN_OR_CREATE = 2
} FactsPartitionMode;

/* `key` has one row of FACTS_PARTITION_KEY. `folders` locates the input folders in schema order. */
FactsErrorCode facts_partition_open(FactsEngine engine, const FactsBatch *key,
                                    FactsPartitionMode mode, const FactsText *folders,
                                    uint32_t folder_count, FactsPartition *partition,
                                    FactsError *error);
FactsErrorCode facts_partition_close(FactsPartition partition, FactsError *error);

/* ---- Change sets: input facts, manual entries and rerun requests ---- */

/* The functions that add to a change set copy their arguments and only use memory. The changes
 * apply in order: of several to one fact, the last counts. `note` may be empty. */
FactsErrorCode facts_change_set_create(FactsPartition partition, FactsChangeSet **changes,
                                       FactsError *error);
FactsErrorCode facts_change_set_record(FactsChangeSet *changes, const FactsBatch *facts,
                                       FactsText note, FactsError *error);
/* For derived facts, this is a manual entry without content. */
FactsErrorCode facts_change_set_retract(FactsChangeSet *changes, const FactsBatch *keys,
                                        FactsText note, FactsError *error);
/* `facts` holds every input fact of the kind: keys it omits are retracted. */
FactsErrorCode facts_change_set_rescan(FactsChangeSet *changes, uint32_t kind,
                                       const FactsBatch *facts, FactsText note, FactsError *error);
FactsErrorCode facts_change_set_add_manual_entries(FactsChangeSet *changes, const FactsBatch *facts,
                                                   FactsText note, FactsError *error);
FactsErrorCode facts_change_set_withdraw_manual_entries(FactsChangeSet *changes,
                                                        const FactsBatch *keys, FactsError *error);
/* `keys` are keys of the rule's anchor, or NULL for a rule without one. */
FactsErrorCode facts_change_set_request_rerun(FactsChangeSet *changes, uint32_t rule,
                                              const FactsBatch *keys, FactsText note,
                                              FactsError *error);
/* Saves everything in one transaction. After a failure it can be called again; after success the
 * change set can only be freed. */
FactsErrorCode facts_change_set_save(FactsChangeSet *changes, FactsCancel cancel,
                                     FactsChanges *counts, FactsError *error);
void facts_change_set_free(FactsChangeSet *changes);

/* ---- Running ---- */

typedef enum { FACTS_UPSTREAM = 1, FACTS_DOWNSTREAM = 2 } FactsDirection;

typedef enum {
    FACTS_EXCLUDE_FAILED_IN_RUN = 0,
    FACTS_EXCLUDE_ALL_FAILED = 1,
    FACTS_INCLUDE_FAILED = 2
} FactsFailedJobs;

/* NULL options mean the defaults of ADR 0026. */
FactsErrorCode facts_options_create(FactsOptions **options, FactsError *error);
FactsErrorCode facts_options_set_closure(FactsOptions *options, const FactsBatch *start_keys,
                                         FactsDirection direction);
FactsErrorCode facts_options_set_failed_jobs(FactsOptions *options, FactsFailedJobs failed_jobs);
FactsErrorCode facts_options_set_blocking_mode(FactsOptions *options, FactsBlockingMode mode);
FactsErrorCode facts_options_include_blocked(FactsOptions *options);
void facts_options_free(FactsOptions *options);

FactsErrorCode facts_run_start(FactsPartition partition, FactsRun *run, FactsError *error);
FactsErrorCode facts_run_finish(FactsRun run, FactsError *error);
/* Without facts_run_finish first, the run counts as cancelled. */
FactsErrorCode facts_run_close(FactsRun run, FactsError *error);

FactsErrorCode facts_frontier_open(FactsRun run, uint32_t rule, const FactsOptions *options,
                                   FactsFrontier *frontier, FactsJobCounts *counts,
                                   FactsError *error);
/* `chunk` is 0 and `data` NULL when no work is left. */
FactsErrorCode facts_frontier_claim(FactsFrontier frontier, uint32_t max_jobs, FactsChunk *chunk,
                                    FactsData **data, FactsError *error);
FactsErrorCode facts_frontier_close(FactsFrontier frontier, FactsError *error);

/* A job's whole result: facts of any of the rule's output kinds. The first result or failure
 * recorded for a job is final. */
FactsErrorCode facts_complete(FactsChunk chunk, FactsAttemptId attempt, const FactsBatch *facts,
                              FactsError *error);
FactsErrorCode facts_fail(FactsChunk chunk, FactsAttemptId attempt, FactsText message,
                          FactsText details, FactsError *error);
/* Saves everything recorded. Jobs without a result are cancelled if `cancelled`, else failed. */
FactsErrorCode facts_chunk_finish(FactsChunk chunk, uint32_t cancelled, FactsChunkCounts *counts,
                                  FactsError *error);

/* ---- Files ---- */

/* Hashes a file in an input folder, or reuses the saved hash if the file looks unchanged. */
FactsErrorCode facts_input_file(FactsPartition partition, FactsText folder, FactsText path,
                                uint32_t always_hash, FactsCancel cancel, FactsFile *file,
                                FactsError *error);
/* Hashes a file a job wrote; `path` is relative to the attempt's folder. */
FactsErrorCode facts_attempt_file(FactsChunk chunk, FactsAttemptId attempt, FactsText path,
                                  FactsCancel cancel, FactsFile *file, FactsError *error);

FactsErrorCode facts_hash(FactsText bytes, FactsHash *hash);
/* For large content, in parts. */
FactsErrorCode facts_hasher_create(FactsHasher *hasher, FactsError *error);
FactsErrorCode facts_hasher_update(FactsHasher hasher, FactsText bytes, FactsError *error);
FactsErrorCode facts_hasher_finish(FactsHasher hasher, FactsHash *hash, FactsError *error);
FactsErrorCode facts_hasher_close(FactsHasher hasher, FactsError *error);

typedef enum {
    FACTS_PUBLISH_CHECK_ONLY = 1,
    FACTS_PUBLISH_OVERWRITE_EDITED = 2
} FactsPublishFlags;

FactsErrorCode facts_publish(FactsPartition partition, FactsText folder, uint32_t kind,
                             uint32_t property, uint32_t flags, FactsCancel cancel,
                             FactsData **report, FactsError *error);
FactsErrorCode facts_delete_unused_files(FactsEngine engine, FactsCancel cancel,
                                         uint64_t *deleted_files, uint64_t *deleted_bytes,
                                         FactsError *error);
FactsErrorCode facts_full_check(FactsEngine engine, FactsCancel cancel, FactsData **problems,
                                FactsError *error);

/* ---- Queries: each opens a FactsQuery, and facts_query_next returns it page by page ---- */

/* `data` is NULL after the last page. */
FactsErrorCode facts_query_next(FactsQuery query, uint32_t max_rows, FactsCancel cancel,
                                FactsData **data, FactsError *error);
FactsErrorCode facts_query_close(FactsQuery query, FactsError *error);

/* Built in postfix order: facts_filter_and and facts_filter_or join the last two conditions. A file
 * is compared by its hash. */
FactsErrorCode facts_filter_create(FactsEngine engine, uint32_t kind, FactsFilter **filter,
                                   FactsError *error);
FactsErrorCode facts_filter_integer(FactsFilter *filter, uint32_t property, int64_t value);
FactsErrorCode facts_filter_timestamp(FactsFilter *filter, uint32_t property, FactsTimestamp value);
FactsErrorCode facts_filter_text(FactsFilter *filter, uint32_t property, FactsText value);
FactsErrorCode facts_filter_hash(FactsFilter *filter, uint32_t property, const FactsHash *value);
/* Under 32 bytes `value` is the value itself, otherwise its hash. */
FactsErrorCode facts_filter_fingerprint(FactsFilter *filter, uint32_t property, FactsText value);
FactsErrorCode facts_filter_missing(FactsFilter *filter, uint32_t property);
FactsErrorCode facts_filter_and(FactsFilter *filter);
FactsErrorCode facts_filter_or(FactsFilter *filter);
void facts_filter_free(FactsFilter *filter);

typedef enum {
    FACTS_JOB_STALE = 1,
    FACTS_JOB_BLOCKED = 2,
    FACTS_JOB_FAILED = 4,
    FACTS_JOB_POTENTIALLY_AFFECTED = 8,
    FACTS_JOB_UP_TO_DATE = 16
} FactsJobState;

/* Table 0 holds the facts. Each row of table 1 describes the same row of table 0, and its
 * properties are found by name with facts_column, such as "version", "time" or "attempt". The same
 * goes for every query and report below. `filter` may be NULL. */
FactsErrorCode facts_query_current(FactsPartition partition, uint32_t kind,
                                   const FactsFilter *filter, FactsQuery *query, FactsError *error);
FactsErrorCode facts_column(const FactsData *data, uint32_t table, FactsText name,
                            uint32_t *property);

/* Table 0 holds the anchors' keys; table 1 the state, reason, what blocks it and last error. */
FactsErrorCode facts_query_jobs(FactsPartition partition, uint32_t rule, uint32_t states,
                                const FactsOptions *options, FactsQuery *query, FactsError *error);
/* Files changed or missing on disk; checks one page of files per facts_query_next. */
FactsErrorCode facts_query_changed_files(FactsPartition partition, uint32_t always_hash,
                                         FactsQuery *query, FactsError *error);
/* The facts whose file is at `full_path`; an unknown path gives none. */
FactsErrorCode facts_query_facts_by_file(FactsPartition partition, FactsText full_path,
                                         FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_drift(FactsPartition partition, uint32_t kind, FactsQuery *query,
                                 FactsError *error);
FactsErrorCode facts_query_manual_entries(FactsPartition partition, uint32_t kind,
                                          FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_collisions(FactsPartition partition, uint32_t kind, FactsQuery *query,
                                      FactsError *error);

FactsErrorCode facts_query_runs(FactsPartition partition, FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_run_attempts(FactsPartition partition, FactsRunId run_id,
                                        FactsQuery *query, FactsError *error);
/* `key` has one row, or is NULL for a rule without an anchor. */
FactsErrorCode facts_query_job_attempts(FactsPartition partition, uint32_t rule,
                                        const FactsBatch *key, FactsQuery *query,
                                        FactsError *error);
FactsErrorCode facts_query_attempt(FactsPartition partition, FactsAttemptId attempt,
                                   FactsQuery *query, FactsError *error);

/* ---- Lineage: everything some facts were made from, returned whole ---- */

/* Jobs, what they read and the facts are read as in a chunk's data. A job is here one attempt, and
 * comes after the jobs it depends on. Each table holds the versions of one fact kind. */
FactsErrorCode facts_lineage(FactsPartition partition, const FactsBatch *start_keys,
                             FactsCancel cancel, FactsData **graph, FactsError *error);
/* Where the fact of a start key is; `present` is 0 if it has no current version. */
FactsErrorCode facts_lineage_start(const FactsData *graph, uint32_t start_key, uint32_t *table,
                                   uint32_t *row, uint32_t *present);
/* `present` is 0 for an input fact or a manual entry; `is_manual` is 1 if entered by hand. */
FactsErrorCode facts_lineage_made_by(const FactsData *graph, uint32_t table, uint32_t row,
                                     uint32_t *job, uint32_t *present, uint32_t *is_manual);
FactsErrorCode facts_lineage_table_count(const FactsData *graph, uint32_t *count);
/* Names, because a later schema may have dropped the kind, rule or input. */
FactsErrorCode facts_lineage_kind(const FactsData *graph, uint32_t table, FactsText *kind);
FactsErrorCode facts_lineage_rule(const FactsData *graph, uint32_t job, FactsText *rule);
FactsErrorCode facts_lineage_input_count(const FactsData *graph, uint32_t job, uint32_t *count);
FactsErrorCode facts_lineage_input_name(const FactsData *graph, uint32_t job, uint32_t input,
                                        FactsText *name);

#ifdef __cplusplus
}
#endif
#endif
