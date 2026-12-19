#!/usr/bin/env bash
# Run a redirect engine's end-to-end test inside two throwaway network
# namespaces joined by a veth pair. Nothing outside the namespaces changes.
#   sudo scripts/netns/redirect-test.sh <test-binary> [test filter]
# The app side is 203.0.113.1 / fd99::1, the echo server 203.0.113.5 / fd99::5.
# IPv6 is skipped on kernels built without it.
set -euo pipefail
bin=${1:?test binary}
filter=${2:-}
app=pf-app-$$
srv=pf-srv-$$
here=$(cd "$(dirname "$0")" && pwd)

cleanup() {
  [[ -n ${echo_pid:-} ]] && kill "$echo_pid" 2>/dev/null || true
  ip netns del "$app" 2>/dev/null || true
  ip netns del "$srv" 2>/dev/null || true
}
trap cleanup EXIT

ip netns add "$app"
ip netns add "$srv"
ip link add veth-a netns "$app" type veth peer name veth-s netns "$srv"
for ns in "$app" "$srv"; do ip -n "$ns" link set lo up; done
ip -n "$app" addr add 203.0.113.1/24 dev veth-a
ip -n "$srv" addr add 203.0.113.5/24 dev veth-s
v6=0
if ip -n "$app" -6 addr add fd99::1/64 dev veth-a nodad 2>/dev/null \
   && ip -n "$srv" -6 addr add fd99::5/64 dev veth-s nodad 2>/dev/null; then
  for h in 6 7 8 9 10; do
    ip -n "$srv" -6 addr add "fd99::$h/64" dev veth-s nodad 2>/dev/null || true
  done
  v6=1
fi
ip -n "$app" link set veth-a up
ip -n "$srv" link set veth-s up
ip -n "$app" route add default via 203.0.113.5
[[ $v6 == 1 ]] && ip -n "$app" -6 route add default via fd99::5

ip netns exec "$srv" python3 "$here/echo_server.py" &
echo_pid=$!
sleep 0.5

# nsenter keeps the host's /sys (and its cgroup v2 mount); `ip netns exec` would not.
extra=()
[[ -n $filter ]] && extra+=("$filter")
PROXYFILTER_NETNS=1 PROXYFILTER_NETNS_V6=$v6 nsenter --net="/run/netns/$app" "$bin" --ignored --nocapture --test-threads=1 "${extra[@]}"
