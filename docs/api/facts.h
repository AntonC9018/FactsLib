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

/* `arguments` are properties of the same kind. The host keeps `context` until the engine closes. */
typedef struct {
    FactsText name;
    FactsType type;
    FactsImplementationVersion implementation_version;
    FactsPropertyIds arguments;
    FactsHostFunction function;
    void *context;
} FactsComputedDeclaration;
FactsErrorCode facts_schema_add_computed(FactsSchema *schema, FactsKindId kind,
                                         const FactsComputedDeclaration *declaration,
                                         FactsPropertyId *property, FactsError *error);

typedef enum {
    FACTS_BLOCKING_CURRENT = 0,
    FACTS_BLOCKING_POSSIBLE = 1,
    FACTS_BLOCKING_POSSIBLE_WITH_FAILED = 2
} FactsBlockingMode;

FactsErrorCode facts_input_blocking_mode(FactsSchema *schema, FactsInputId input,
                                         FactsBlockingMode mode, FactsError *error);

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

FactsErrorCode facts_full_check(FactsEngine engine, FactsCancel cancel, FactsData **problems,
                                FactsError *error);

#ifdef __cplusplus
}
#endif
#endif
