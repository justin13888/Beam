#!/bin/sh
# Build beam-demux as the WebAssembly module beam-web loads (ADR-0025), and put
# it where beam-web imports it from. `mise run demux:wasm` and
# beam-web/Containerfile both run this, so the image ships the module the tests
# drive. Needs a Rust toolchain with the wasm32-unknown-unknown target.
#
# The library type is named here and not in Cargo.toml, where it would apply to
# every target beam-client-core is built for as well.
set -eu
cd "$(dirname "$0")/.."
cargo rustc --quiet --locked --package beam-demux --lib --crate-type cdylib \
    --target wasm32-unknown-unknown --profile wasm
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm/beam_demux.wasm" \
    beam-web/src/lib/matroska/beam_demux.wasm
