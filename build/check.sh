#!/usr/bin/env bash
# Runs every check. Needs the tools of `nix develop`.
set -euo pipefail
cd "$(dirname "$0")/.."

header=crates/facts-ffi/include/facts.h

# CI builds the released engine with the Rust of rust-toolchain.toml.
grep -qx "channel = \"$(rustc --version | cut -d ' ' -f 2)\"" rust-toolchain.toml ||
  { echo "rust-toolchain.toml has another Rust than the dev shell" >&2; exit 1; }

actionlint
python3 -m unittest discover -s build/release/tests

cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked

# To update the header: build/header.sh > crates/facts-ffi/include/facts.h
build/header.sh | diff $header -
for standard in c11 c17 c23; do
  cc -x c -std=$standard -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
done
c++ -x c++ -std=c++17 -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
clang -x c -std=c11 -ffreestanding -Wdocumentation -Werror -fsyntax-only $header

# To update the licenses: build/notices/notices.py > src/FactsLib/THIRD-PARTY-NOTICES.txt
build/notices/notices.py | diff src/FactsLib/THIRD-PARTY-NOTICES.txt -

dotnet test --solution FactsLib.slnx
dotnet format FactsLib.slnx --verify-no-changes --severity warn
