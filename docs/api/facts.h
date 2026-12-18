/* FactsLib C ABI, draft for v1. Decisions: docs/adr, mostly 0011, 0019, 0024 and 0026 to 0028.
 *
 * Rules for every function:
 * - It returns 0 or an error code (ADR 0024). On failure it changes nothing, and `error`, unless
 *   NULL, receives details to free with facts_error_free.
 * - It blocks its caller and may be called from any thread.
 * - What the host passes in is copied before the call returns.
 * - What the engine returns as FactsData stays valid until facts_data_free, even after the chunk,
 *   query or engine it came from is closed.
 * - Text is UTF-8 with a length and no terminating zero.
 * - Kinds, rules, inputs, outputs and properties are numbered by their position in the FactsSchema
 *   that opened the engine. The numbers are never saved.
 */
#ifndef FACTS_H
#define FACTS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint32_t FactsStatus;
#define FACTS_OK 0u
#define FACTS_NONE UINT32_MAX /* no row, input, rule or kind */

/* Handles. 0 is never valid, and a closed handle is never reused. */
typedef uint64_t FactsEngine;
typedef uint64_t FactsPartition;
typedef uint64_t FactsRun;
typedef uint64_t FactsFrontier;
typedef uint64_t FactsChunk;
typedef uint64_t FactsQuery;
typedef uint64_t FactsHasher;
typedef uint64_t FactsCancel; /* 0 where a function takes one: cannot be cancelled */

typedef struct { const uint8_t *data; size_t length; } FactsText;
typedef struct { uint8_t bytes[32]; } FactsHash;

typedef struct {
    FactsStatus code;
    uint32_t reserved;
    FactsText message; /* never contains the password */
    FactsText details;
} FactsError;

/* ---- Tables: the one format for facts, keys and results, in both directions ---- */

typedef enum {
    FACTS_COLUMN_NOT_DECLARED = 0, /* the rule did not declare this property; no values */
    FACTS_COLUMN_INT64 = 1,        /* values: int64_t */
    FACTS_COLUMN_TIMESTAMP = 2,    /* values: int64_t, 100 ns ticks since 1970 UTC */
    FACTS_COLUMN_BOOL = 3,         /* values: uint8_t, 0 or 1 */
    FACTS_COLUMN_TEXT = 4,         /* values: FactsSpan into bytes */
    FACTS_COLUMN_BYTES = 5,        /* values: FactsSpan into bytes */
    FACTS_COLUMN_HASH = 6,         /* values: FactsHash */
    FACTS_COLUMN_FINGERPRINT = 7   /* values: FactsSpan; under 32 bytes the value, else its hash */
} FactsColumnType;

/* Equal texts may share their bytes, such as one PDF path for 300 pages. */
typedef struct { uint32_t start; uint32_t length; } FactsSpan;

typedef struct {
    uint32_t type;          /* FactsColumnType */
    uint32_t bytes_length;
    const uint8_t *present; /* one byte per row, 0 for a missing value; NULL when none is missing */
    const void *values;     /* one per row */
    const uint8_t *bytes;   /* what the spans point into */
} FactsColumn;

/* One column per property, in schema order. A file content property takes six columns: folder, path
 * and full path (TEXT), size (INT64), modified (TIMESTAMP), hash (HASH). Only the engine fills in
 * the full path, and it is never saved. */
typedef struct {
    uint32_t kind; /* FACTS_NONE when the rows are not facts */
    uint32_t row_count;
    uint32_t column_count;
    uint32_t reserved;
    const FactsColumn *columns;
} FactsTable;

/* Which rows each job reads for one input: rows[ranges[job].start], and so on for `length` rows.
 * A single fact has length 1, a missing one 0. Jobs that read the same fact share its row. */
typedef struct {
    uint32_t table; /* index into FactsData.tables */
    uint32_t row_index_count;
    const FactsSpan *ranges;
    const uint32_t *rows;
} FactsInputRows;

typedef struct {
    uint32_t table_count;
    uint32_t input_count; /* 0 unless the data is a chunk */
    const FactsTable *tables;
    const FactsInputRows *inputs;
} FactsData;

typedef struct {
    uint32_t type; /* FactsColumnType */
    uint32_t present;
    int64_t integer; /* INT64, TIMESTAMP and BOOL */
    FactsText text;  /* TEXT, BYTES, HASH and FINGERPRINT */
} FactsValue;

void facts_data_free(FactsData *data);
void facts_error_free(FactsError *error);

/* ---- Declarations ---- */

/* Result of a host function. Valid only during the call. Set exactly one. */
typedef struct FactsResult FactsResult;
void facts_result_none(FactsResult *result);
void facts_result_integer(FactsResult *result, int64_t value);
void facts_result_text(FactsResult *result, FactsText value); /* also bytes */
void facts_result_error(FactsResult *result, FactsText message);

/* Pure, may run on several threads at once, and must not unwind or call the engine. */
typedef void (*FactsHostFunction)(void *context, const FactsValue *arguments,
                                  uint32_t argument_count, FactsResult *result);

typedef struct {
    FactsHostFunction function; /* NULL for an ordinary property */
    void *context;              /* kept by the host until the engine is closed */
    const uint32_t *inputs;     /* properties of the same kind */
    uint32_t input_count;
    uint32_t implementation_version;
} FactsComputed;

typedef enum {
    FACTS_PROPERTY_KEY = 1,
    FACTS_PROPERTY_OPTIONAL = 2,
    FACTS_PROPERTY_INDEXED = 4
} FactsPropertyFlags;

typedef enum {
    FACTS_TYPE_INT64 = 1,
    FACTS_TYPE_TIMESTAMP = 2,
    FACTS_TYPE_BOOL = 3,
    FACTS_TYPE_TEXT = 4,
    FACTS_TYPE_BYTES = 5,
    FACTS_TYPE_FILE = 6
} FactsPropertyType;

typedef enum {
    FACTS_KEEP_VALUE = 0,       /* C# T */
    FACTS_KEEP_FINGERPRINT = 1, /* C# Fingerprint<T>: not stored readable */
    FACTS_KEEP_HASH = 2         /* C# Hash<T>: private */
} FactsKeep;

typedef struct {
    FactsText name; /* "Key.Pdf" for a field of a struct */
    uint32_t type;  /* FactsPropertyType */
    uint32_t keep;  /* FactsKeep */
    uint32_t flags; /* FactsPropertyFlags */
    uint32_t reserved;
    FactsComputed computed;
} FactsProperty;

typedef struct {
    FactsText name;
    const FactsProperty *properties;
    uint32_t property_count;
    uint32_t reserved;
} FactsKind;

typedef enum {
    FACTS_INPUT_ANCHOR = 1,
    FACTS_INPUT_LOOKUP = 2,
    FACTS_INPUT_SET = 3
} FactsInputRole;

typedef enum {
    FACTS_READS_ALL = 0,
    FACTS_READS_SOME = 1, /* only `properties` */
    FACTS_READS_EXISTENCE = 2
} FactsReads;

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

typedef enum { FACTS_PICK_NONE = 0, FACTS_PICK_GREATEST = 1, FACTS_PICK_LEAST = 2 } FactsPick;

/* property == constant, or property == the property of an earlier input. */
typedef struct {
    uint32_t property;
    uint32_t source_input; /* FACTS_NONE for the constant */
    uint32_t source_property;
    uint32_t reserved;
    FactsValue constant;
} FactsCondition;

typedef struct {
    FactsText name;
    uint32_t kind;
    uint32_t role;              /* FactsInputRole */
    uint32_t reads;             /* FactsReads */
    uint32_t property_count;
    const uint32_t *properties;
    const FactsCondition *conditions; /* joined by "and" */
    uint32_t condition_count;
    uint32_t blocked_if;        /* FactsBlockedIf */
    uint32_t blocking_mode;     /* FactsBlockingMode */
    uint32_t pick;              /* FactsPick */
    uint32_t pick_property;
    uint32_t reserved;
} FactsInput;

typedef enum { FACTS_ONE = 1, FACTS_OPTIONAL = 2, FACTS_MANY = 3 } FactsCardinality;
typedef struct { uint32_t kind; uint32_t cardinality; } FactsOutput;

typedef struct {
    FactsText name;
    uint32_t implementation_version;
    uint32_t input_count; /* without an anchor, the rule has one job per partition */
    const FactsInput *inputs;
    const FactsOutput *outputs;
    uint32_t output_count;
    uint32_t reserved;
} FactsRule;

typedef struct {
    const FactsKind *kinds;
    const FactsRule *rules;
    const FactsText *input_folders;          /* names; locations are given per partition */
    const FactsProperty *partition_key;
    uint32_t kind_count;
    uint32_t rule_count;
    uint32_t input_folder_count;
    uint32_t partition_key_count;
} FactsSchema;

/* ---- Opening ---- */

typedef enum { FACTS_OPEN_OR_CREATE = 0, FACTS_OPEN_EXISTING = 1 } FactsOpenMode;

typedef struct {
    FactsText path;
    FactsText password; /* empty for none; an error if this SQLite cannot encrypt */
    uint32_t mode;      /* FactsOpenMode */
    uint32_t busy_timeout_ms;
} FactsSqliteOptions;

/* SQLite extension entry point. A host with its own SQLite loads the engine through it before
 * facts_open_sqlite; otherwise the engine uses its bundled copy (ADR 0018). */
int sqlite3_facts_init(void *db, char **error_message, const void *api);

/* needs_migrate is set when the saved declarations differ: only facts_migrate works until then. */
FactsStatus facts_open_sqlite(const FactsSqliteOptions *options, const FactsSchema *schema,
                              FactsEngine *engine, uint32_t *needs_migrate, FactsError **error);
FactsStatus facts_close(FactsEngine engine, FactsError **error);
FactsStatus facts_migrate(FactsEngine engine, FactsError **error);
/* Table 0, one row per problem: kind or rule name, row id, code, message. */
FactsStatus facts_full_check(FactsEngine engine, FactsCancel cancel, FactsData **problems,
                             FactsError **error);

/* For tools and hosts without a generator. */
FactsStatus facts_kind_id(FactsEngine engine, FactsText name, uint32_t *kind, FactsError **error);
FactsStatus facts_property_id(FactsEngine engine, uint32_t kind, FactsText name,
                              uint32_t *property, FactsError **error);
FactsStatus facts_rule_id(FactsEngine engine, FactsText name, uint32_t *rule, FactsError **error);
/* Every rule once, in dependency order. `rules` has room for all of them. */
FactsStatus facts_rule_order(FactsEngine engine, uint32_t *rules, uint32_t capacity,
                             FactsError **error);

FactsStatus facts_cancel_create(FactsCancel *cancel, FactsError **error);
FactsStatus facts_cancel(FactsCancel cancel, FactsError **error);
FactsStatus facts_cancel_close(FactsCancel cancel, FactsError **error);

/* ---- Partitions ---- */

typedef enum {
    FACTS_PARTITION_OPEN = 0,
    FACTS_PARTITION_CREATE = 1,
    FACTS_PARTITION_OPEN_OR_CREATE = 2
} FactsPartitionMode;

/* `key` has one row. `input_folders` gives one location per folder in the schema. */
FactsStatus facts_partition_open(FactsEngine engine, const FactsTable *key, uint32_t mode,
                                 const FactsText *input_folders, uint32_t input_folder_count,
                                 FactsPartition *partition, FactsError **error);
FactsStatus facts_partition_close(FactsPartition partition, FactsError **error);

/* ---- Input facts and manual entries. Tables called `keys` hold only key columns. ---- */

typedef struct {
    uint32_t added;
    uint32_t changed;
    uint32_t retracted;
    uint32_t unchanged;
} FactsChanges;

FactsStatus facts_record(FactsPartition partition, const FactsTable *rows, FactsText note,
                         FactsChanges *changes, FactsError **error);
FactsStatus facts_retract(FactsPartition partition, const FactsTable *keys, FactsText note,
                          FactsChanges *changes, FactsError **error);
/* Every input fact of the kind: keys it omits are retracted. */
FactsStatus facts_rescan(FactsPartition partition, const FactsTable *rows, FactsText note,
                         FactsChanges *changes, FactsError **error);

/* The file to copy for a file property of an entered row. */
typedef struct { uint32_t row; uint32_t property; FactsText path; } FactsEnteredFile;

FactsStatus facts_enter(FactsPartition partition, const FactsTable *rows,
                        const FactsEnteredFile *files, uint32_t file_count, FactsText note,
                        FactsError **error);
FactsStatus facts_enter_retraction(FactsPartition partition, const FactsTable *keys,
                                   FactsText note, FactsError **error);
FactsStatus facts_withdraw(FactsPartition partition, const FactsTable *keys, FactsError **error);

FactsStatus facts_request_rerun(FactsPartition partition, uint32_t rule, const FactsTable *keys,
                                FactsText note, FactsError **error);

/* ---- Running ---- */

typedef enum { FACTS_UPSTREAM = 1, FACTS_DOWNSTREAM = 2 } FactsDirection;

typedef struct {
    const FactsTable *start; /* key tables, one per kind */
    uint32_t start_count;    /* 0 for no closure */
    uint32_t direction;      /* FactsDirection */
} FactsClosure;

typedef enum {
    FACTS_EXCLUDE_FAILED_IN_RUN = 0,
    FACTS_EXCLUDE_ALL_FAILED = 1,
    FACTS_INCLUDE_FAILED = 2
} FactsFailedJobs;

typedef struct {
    FactsClosure closure;
    uint32_t failed_jobs;     /* FactsFailedJobs */
    uint32_t blocking_mode;   /* FactsBlockingMode */
    uint32_t include_blocked;
    uint32_t reserved;
} FactsFrontierOptions;

typedef struct {
    uint32_t to_run;
    uint32_t unchanged;
    uint32_t blocked;
    uint32_t failed_before;
    uint32_t up_to_date;
} FactsJobCounts;

FactsStatus facts_run_start(FactsPartition partition, FactsRun *run, FactsError **error);
FactsStatus facts_run_finish(FactsRun run, FactsError **error);
/* Without facts_run_finish first, the run counts as cancelled. */
FactsStatus facts_run_close(FactsRun run, FactsError **error);

FactsStatus facts_frontier_open(FactsRun run, uint32_t rule, const FactsFrontierOptions *options,
                                FactsFrontier *frontier, FactsJobCounts *counts,
                                FactsError **error);
FactsStatus facts_frontier_close(FactsFrontier frontier, FactsError **error);

/* chunk is 0 when no work is left. In `data`, inputs[i] belongs to the rule's input i, and table 0
 * has one row per job: attempt id (INT64), full path of the attempt's folder (TEXT). */
FactsStatus facts_claim(FactsFrontier frontier, uint32_t max_jobs, FactsChunk *chunk,
                        FactsData **data, FactsError **error);

/* One table per output of the rule, in order. The first result recorded for a job is final. */
FactsStatus facts_complete(FactsChunk chunk, uint64_t attempt, const FactsTable *outputs,
                           uint32_t output_count, FactsError **error);
FactsStatus facts_fail(FactsChunk chunk, uint64_t attempt, FactsText message, FactsText details,
                       FactsError **error);

typedef struct {
    uint32_t accepted;
    uint32_t rejected;
    uint32_t failed;
    uint32_t cancelled;
} FactsChunkCounts;

/* Saves everything recorded. Jobs without a result are cancelled if `cancelled`, else failed. */
FactsStatus facts_chunk_finish(FactsChunk chunk, uint32_t cancelled, FactsChunkCounts *counts,
                               FactsError **error);

/* ---- Files ---- */

typedef struct {
    int64_t size;
    int64_t modified;
    FactsHash hash;
} FactsFile;

/* Hashes a file in an input folder, or reuses `previous` (may be NULL) if it looks unchanged. */
FactsStatus facts_input_file(FactsPartition partition, uint32_t input_folder, FactsText path,
                             const FactsFile *previous, uint32_t always_hash, FactsCancel cancel,
                             FactsFile *file, FactsError **error);
/* Hashes a file a job wrote; `path` is relative to the attempt's folder. */
FactsStatus facts_attempt_file(FactsChunk chunk, uint64_t attempt, FactsText path,
                               FactsCancel cancel, FactsFile *file, FactsError **error);

FactsStatus facts_hasher_create(FactsHasher *hasher, FactsError **error);
FactsStatus facts_hasher_update(FactsHasher hasher, FactsText bytes, FactsError **error);
FactsStatus facts_hasher_finish(FactsHasher hasher, FactsHash *hash, FactsError **error);
FactsStatus facts_hasher_close(FactsHasher hasher, FactsError **error);

typedef struct {
    FactsText folder;
    uint32_t kind;
    uint32_t property;
    uint32_t check_only;
    uint32_t overwrite_edited;
} FactsPublishOptions;

/* Table 0, one row per file that is not simply up to date: path, what happened, message. */
FactsStatus facts_publish(FactsPartition partition, const FactsPublishOptions *options,
                          FactsCancel cancel, FactsData **report, FactsError **error);
FactsStatus facts_delete_unused_files(FactsEngine engine, FactsCancel cancel,
                                      uint64_t *deleted_files, uint64_t *deleted_bytes,
                                      FactsError **error);

/* ---- Queries: each opens a FactsQuery, and facts_query_next returns it page by page ---- */

typedef enum { FACTS_FILTER_EQUAL = 1, FACTS_FILTER_AND = 2, FACTS_FILTER_OR = 3 } FactsFilterType;

/* An array of nodes; children come before their parent, and the last node is the root. */
typedef struct {
    uint32_t type;     /* FactsFilterType */
    uint32_t property; /* EQUAL */
    uint32_t left;     /* AND and OR: index of a node */
    uint32_t right;
    FactsValue value;  /* EQUAL */
} FactsFilter;

typedef enum {
    FACTS_JOB_STALE = 1,
    FACTS_JOB_BLOCKED = 2,
    FACTS_JOB_FAILED = 4,
    FACTS_JOB_POTENTIALLY_AFFECTED = 8,
    FACTS_JOB_UP_TO_DATE = 16
} FactsJobState;

/* data is NULL after the last page. */
FactsStatus facts_query_next(FactsQuery query, uint32_t max_rows, FactsCancel cancel,
                             FactsData **data, FactsError **error);
FactsStatus facts_query_close(FactsQuery query, FactsError **error);

/* Table 0: the facts. Table 1, row for row: version id, time, attempt id or none, manual entry. */
FactsStatus facts_query_current(FactsPartition partition, uint32_t kind, const FactsFilter *filter,
                                uint32_t filter_count, FactsQuery *query, FactsError **error);
/* Table 0: the jobs' keys. Table 1, row for row: state, reason, what blocks it, last error. */
FactsStatus facts_query_jobs(FactsPartition partition, uint32_t rule, uint32_t states,
                             const FactsFrontierOptions *options, FactsQuery *query,
                             FactsError **error);
/* Upstream closure: a table of versions per kind, then jobs, then which job read which version. */
FactsStatus facts_query_lineage(FactsPartition partition, const FactsClosure *closure,
                                FactsQuery *query, FactsError **error);
/* Files changed or missing on disk; checks one page of files per facts_query_next. */
FactsStatus facts_query_files(FactsPartition partition, uint32_t always_hash, FactsQuery *query,
                              FactsError **error);
/* For the next three, `kind` is FACTS_NONE for all kinds. */
FactsStatus facts_query_drift(FactsPartition partition, uint32_t kind, FactsQuery *query,
                              FactsError **error);
FactsStatus facts_query_manual_entries(FactsPartition partition, uint32_t kind, FactsQuery *query,
                                       FactsError **error);
FactsStatus facts_query_collisions(FactsPartition partition, uint32_t kind, FactsQuery *query,
                                   FactsError **error);

FactsStatus facts_query_runs(FactsPartition partition, FactsQuery *query, FactsError **error);
FactsStatus facts_query_run_attempts(FactsPartition partition, uint64_t run_id, FactsQuery *query,
                                     FactsError **error);
/* `key` has one row, or is NULL for a rule without an anchor. */
FactsStatus facts_query_job_attempts(FactsPartition partition, uint32_t rule,
                                     const FactsTable *key, FactsQuery *query, FactsError **error);
FactsStatus facts_query_attempt(FactsPartition partition, uint64_t attempt, FactsQuery *query,
                                FactsError **error);

#ifdef __cplusplus
}
#endif
#endif
