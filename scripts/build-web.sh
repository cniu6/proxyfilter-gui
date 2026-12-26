#!/usr/bin/env bash
# Build the web console's page: the window's own interface compiled for a
# browser. Then build the program with PF_WEB_BUNDLE set to the folder printed.
#
#   scripts/build-web.sh [output-folder] [cargo-profile]
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen 0.2.130.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-"$root/target/web-bundle"}
profile=${2:-release}
target=${CARGO_TARGET_DIR:-"$root/target"}

cargo build --manifest-path "$root/Cargo.toml" --locked --profile "$profile" \
  --target wasm32-unknown-unknown -p proxyfilter-web
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  "$target/wasm32-unknown-unknown/$profile/proxyfilter_web.wasm"
gzip -9 -f -n "$out/proxyfilter_web.js" "$out/proxyfilter_web_bg.wasm"
echo "PF_WEB_BUNDLE=$out"
