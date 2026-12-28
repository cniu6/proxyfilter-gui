#!/usr/bin/env bash
# Run the gateway mode's end-to-end test: a device namespace, a gateway
# namespace holding the engine and a server namespace, joined by two veth
# pairs. Nothing outside the namespaces changes.
#   sudo scripts/netns/gateway-test.sh <test-binary>
# Device 192.168.77.2 and .3 (fd77::2) -> gateway 192.168.77.1 / 203.0.113.1
# -> server 203.0.113.5 (fd99::5). The gateway does not forward and the server
# has no route back to the device, so only the relay can connect them.
set -euo pipefail
bin=${1:?test binary}
cli=pf-cli-$$
gw=pf-gw-$$
srv=pf-gwsrv-$$
here=$(cd "$(dirname "$0")" && pwd)

cleanup() {
  [[ -n ${echo_pid:-} ]] && kill "$echo_pid" 2>/dev/null || true
  for ns in "$cli" "$gw" "$srv"; do ip netns del "$ns" 2>/dev/null || true; done
}
trap cleanup EXIT

for ns in "$cli" "$gw" "$srv"; do ip netns add "$ns"; ip -n "$ns" link set lo up; done
ip link add veth-c netns "$cli" type veth peer name veth-gc netns "$gw"
ip link add veth-gs netns "$gw" type veth peer name veth-s netns "$srv"
ip -n "$cli" addr add 192.168.77.2/24 dev veth-c
ip -n "$cli" addr add 192.168.77.3/24 dev veth-c
ip -n "$gw" addr add 192.168.77.1/24 dev veth-gc
ip -n "$gw" addr add 203.0.113.1/24 dev veth-gs
ip -n "$srv" addr add 203.0.113.5/24 dev veth-s
v6=0
if ip -n "$cli" -6 addr add fd77::2/64 dev veth-c nodad 2>/dev/null \
   && ip -n "$gw" -6 addr add fd77::1/64 dev veth-gc nodad 2>/dev/null \
   && ip -n "$gw" -6 addr add fd99::1/64 dev veth-gs nodad 2>/dev/null \
   && ip -n "$srv" -6 addr add fd99::5/64 dev veth-s nodad 2>/dev/null; then
  v6=1
fi
ip -n "$cli" link set veth-c up
ip -n "$gw" link set veth-gc up
ip -n "$gw" link set veth-gs up
ip -n "$srv" link set veth-s up
ip -n "$cli" route add default via 192.168.77.1
[[ $v6 == 1 ]] && ip -n "$cli" -6 route add default via fd77::1
# Also the gateway's way to the addresses that only the fake proxy answers for.
ip -n "$gw" route add default via 203.0.113.5
ip netns exec "$gw" sh -c 'echo 0 > /proc/sys/net/ipv4/ip_forward'
[[ $v6 == 1 ]] && ip netns exec "$gw" sh -c 'echo 0 > /proc/sys/net/ipv6/conf/all/forwarding'

ip netns exec "$srv" python3 "$here/echo_server.py" &
echo_pid=$!
sleep 0.5

PROXYFILTER_GATEWAY_DEVICE="/run/netns/$cli" PROXYFILTER_NETNS_V6=$v6 \
  nsenter --net="/run/netns/$gw" "$bin" --ignored --nocapture --test-threads=1
