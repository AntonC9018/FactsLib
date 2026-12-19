#!/usr/bin/env bash
# Prints the licenses of the code inside the engine. Needs the tools of `nix develop`.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fetch --locked --quiet
cargo about generate --locked --offline --fail \
  --config build/notices/about.toml \
  --manifest-path crates/facts-ffi/Cargo.toml \
  build/notices/notices.hbs
