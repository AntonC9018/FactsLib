#!/usr/bin/env bash
# Builds libfacts.so for every x64 Linux with glibc 2.28 or later, in target/portable/release.
# Needs only Docker.
set -euo pipefail
cd "$(dirname "$0")/.."

mkdir -p target/portable
docker run --rm --interactive --user "$(id -u):$(id -g)" \
  --volume "$PWD:/repository:ro" \
  --volume "$PWD/target/portable:/output" \
  --env HOME=/output/home \
  --workdir /repository \
  quay.io/pypa/manylinux_2_28_x86_64@sha256:70ef1f19865cfe172f19bc340a8937d119f29a00822803ae3f1880a6e5ae4de7 \
  bash -euo pipefail <<'CONTAINER'
mkdir -p "$HOME"
if [ ! -x "$HOME/.cargo/bin/cargo" ]; then
  curl -fsS --retry 3 --output /tmp/rustup-init \
    https://static.rust-lang.org/rustup/archive/1.29.2/x86_64-unknown-linux-gnu/rustup-init
  echo "5be191e8c70a5007074254cb74d78dbfdd25cd5a61c27de7b8e5410122ec24f4  /tmp/rustup-init" | sha256sum --check --quiet
  chmod +x /tmp/rustup-init
  /tmp/rustup-init -y --quiet --no-modify-path --default-toolchain none
fi
# Installs the version of rust-toolchain.toml.
"$HOME/.cargo/bin/cargo" build --locked --package facts-ffi --release --target-dir /output
CONTAINER
