#!/usr/bin/env bash
# Run tests/route_exits.rs inside throwaway network namespaces. Nothing outside
# the namespaces changes.
#   sudo scripts/netns/route-exits.sh <route_exits test binary> [test filter]
#
# App namespace: veth-a 203.0.113.1 (default route) and veth-b 198.51.100.1
# (a second default route with a higher metric, the "other NIC"). Server
# namespace: the target 100.64.0.5 on its loopback, reached over either link,
# so the address it sees tells which interface a flow used.
set -euo pipefail
bin=${1:?test binary}
filter=${2:-}
app=pf-xa-$$
srv=pf-xs-$$
here=$(cd "$(dirname "$0")" && pwd)

cleanup() {
  [[ -n ${server_pid:-} ]] && kill "$server_pid" 2>/dev/null || true
  [[ -n ${proxy_pid:-} ]] && kill "$proxy_pid" 2>/dev/null || true
  rm -f "${remote_log:-}"
  ip netns del "$app" 2>/dev/null || true
  ip netns del "$srv" 2>/dev/null || true
}
trap cleanup EXIT

ip netns add "$app"
ip netns add "$srv"
ip link add veth-a netns "$app" type veth peer name veth-s netns "$srv"
ip link add veth-b netns "$app" type veth peer name veth-s2 netns "$srv"
for ns in "$app" "$srv"; do ip -n "$ns" link set lo up; done
ip -n "$app" addr add 203.0.113.1/24 dev veth-a
ip -n "$app" addr add 198.51.100.1/24 dev veth-b
ip -n "$srv" addr add 203.0.113.5/24 dev veth-s
ip -n "$srv" addr add 198.51.100.5/24 dev veth-s2
ip -n "$srv" addr add 100.64.0.5/32 dev lo
for link in veth-a veth-b; do ip -n "$app" link set "$link" up; done
for link in veth-s veth-s2; do ip -n "$srv" link set "$link" up; done
ip -n "$app" route add default via 203.0.113.5 metric 100
ip -n "$app" route add default via 198.51.100.5 dev veth-b metric 200
ip netns exec "$srv" sysctl -qw net.ipv4.conf.all.rp_filter=0

# A SOCKS5 proxy off the machine, so the NIC used to reach it can be told apart.
ip -n "$srv" addr add 100.64.0.6/32 dev lo
remote_log=$(mktemp)

ip netns exec "$srv" python3 "$here/exit_server.py" 100.64.0.5 7 7001 7002 7003 7004 7005 7006 \
  7007 7008 7009 7010 7011 7012 &
server_pid=$!
ip netns exec "$srv" python3 "$here/exit_server.py" --socks 100.64.0.6 18003 "$remote_log" &
proxy_pid=$!
sleep 0.5

# nsenter keeps the host's /sys (and its cgroup v2 mount); `ip netns exec` would not.
extra=()
[[ -n $filter ]] && extra+=("$filter")
PROXYFILTER_NETNS=1 PROXYFILTER_REMOTE_LOG=$remote_log nsenter --net="/run/netns/$app" "$bin" --ignored --nocapture --test-threads=1 "${extra[@]}"
