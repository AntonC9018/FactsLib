/* Compiles SQLite into the engine without exporting its functions, so that they cannot be mixed up
 * with those of the host's SQLite. */
#define SQLITE_CORE 1

#if defined(__GNUC__) || defined(__clang__)
#define FACTS_HIDDEN __attribute__((visibility("hidden")))
#else
#define FACTS_HIDDEN
#endif
#define SQLITE_API FACTS_HIDDEN

#include "sqlite3.c"

/* The table that SQLite passes to extensions. */
FACTS_HIDDEN const sqlite3_api_routines *facts_bundled_sqlite_api(void) { return &sqlite3Apis; }
