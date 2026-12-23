"""App-side probe for tests/route_exits.rs.

usage: <interpreter> exit_probe.py tcp|http:NAME|udp HOST PORT [SOCKS_HOST SOCKS_PORT]

http:NAME speaks first, with a request for the site NAME.

Connects (directly, or through a SOCKS5 server for the Mixed engine), reads
the address the server saw us come from and checks an echo. Prints that
address and exits 0 on success, 1 on any error, 3 on a wrong echo.
"""
import socket
import struct
import sys

kind, host, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
socks = (sys.argv[4], int(sys.argv[5])) if len(sys.argv) > 5 else None


def recv_line(sock):
    data = b""
    while not data.endswith(b"\n"):
        chunk = sock.recv(1)
        if not chunk:
            raise OSError("closed")
        data += chunk
    return data.decode().strip()


def socks_hello(sock):
    sock.sendall(b"\x05\x01\x00")
    if sock.recv(2) != b"\x05\x00":
        raise OSError("socks auth")


def socks_reply(sock):
    head = sock.recv(4)
    if len(head) < 4 or head[1] != 0:
        raise OSError("socks refused")
    size = {1: 4, 4: 16}.get(head[3])
    if head[3] == 3:
        size = sock.recv(1)[0]
    return sock.recv(size + 2)


def tcp():
    if socks:
        sock = socket.create_connection(socks, 3)
        sock.settimeout(3)
        socks_hello(sock)
        sock.sendall(b"\x05\x01\x00\x01" + socket.inet_aton(host) + struct.pack(">H", port))
        socks_reply(sock)
    else:
        sock = socket.create_connection((host, port), 3)
        sock.settimeout(3)
    ping = b"ping"
    if kind.startswith("http:"):
        ping = f"GET / HTTP/1.1\r\nHost: {kind[5:]}\r\n\r\n".encode()
        sock.sendall(ping)
    peer = recv_line(sock).split()[1]
    if ping == b"ping":
        sock.sendall(ping)
    got = b""
    while len(got) < len(ping):
        chunk = sock.recv(len(ping) - len(got))
        if not chunk:
            break
        got += chunk
    if got != ping:
        sys.exit(3)
    print(peer)


def udp():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(1)
    if socks:
        ctl = socket.create_connection(socks, 3)
        ctl.settimeout(3)
        socks_hello(ctl)
        ctl.sendall(b"\x05\x03\x00\x01\x00\x00\x00\x00\x00\x00")
        bound = socks_reply(ctl)
        relay = (socks[0], struct.unpack(">H", bound[-2:])[0])
        header = b"\x00\x00\x00\x01" + socket.inet_aton(host) + struct.pack(">H", port)
        target, strip = relay, 10
    else:
        header, target, strip = b"", (host, port), 0
    for _ in range(3):
        sock.sendto(header + b"dgram", target)
        try:
            data, sender = sock.recvfrom(65536)
        except socket.timeout:
            continue
        data = data[strip:]
        if not data.endswith(b"dgram") or (not socks and sender != (host, port)):
            sys.exit(3)
        print(data.split(b"|")[0].split()[1].decode())
        return
    sys.exit(1)


try:
    udp() if kind == "udp" else tcp()
except OSError:
    sys.exit(1)
