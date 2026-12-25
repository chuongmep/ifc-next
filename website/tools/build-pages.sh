#!/bin/sh
# Cloudflare Pages build of the docs site (build command: sh website/tools/build-pages.sh,
# output directory: website/dist, root directory: the repository root).
# The browser engine behind <View3D> (bindings/web/ifcnext.wasm) is not in git, so this builds it
# first, installing Rust when the machine has none (as on Cloudflare Pages), then the site.
set -e
cd "$(dirname "$0")/../.."

if ! command -v cargo >/dev/null 2>&1; then
  [ -f "$HOME/.cargo/env" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
fi
sh bindings/web/build.sh

cd website
command -v bun >/dev/null 2>&1 || { curl -fsSL https://bun.sh/install | bash; export PATH="$HOME/.bun/bin:$PATH"; }
bun install --frozen-lockfile
bun tools/copy-engine.mjs --strict
bunx --bun astro build
echo "site: $(find dist -name '*.html' | wc -l) pages in website/dist"
