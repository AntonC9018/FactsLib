//! Compiles the bundled SQLite.

const SOURCE: &str = "c/bundled_sqlite.c";
const SQLITE: &str = "../../vendor/sqlite";

fn main() {
    println!("cargo::rerun-if-changed={SOURCE}");
    println!("cargo::rerun-if-changed={SQLITE}");
    cc::Build::new()
        .file(SOURCE)
        .include(SQLITE)
        .define("SQLITE_DQS", "0")
        .define("SQLITE_THREADSAFE", "1")
        .warnings(false)
        .compile("facts_bundled_sqlite");
}
