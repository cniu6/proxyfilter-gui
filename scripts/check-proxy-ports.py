"""Exercise a built ProxyFilterGUI CLI with two independent loopback listeners.

Run with Python 3 and the path to the executable. Requires IPv6 loopback. No
system proxy, public service, Wi-Fi, driver or network configuration is used.
"""

import argparse
from contextlib import closing
from ipaddress import IPv6Address
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time


def local_socket(ip="127.0.0.1", *, udp=False):
    family = socket.AF_INET6 if ":" in ip else socket.AF_INET
    sock = socket.socket(family, socket.SOCK_DGRAM if udp else socket.SOCK_STREAM)
    sock.settimeout(3)
    sock.bind((ip, 0))
    if not udp:
        sock.listen(2)
    return sock


def receive(sock, count):
    data = bytearray()
    while len(data) < count:
        chunk = sock.recv(count - len(data))
        if not chunk:
            raise RuntimeError("Unexpected end of stream")
        data.extend(chunk)
    return bytes(data)


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def connect(app, address):
    deadline = time.monotonic() + 3
    while True:
        require(app.poll() is None, "Program exited before accepting a request")
        try:
            return socket.create_connection(address, timeout=2)
        except OSError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.05)


def check_tcp(app, blocked, direct):
    with local_socket() as sink:
        host = f"127.0.0.1:{sink.getsockname()[1]}"
        request = f"CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n\r\n".encode("ascii")
        for address, expected in [(blocked, b"403"), (direct, b"200")]:
            with connect(app, address) as client:
                client.sendall(request)
                header = bytearray()
                while not header.endswith(b"\r\n\r\n"):
                    require(len(header) < 4096, "Oversized CONNECT response")
                    header.extend(receive(client, 1))
                require(header.split()[1] == expected, "Wrong per-port route")
                if address == direct:
                    payload = bytes(range(256)) * 4
                    with closing(sink.accept()[0]) as peer:
                        peer.settimeout(3)
                        client.sendall(payload)
                        require(receive(peer, len(payload)) == payload, "Upload mismatch")
                        peer.sendall(payload)
                        require(receive(client, len(payload)) == payload, "Download mismatch")


def check_udp(app, direct):
    with connect(app, direct) as control, local_socket("::1", udp=True) as client, local_socket("::1", udp=True) as echo:
        control.sendall(b"\x05\x01\x00")
        require(receive(control, 2) == b"\x05\x00", "SOCKS5 negotiation failed")
        control.sendall(b"\x05\x03\x00\x04" + bytes(18))
        require(receive(control, 4) == b"\x05\x00\x00\x04", "Expected an IPv6 UDP association")
        relay = IPv6Address(receive(control, 16))
        require(relay.is_loopback, "SOCKS5 relay is outside loopback")
        relay_port = int.from_bytes(receive(control, 2), "big")
        header = b"\x00\x00\x00\x04" + IPv6Address("::1").packed + struct.pack("!H", echo.getsockname()[1])
        payload = bytes(range(32))
        client.sendto(header + payload, (str(relay), relay_port))
        body, peer = echo.recvfrom(256)
        require(body == payload and IPv6Address(peer[0]).is_loopback, "Unexpected UDP payload or source")
        echo.sendto(body, peer)
        require(client.recvfrom(256)[0] == header + payload, "UDP reply mismatch")


def configuration(port4, port6):
    return f'''schema_version = 5
active_engine = "Tun"
auto_start_listener = false
default_action = "Block"
[[proxy_ports]]
id = "rules"
name = "Local TCP"
listen_addr = "127.0.0.1:{port4}"
enabled = true
follow_rules = true
[[proxy_ports]]
id = "direct"
name = "IPv6 Direct"
listen_addr = "[::1]:{port6}"
enabled = true
follow_rules = false
'''.encode("ascii")


def check(binary):
    with tempfile.TemporaryDirectory(prefix="pf-ports-") as directory:
        args = [str(binary), "--headless", "--data-dir", directory, "--run-for", "6"]
        cfg = Path(directory, "config.toml")
        with local_socket() as first, local_socket("::1") as second:
            blocked = first.getsockname()[:2]
            direct = second.getsockname()[:2]
            original = configuration(blocked[1], direct[1])
            cfg.write_bytes(original)
        with subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as app:
            try:
                check_tcp(app, blocked, direct)
                check_udp(app, direct)
                require(app.wait(timeout=12) == 0, "Unexpected CLI exit status")
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=5)
        require(cfg.read_bytes() == original, "Read-only session changed the test configuration")
        print("PASS  IPv4 policy block, IPv6 direct CONNECT and SOCKS5 UDP, unchanged configuration")
        # Use a fresh listener. A just-closed TCP connection can still be in TIME_WAIT.
        with local_socket() as occupied:
            cfg.write_bytes(configuration(occupied.getsockname()[1], direct[1]))
            result = subprocess.run(args, timeout=12, capture_output=True, check=False)
            require(result.returncode != 0 and b"PF3089" in result.stderr + result.stdout,
                    "An occupied listener must fail with PF3089")
        print("PASS  Occupied independent port reports PF3089")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve(strict=True))
