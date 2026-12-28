#!/usr/bin/env bash
# Build the Linux data-plane tests and run each inside its throwaway network
# namespaces (the preload test needs none). Builds as the calling user, runs the namespaces with sudo.
# Nothing outside the namespaces changes.
#   scripts/netns/run-all.sh
# Needs: python3, iproute2, nftables, sudo, a kernel with TUN, nftables and
# cgroup v2 BPF hooks (any recent distribution kernel).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."

binaries=$(cargo test --locked -p proxyfilter-engine --test redirect_netns --test route_exits \
  --test gateway_netns \
  --no-run --message-format=json |
  python3 -c '
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("reason") == "compiler-artifact" and msg.get("executable") and msg["profile"]["test"]:
        print(msg["target"]["name"], msg["executable"], sep="\t")
')

failed=()

# Process injection needs no namespace and no root: it only reaches programs it
# starts itself.
echo "== preload_hook"
cargo build --locked -p proxyfilter-hook
PROXYFILTER_HOOK_SO="${CARGO_TARGET_DIR:-$PWD/target}/debug/libproxyfilter_hook.so" \
  cargo test --locked -p proxyfilter-engine --test preload_hook -- --nocapture ||
  failed+=("preload_hook")

run() {
  local name=$1 script=$2 bin
  bin=$(awk -F'\t' -v n="$name" '$1 == n { print $2; exit }' <<<"$binaries")
  [[ -n $bin ]] || { echo "no $name test binary" >&2; exit 1; }
  echo "== $name"
  # Run every suite even after a failure, so one report shows them all.
  sudo "$here/$script" "$bin" || failed+=("$name")
}

run redirect_netns redirect-test.sh
run route_exits route-exits.sh
run gateway_netns gateway-test.sh
if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
