#!/usr/bin/env bash
# Runs the quick checks, for use while working. With --full it runs every check, as CI does.
# Needs the tools of `nix develop`.
set -euo pipefail
cd "$(dirname "$0")/.."

case "$*" in
  "") solution=dotnet/Quick.slnf ;;
  --full) solution=dotnet/FactsLib.slnx ;;
  *) echo "Usage: build/check.sh [--full]" >&2; exit 2 ;;
esac

header=crates/facts-ffi/include/facts.h

cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked

# To update the header: build/header.sh > crates/facts-ffi/include/facts.h
build/header.sh | diff $header -

# The build checks the C# code style too, all but the whitespace.
dotnet format whitespace . --folder --exclude target --verify-no-changes
dotnet test --solution $solution

if [ "$*" != --full ]; then
  echo "The quick checks passed. Before merging, run build/check.sh --full."
  exit
fi

# CI builds the released engine with the Rust of rust-toolchain.toml.
grep -qx "channel = \"$(rustc --version | cut -d ' ' -f 2)\"" rust-toolchain.toml ||
  { echo "rust-toolchain.toml has another Rust than the dev shell" >&2; exit 1; }

actionlint
python3 -m unittest discover -s build

for standard in c11 c17 c23; do
  cc -x c -std=$standard -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
done
c++ -x c++ -std=c++17 -Wall -Wextra -Werror -pedantic-errors -fsyntax-only $header
# The compilers above do not look into macros that nothing uses. C++ needs its own operator for flags.
uses='#include "facts.h"
FactsKindId partition_key(void);
FactsKindId partition_key(void) { return FACTS_PARTITION_KEY; }
FactsPropertyFlags flags(void);
FactsPropertyFlags flags(void) { return FACTS_PROPERTY_KEY | FACTS_PROPERTY_OPTIONAL; }'
cc -x c -std=c11 -pedantic-errors -fsyntax-only -I "$(dirname $header)" - <<< "$uses"
c++ -x c++ -std=c++17 -pedantic-errors -fsyntax-only -I "$(dirname $header)" - <<< "$uses"
clang -x c -std=c11 -ffreestanding -Wdocumentation -Werror -fsyntax-only $header

# To update the licenses: build/notices/notices.py > dotnet/Library/FactsLib/THIRD-PARTY-NOTICES.txt
build/notices/notices.py | diff dotnet/Library/FactsLib/THIRD-PARTY-NOTICES.txt -
