//! Keeps the library in the process once it is loaded, since its choice of SQLite must outlive an
//! extension load that fails, after which SQLite unloads the extension.

use std::env::{VarError, var};

fn main() -> Result<(), VarError> {
    println!("cargo::rerun-if-changed=build.rs");
    match var("CARGO_CFG_TARGET_OS")?.as_str() {
        "linux" => println!("cargo::rustc-link-arg-cdylib=-Wl,-z,nodelete"),
        // `src/windows.rs` does it.
        "windows" => {}
        other => println!("cargo::error=The engine does not support {other}"),
    }
    Ok(())
}
