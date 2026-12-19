use std::env;
use std::path::PathBuf;

fn find_sqlite3_src_dir() -> PathBuf {
    if let Some(dir) = env::var_os("SQLITE3_SRC_DIR") {
        let path = PathBuf::from(dir);
        if path.join("sqlite3.c").is_file() {
            return path;
        }
        panic!("SQLITE3_SRC_DIR does not contain sqlite3.c: {}", path.display());
    }

    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))
        .expect("neither CARGO_HOME nor HOME is set");

    let reg_src = cargo_home.join("registry").join("src");
    if let Ok(registries) = std::fs::read_dir(&reg_src) {
        for reg in registries.flatten() {
            if let Ok(crates) = std::fs::read_dir(reg.path()) {
                let mut matches: Vec<PathBuf> = crates
                    .flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if name.starts_with("libsqlite3-sys-") {
                            let candidate = entry.path().join("sqlite3");
                            if candidate.join("sqlite3.c").is_file() {
                                return Some(candidate);
                            }
                        }
                        None
                    })
                    .collect();
                matches.sort();
                if let Some(found) = matches.pop() {
                    return found;
                }
            }
        }
    }

    panic!(
        "Could not locate libsqlite3-sys/sqlite3/sqlite3.c under {}. Set SQLITE3_SRC_DIR.",
        reg_src.display()
    );
}

fn main() {
    println!("cargo:rerun-if-changed=c/bundled_sqlite.c");
    println!("cargo:rerun-if-env-changed=SQLITE3_SRC_DIR");

    let sqlite_dir = find_sqlite3_src_dir();
    println!("cargo:rerun-if-changed={}", sqlite_dir.join("sqlite3.c").display());

    let mut build = cc::Build::new();
    build
        .file("c/bundled_sqlite.c")
        .include(&sqlite_dir)
        .define("SQLITE_CORE", "1")
        .define("SQLITE_DEFAULT_FOREIGN_KEYS", "1")
        .define("SQLITE_ENABLE_API_ARMOR", None)
        .define("SQLITE_ENABLE_COLUMN_METADATA", None)
        .define("SQLITE_ENABLE_FTS5", None)
        .define("SQLITE_ENABLE_LOAD_EXTENSION", "1")
        .define("SQLITE_THREADSAFE", "1")
        .define("SQLITE_USE_URI", None)
        .define("HAVE_USLEEP", "1")
        .warnings(false);

    if env::var("CARGO_CFG_WINDOWS").is_err() {
        build.flag("-fvisibility=hidden").define("HAVE_LOCALTIME_R", None);
    }

    build.compile("bundled_sqlite");
}
