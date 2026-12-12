#!/bin/sh
# Assemble the live demo at site/demo/: the web viewer example plus the
# browser engine (bindings/web). The .wasm files are not in git, so this
# builds them, installing Rust first when the machine has none (as on
# Cloudflare Pages). Run from anywhere: sh site/tools/build-demo.sh
set -e
cd "$(dirname "$0")/../.."

if ! command -v cargo >/dev/null 2>&1; then
  [ -f "$HOME/.cargo/env" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
fi
sh bindings/web/build.sh

out=site/demo
rm -rf "$out"
mkdir -p "$out/web"
cp examples/web-viewer/index.html "$out/"
cp -r examples/web-viewer/samples "$out/"
cp bindings/web/*.js bindings/web/*.css bindings/web/*.wasm "$out/web/"
rm -f "$out/web/test.mjs"
cp -r bindings/web/viewer "$out/web/"
# the example imports the engine from the repository layout; here it sits in ./web/
sed -i 's|"\.\./\.\./bindings/web/|"./web/|g' "$out/index.html"
grep -q '"./web/ifcnext-viewer.js"' "$out/index.html"
echo "demo: $(find "$out" -type f | wc -l) files in $out"
