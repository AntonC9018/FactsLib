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

/* Asks facts_query_drift, facts_query_manual_entries or facts_query_collisions about every kind. */
#ifdef __cplusplus
#define FACTS_ALL_KINDS (FactsKindId{UINT32_MAX})
#else
#define FACTS_ALL_KINDS ((FactsKindId){UINT32_MAX})
#endif

/* ---- Passing facts or keys in ---- */

/* For facts_change_set_add_manual_entries: saving copies this file and records the copy. */
FactsErrorCode facts_batch_set_file_copy(FactsBatch *batch, FactsPropertyId property,
                                         FactsText name, FactsText source_path, FactsError *error);

/* ---- Declarations ---- */

/* Another of the FactsPropertyFlags: queries often filter by this property. Until it is
 * implemented, the engine refuses it like any unknown flag. */
#define FACTS_PROPERTY_INDEXED 4

/* One call of a host function. It reads the arguments, then returns once. The function is pure, may
 * run on several threads at once, and must not unwind or call any other engine function. */
typedef struct FactsCall FactsCall;
FactsErrorCode facts_call_get_integer(const FactsCall *call, uint32_t argument, int64_t *value,
                                      bool *present);
FactsErrorCode facts_call_get_text(const FactsCall *call, uint32_t argument, FactsText *value,
                                   bool *present);
FactsErrorCode facts_call_get_hash(const FactsCall *call, uint32_t argument, FactsHash *value,
                                   bool *present);
FactsErrorCode facts_call_return_nothing(FactsCall *call);
FactsErrorCode facts_call_return_integer(FactsCall *call, int64_t value);
FactsErrorCode facts_call_return_text(FactsCall *call, FactsText value);
FactsErrorCode facts_call_fail(FactsCall *call, FactsText message);
typedef void (*FactsHostFunction)(void *context, FactsCall *call);

typedef struct {
    const FactsPropertyId *items;
    uint32_t count;
} FactsPropertyIds;

/* `arguments` are properties of the same kind. The host keeps `context` until the engine closes. */
typedef struct {
    FactsText name;
    FactsType type;
    uint32_t implementation_version;
    FactsPropertyIds arguments;
    FactsHostFunction function;
    void *context;
} FactsComputedDeclaration;
FactsErrorCode facts_schema_add_computed(FactsSchema *schema, FactsKindId kind,
                                         const FactsComputedDeclaration *declaration,
                                         FactsPropertyId *property, FactsError *error);

/* Two more of the FactsInputRole. Until they are implemented, the engine refuses them like any
 * unknown role. */
#define FACTS_LOOKUP 2
#define FACTS_LOOKUP_SET 3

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

/* Any change to the fact reruns the job, unless one of these two is called. */
FactsErrorCode facts_input_invalidated_when_any_of_these_change(FactsSchema *schema,
                                                                FactsInputId input,
                                                                FactsPropertyIds properties,
                                                                FactsError *error);
FactsErrorCode facts_input_invalidated_only_by_existence(FactsSchema *schema, FactsInputId input,
                                                         FactsError *error);

/* Search conditions, joined by "and". A match on a set compares with the set's key properties. */
FactsErrorCode facts_input_where_input(FactsSchema *schema, FactsInputId input,
                                       FactsPropertyId property, FactsInputId earlier_input,
                                       FactsPropertyId earlier_property, FactsError *error);
FactsErrorCode facts_input_where_integer(FactsSchema *schema, FactsInputId input,
                                         FactsPropertyId property, int64_t value,
                                         FactsError *error);
FactsErrorCode facts_input_where_text(FactsSchema *schema, FactsInputId input,
                                      FactsPropertyId property, FactsText value, FactsError *error);
FactsErrorCode facts_input_where_timestamp(FactsSchema *schema, FactsInputId input,
                                           FactsPropertyId property, FactsTimestamp value,
                                           FactsError *error);
FactsErrorCode facts_input_where_hash(FactsSchema *schema, FactsInputId input,
                                      FactsPropertyId property, const FactsHash *value,
                                      FactsError *error);
FactsErrorCode facts_input_pick(FactsSchema *schema, FactsInputId input, FactsPick pick,
                                FactsPropertyId property, FactsError *error);

FactsErrorCode facts_input_blocked_if(FactsSchema *schema, FactsInputId input,
                                      FactsBlockedIf condition, FactsError *error);
FactsErrorCode facts_input_blocking_mode(FactsSchema *schema, FactsInputId input,
                                         FactsBlockingMode mode, FactsError *error);

/* ---- Opening ---- */

/* Planned for #76: FactsOpenOptions gets the member `uint64_t shuffle_seed` after `busy_timeout_ms`.
 * 0 gives sets in an arbitrary order, any other seed in the same order each time, for tests. */

/* ---- Change sets: manual entries and rerun requests ---- */

FactsErrorCode facts_change_set_add_manual_entries(FactsChangeSet *changes, const FactsBatch *facts,
                                                   FactsText note, FactsError *error);
FactsErrorCode facts_change_set_withdraw_manual_entries(FactsChangeSet *changes,
                                                        const FactsBatch *keys, FactsError *error);
/* `keys` are keys of the rule's anchor, or NULL for a rule without one. */
FactsErrorCode facts_change_set_request_rerun(FactsChangeSet *changes, FactsRuleId rule,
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

/* ---- Files ---- */

/* Hashes a file a job wrote; `path` is relative to the attempt's folder. */
FactsErrorCode facts_attempt_file(FactsChunk chunk, FactsAttemptId attempt, FactsText path,
                                  FactsCancel cancel, FactsFile *file, FactsError *error);

typedef enum {
    FACTS_PUBLISH_CHECK_ONLY = 1,
    FACTS_PUBLISH_OVERWRITE_EDITED = 2
} FactsPublishFlags;

FactsErrorCode facts_publish(FactsPartition partition, FactsText folder, FactsKindId kind,
                             FactsPropertyId property, uint32_t flags, FactsCancel cancel,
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
                            FactsPropertyId *property);

/* Row set 0 holds the anchors' keys; row set 1 the state, reason, what blocks it and last error. */
FactsErrorCode facts_query_jobs(FactsPartition partition, FactsRuleId rule, uint32_t states,
                                const FactsOptions *options, FactsQuery *query, FactsError *error);
/* Files changed or missing on disk; checks one page of files per facts_query_next. */
FactsErrorCode facts_query_changed_files(FactsPartition partition, bool always_hash,
                                         FactsQuery *query, FactsError *error);
/* The facts whose file is at `full_path`; an unknown path gives none. */
FactsErrorCode facts_query_facts_by_file(FactsPartition partition, FactsText full_path,
                                         FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_drift(FactsPartition partition, FactsKindId kind, FactsQuery *query,
                                 FactsError *error);
FactsErrorCode facts_query_manual_entries(FactsPartition partition, FactsKindId kind,
                                          FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_collisions(FactsPartition partition, FactsKindId kind, FactsQuery *query,
                                      FactsError *error);

FactsErrorCode facts_query_runs(FactsPartition partition, FactsQuery *query, FactsError *error);
FactsErrorCode facts_query_run_attempts(FactsPartition partition, FactsRunId run_id,
                                        FactsQuery *query, FactsError *error);
/* `key` has one row, or is NULL for a rule without an anchor. */
FactsErrorCode facts_query_job_attempts(FactsPartition partition, FactsRuleId rule,
                                        const FactsBatch *key, FactsQuery *query,
                                        FactsError *error);
FactsErrorCode facts_query_attempt(FactsPartition partition, FactsAttemptId attempt,
                                   FactsQuery *query, FactsError *error);

/* ---- Lineage: everything some facts were made from, returned whole ---- */

/* Jobs and the values of facts are read as in a chunk's data. A job is here one attempt, and comes
 * after the jobs it depends on. Each row set holds the versions of one fact kind. */
FactsErrorCode facts_lineage(FactsPartition partition, const FactsBatch *start_keys,
                             FactsCancel cancel, FactsData **graph, FactsError *error);
/* Where the fact of a start key is; `present` is false if it has no current version. */
FactsErrorCode facts_lineage_start(const FactsData *graph, uint32_t start_key, FactsRow *row,
                                   bool *present);
/* `present` is false for an input fact or a manual entry. `is_manual` tells which. */
FactsErrorCode facts_lineage_made_by(const FactsData *graph, FactsRow row, uint32_t *job,
                                     bool *present, bool *is_manual);
FactsErrorCode facts_lineage_row_set_count(const FactsData *graph, uint32_t *count);
/* Names, because a later schema may have dropped the kind, rule or input. */
FactsErrorCode facts_lineage_kind(const FactsData *graph, uint32_t row_set, FactsText *kind);
FactsErrorCode facts_lineage_rule(const FactsData *graph, uint32_t job, FactsText *rule);
FactsErrorCode facts_lineage_input_count(const FactsData *graph, uint32_t job, uint32_t *count);
FactsErrorCode facts_lineage_input_name(const FactsData *graph, uint32_t job, uint32_t input,
                                        FactsText *name);
/* What a job read for an input. The input is only a number here, because the schema may not have it
 * anymore, so facts_input_count and facts_input_row refuse the data of a lineage. */
FactsErrorCode facts_lineage_input_fact_count(const FactsData *graph, uint32_t job, uint32_t input,
                                              uint32_t *count);
FactsErrorCode facts_lineage_input_row(const FactsData *graph, uint32_t job, uint32_t input,
                                       uint32_t index, FactsRow *row);

#ifdef __cplusplus
}
#endif
#endif
