#!/usr/bin/env python3
"""Prints the licenses of the code inside the engine. Needs the tools of `nix develop`."""

import json
import os
from pathlib import Path
import subprocess

FOLDER = Path(__file__).parent
ENGINE = FOLDER.parent.parent / "crates/facts-ffi/Cargo.toml"
# The engine also contains Rust's standard library, whose crates are not in our Cargo.lock.
RUST = Path(os.environ["RUST_LIB_SRC"])
HEADER = """\
The engine (libfacts.so and facts.dll) contains the software below.

SQLite is in the public domain: https://sqlite.org/copyright.html
"""


def third_party_licenses(manifest, *arguments):
    """Returns pairs of a license text and the crates that have it."""
    output = subprocess.check_output(
        ["cargo", "about", "-L", "error", "generate", "--locked", "--format", "json"]
        + ["--config", FOLDER / "about.toml", "--manifest-path", manifest, *arguments]
    )
    report = json.loads(output)
    # Crates without a source are our own, or Rust's.
    crates = {
        describe(crate["package"]) for crate in report["crates"] if crate["package"]["source"]
    }
    licenses = []
    for license in report["licenses"]:
        users = {describe(user["crate"]) for user in license["used_by"]} & crates
        if users:
            if license["source_path"] is None:
                raise ValueError(f"No license file for {sorted(users)}")
            licenses.append((license["text"], users))
    missing = crates.difference(*(users for _, users in licenses))
    if missing:
        raise ValueError(f"No license for {sorted(missing)}")
    return licenses


def describe(crate):
    return f"{crate['name']} {crate['version']}: {crate['repository']}"


def main():
    rust = "https://github.com/rust-lang/rust"
    licenses = [
        ((FOLDER / "rust-LICENSE-MIT").read_text(), {f"Rust standard library: {rust}"}),
        (
            (RUST / "compiler-builtins/LICENSE.txt").read_text(),
            {"compiler-builtins: https://github.com/rust-lang/compiler-builtins"},
        ),
        *third_party_licenses(ENGINE),
        *third_party_licenses(RUST / "std/Cargo.toml", "--features", "backtrace,panic-unwind"),
    ]
    print(HEADER)
    for text, users in licenses:
        print("-" * 80, *sorted(users), "", text.strip(), "", sep="\n")


if __name__ == "__main__":
    main()
