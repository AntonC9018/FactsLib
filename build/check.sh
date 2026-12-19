#!/usr/bin/env bash
# Runs every check. Needs the tools of `nix develop`.
set -euo pipefail
cd "$(dirname "$0")/.."

ffi=crates/facts-ffi
header=$ffi/include/facts.h

cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked

# To update the header, run this without --verify.
cbindgen --quiet --config $ffi/cbindgen.toml --crate facts-ffi --output $header --verify
for standard in c11 c17 c23; do
  cc -x c -std=$standard -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
done
c++ -x c++ -std=c++17 -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
clang -x c -std=c11 -ffreestanding -Wdocumentation -Werror -fsyntax-only $header

dotnet test --solution FactsLib.slnx
dotnet format FactsLib.slnx --verify-no-changes --severity warn
