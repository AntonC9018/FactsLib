#define SQLITE_CORE 1

#if defined(__GNUC__) || defined(__clang__)
# define SQLITE_API __attribute__((visibility("hidden")))
#endif

#include "sqlite3.c"

#if defined(__GNUC__) || defined(__clang__)
__attribute__((visibility("hidden")))
#endif
const sqlite3_api_routines *facts_bundled_sqlite_api(void) {
    return &sqlite3Apis;
}
