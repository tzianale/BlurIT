#!/usr/bin/env bash
# Builds the WebAssembly core into extension/wasm/ and packs dist/blurit.zip.
# Needs: rustup target wasm32-unknown-unknown, wasm-bindgen-cli matching wasm/Cargo.toml.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown -p blurit-wasm
rm -rf extension/wasm
wasm-bindgen --target no-modules --no-typescript --remove-name-section --remove-producers-section --out-dir extension/wasm \
  target/wasm32-unknown-unknown/release/blurit_wasm.wasm
mkdir -p dist
rm -f dist/blurit.zip
(cd extension && zip -qr ../dist/blurit.zip . -x '*.DS_Store')
ls -l extension/wasm dist/blurit.zip
