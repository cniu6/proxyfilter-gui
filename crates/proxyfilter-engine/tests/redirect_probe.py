"""One app-side probe for tests/redirect_netns.rs: echo over TCP or UDP.

usage: <interpreter> redirect_probe.py tcp|udp|sockname HOST PORT [SOURCE]
       <interpreter> redirect_probe.py udp_multi PORT HOST1 [HOST2 ...]
Exit 0 on a correct echo, 3 on a wrong reply, 1 on any error. `sockname`
prints the local address a connected UDP socket was given.
"""
import socket
import sys

kind = sys.argv[1]
if kind == "udp_multi":
    port = int(sys.argv[2])
    hosts = sys.argv[3:]
    try:
        s = socket.socket(socket.AF_INET6, socket.SOCK_DGRAM)
        s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        s.settimeout(2)
        for i, h in enumerate(hosts):
            payload = f"m{i}".encode()
            s.sendto(payload, (h, port))
            data, peer = s.recvfrom(64)
            if data != payload or peer[0] != h or peer[1] != port:
                sys.exit(3)
        sys.exit(0)
    except OSError:
        sys.exit(1)

host, port = sys.argv[2], int(sys.argv[3])
family = socket.AF_INET6 if ":" in host else socket.AF_INET
try:
    if kind == "tcp":
        s = socket.socket(family, socket.SOCK_STREAM)
        if family == socket.AF_INET6:
            s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        s.settimeout(3)
        if len(sys.argv) > 4:
            s.bind((sys.argv[4], 0))
        s.connect((host, port))
        s.sendall(b"ping")
        got = b""
        while len(got) < 4:
            chunk = s.recv(4 - len(got))
            if not chunk:
                break
            got += chunk
        sys.exit(0 if got == b"ping" else 3)
    if kind == "udp":
        s = socket.socket(family, socket.SOCK_DGRAM)
        if family == socket.AF_INET6:
            s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        s.settimeout(1)
        if len(sys.argv) > 4:
            s.bind((sys.argv[4], 0))
        for _ in range(3):
            s.sendto(b"dgram", (host, port))
            try:
                data, peer = s.recvfrom(64)
            except socket.timeout:
                continue
            # The reply must appear to come from the address the app sent to.
            ok = data == b"dgram" and peer[0] == host and peer[1] == port
            sys.exit(0 if ok else 3)
        sys.exit(1)
    if kind == "sockname":
        s = socket.socket(family, socket.SOCK_DGRAM)
        s.connect((host, port))
        print(s.getsockname()[0])
        sys.exit(0)
except OSError:
    sys.exit(1)
sys.exit(2)
