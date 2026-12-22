/* FactsLib C ABI, draft for v1. Decisions: docs/adr, mostly 0011, 0019, 0024 and 0026 to 0028.
 *
 * - What is implemented has moved to the included header, which is generated.
 * - Functions return a code (ADR 0024). On failure nothing changes, except that `error`, which must
 *   not be NULL, tells more, and that refusing an old SQLite stays for the rest of the process.
 *   The small getters and the facts_call functions return only the code.
 * - Functions block their caller. Handles may be used from any thread.
 * - Objects behind pointers belong to the caller, who frees them, before or after the engine is
 *   closed. FactsData never changes and may be read from any thread. After the engine is closed, its
 *   getters fail, but pointers they returned earlier stay valid until it is freed. The others are
 *   for one thread at a time. The engine copies what it needs from them during the call.
 * - Text is UTF-8 with a length and no terminating zero. Text from a getter lives as long as the
 *   object it came from.
 * - Kinds, rules, inputs and properties are numbered from 0 in the order they were added to the
 *   schema. The numbers are never saved.
 */
#ifndef FACTS_DRAFT_H
#define FACTS_DRAFT_H

#include "../../crates/facts-ffi/include/facts.h"

#ifdef __cplusplus
extern "C" {
#endif

#define FACTS_ALL_KINDS UINT32_MAX

/* Handles and saved ids are structs, so that mixing them up does not compile. Positions, such as
 * rows and properties, are plain integers.
 *
 * Handles: id 0 is never valid, and using a closed one is an error, not a crash. */
typedef struct { uint64_t id; } FactsRun;
typedef struct { uint64_t id; } FactsFrontier;
typedef struct { uint64_t id; } FactsChunk;

/* Ids saved in the database. Queries return them as integers. */
typedef struct { uint64_t id; } FactsRunId;
typedef struct { uint64_t id; } FactsAttemptId;

/* Objects the caller frees. */
typedef struct FactsOptions FactsOptions; /* what a frontier or jobs query returns */

/* The other visible structs. */
typedef struct { uint32_t to_run, unchanged, blocked, failed_before, up_to_date; } FactsJobCounts;
typedef struct { uint32_t accepted, rejected, failed, cancelled; } FactsChunkCounts;

/* ---- Reading facts ---- */

/* The data of a claimed chunk. Jobs are numbered from 0. */
FactsErrorCode facts_job_count(const FactsData *data, uint32_t *count);
FactsErrorCode facts_job_attempt(const FactsData *data, uint32_t job, FactsAttemptId *attempt,
                                 FactsText *folder);
/* How many facts the job reads for an input: 0 or 1 unless it is a set. */
FactsErrorCode facts_input_count(const FactsData *data, uint32_t job, uint32_t input,
                                 uint32_t *count);
FactsErrorCode facts_input_row(const FactsData *data, uint32_t job, uint32_t input, uint32_t index,
                               uint32_t *row_set, uint32_t *row);

/* ---- Passing facts or keys in ---- */

/* For facts_change_set_add_manual_entries: saving copies this file and records the copy. */
FactsErrorCode facts_batch_set_file_copy(FactsBatch *batch, uint32_t property, FactsText name,
                                         FactsText source_path, FactsError *error);

/* ---- Declarations ---- */

/* Another of the FactsPropertyFlags: queries often filter by this property. Until it is
 * implemented, the engine refuses it like any unknown flag. */
#define FACTS_PROPERTY_INDEXED 4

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

/* Planned for #76: FactsOpenOptions gets the member `uint64_t shuffle_seed` after `busy_timeout_ms`.
 * 0 gives sets in an arbitrary order, any other seed in the same order each time, for tests. */

/* For tools and hosts without a generator. */
FactsErrorCode facts_rule_id(FactsEngine engine, FactsText name, uint32_t *rule, FactsError *error);
/* The rule at a position in dependency order. */
FactsErrorCode facts_rule_count(FactsEngine engine, uint32_t *count, FactsError *error);
FactsErrorCode facts_rule_at(FactsEngine engine, uint32_t position, uint32_t *rule,
                             FactsError *error);

/* ---- Change sets: manual entries and rerun requests ---- */

FactsErrorCode facts_change_set_add_manual_entries(FactsChangeSet *changes, const FactsBatch *facts,
                                                   FactsText note, FactsError *error);
FactsErrorCode facts_change_set_withdraw_manual_entries(FactsChangeSet *changes,
                                                        const FactsBatch *keys, FactsError *error);
/* `keys` are keys of the rule's anchor, or NULL for a rule without one. */
FactsErrorCode facts_change_set_request_rerun(FactsChangeSet *changes, uint32_t rule,
                                              const FactsBatch *keys, FactsText note,
                                              FactsError *error);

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

/* Hashes a file a job wrote; `path` is relative to the attempt's folder. */
FactsErrorCode facts_attempt_file(FactsChunk chunk, FactsAttemptId attempt, FactsText path,
                                  FactsCancel cancel, FactsFile *file, FactsError *error);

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

/* ---- Queries ---- */

typedef enum {
    FACTS_JOB_STALE = 1,
    FACTS_JOB_BLOCKED = 2,
    FACTS_JOB_FAILED = 4,
    FACTS_JOB_POTENTIALLY_AFFECTED = 8,
    FACTS_JOB_UP_TO_DATE = 16
} FactsJobState;

/* For facts_query_current and every query and report below, row set 0 holds the rows and each row
 * of row set 1 describes the same row of row set 0; its properties are found by name with
 * facts_column, such as "version", "time" or "attempt". */
FactsErrorCode facts_column(const FactsData *data, uint32_t row_set, FactsText name,
                            uint32_t *property);

/* Row set 0 holds the anchors' keys; row set 1 the state, reason, what blocks it and last error. */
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
 * comes after the jobs it depends on. Each row set holds the versions of one fact kind. */
FactsErrorCode facts_lineage(FactsPartition partition, const FactsBatch *start_keys,
                             FactsCancel cancel, FactsData **graph, FactsError *error);
/* Where the fact of a start key is; `present` is 0 if it has no current version. */
FactsErrorCode facts_lineage_start(const FactsData *graph, uint32_t start_key, uint32_t *row_set,
                                   uint32_t *row, uint32_t *present);
/* `present` is 0 for an input fact or a manual entry; `is_manual` is 1 if entered by hand. */
FactsErrorCode facts_lineage_made_by(const FactsData *graph, uint32_t row_set, uint32_t row,
                                     uint32_t *job, uint32_t *present, uint32_t *is_manual);
FactsErrorCode facts_lineage_row_set_count(const FactsData *graph, uint32_t *count);
/* Names, because a later schema may have dropped the kind, rule or input. */
FactsErrorCode facts_lineage_kind(const FactsData *graph, uint32_t row_set, FactsText *kind);
FactsErrorCode facts_lineage_rule(const FactsData *graph, uint32_t job, FactsText *rule);
FactsErrorCode facts_lineage_input_count(const FactsData *graph, uint32_t job, uint32_t *count);
FactsErrorCode facts_lineage_input_name(const FactsData *graph, uint32_t job, uint32_t input,
                                        FactsText *name);

#ifdef __cplusplus
}
#endif
#endif
