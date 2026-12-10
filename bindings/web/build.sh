#!/bin/sh
# Build ifcnext.wasm next to ifcnext.js (needs Rust: rustup target add wasm32-unknown-unknown)
set -e
cd "$(dirname "$0")/../.."
rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
cargo build -p ifcnext-wasm --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/ifcnext_wasm.wasm bindings/web/ifcnext.wasm
# optional: smaller and faster with binaryen's wasm-opt
if command -v wasm-opt >/dev/null 2>&1; then wasm-opt -O3 bindings/web/ifcnext.wasm -o bindings/web/ifcnext.wasm; fi
ls -l bindings/web/ifcnext.wasm
