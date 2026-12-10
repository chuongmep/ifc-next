#!/bin/sh
# Build ifcnext.wasm (one thread) and ifcnext-mt.wasm (threads) next to ifcnext.js.
# Needs Rust with the wasm32-unknown-unknown and wasm32-wasip1-threads targets.
set -e
cd "$(dirname "$0")/../.."
rustup target add wasm32-unknown-unknown wasm32-wasip1-threads >/dev/null 2>&1 || true
for b in "wasm32-unknown-unknown ifcnext.wasm" "wasm32-wasip1-threads ifcnext-mt.wasm"; do
  set -- $b
  cargo build -p ifcnext-wasm --target "$1" --release
  cp "target/$1/release/ifcnext_wasm.wasm" "bindings/web/$2"
  # optional: smaller and faster with binaryen's wasm-opt
  if command -v wasm-opt >/dev/null 2>&1; then wasm-opt -O3 --enable-threads --enable-bulk-memory "bindings/web/$2" -o "bindings/web/$2"; fi
  ls -l "bindings/web/$2"
done
