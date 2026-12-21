#!/usr/bin/env bash
# Prints facts.h. Needs the tools of `nix develop`.
set -euo pipefail
cd "$(dirname "$0")/.."

# cbindgen writes every number in decimal, which hides the category in an error code and the bits of
# a mask.
cbindgen --quiet --config crates/facts-ffi/cbindgen.toml --crate facts-ffi |
  awk '
    /^  FACTS_ERROR_[A-Z0-9_]+ = [0-9]+,$/ { $0 = sprintf("  %s = 0x%08X,", $1, $3) }
    /^#define FACTS_[A-Z0-9_]+_MASK [0-9]+$/ { $0 = sprintf("%s %s 0x%X", $1, $2, $3) }
    { print }'
