"""Server side for tests/route_exits.rs: one TCP and one UDP server per port.

usage: python3 exit_server.py ADDRESS PORT...
       python3 exit_server.py --socks ADDRESS PORT LOG

TCP: first sends 'PEER <client ip>\\n', then echoes. UDP: replies with
'PEER <client ip>|' followed by the datagram. The client address tells the
test which interface or proxy a flow left through.

--socks is a SOCKS5 proxy (no auth, CONNECT and UDP ASSOCIATE) reachable over
both links. It logs 'R tcp|udp <target> from <client ip>', which shows the
interface an engine used to reach the proxy.
"""
import select
import socket
import sys
import threading

def recv_exact(conn, n):
    data = b""
    while len(data) < n:
        chunk = conn.recv(n - len(data))
        if not chunk:
            raise OSError("closed")
        data += chunk
    return data


def pipe(a, b):
    try:
        while data := a.recv(65536):
            b.sendall(data)
    finally:
        b.close()


def relay_udp(conn, client_ip, host, log):
    inner = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    inner.bind((host, 0))
    outer = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    port = inner.getsockname()[1]
    conn.sendall(b"\x05\x00\x00\x01" + socket.inet_aton(host) + port.to_bytes(2, "big"))
    client = None
    while True:
        ready, _, _ = select.select([conn, inner, outer], [], [])
        if conn in ready and not conn.recv(1):
            return
        if inner in ready:
            data, client = inner.recvfrom(65536)
            if len(data) > 10 and data[3] == 1:
                dst = (socket.inet_ntoa(data[4:8]), int.from_bytes(data[8:10], "big"))
                log(f"R udp {dst[0]}:{dst[1]} from {client[0]}")
                outer.sendto(data[10:], dst)
        if outer in ready:
            data, (ip, sport) = outer.recvfrom(65536)
            if client:
                head = b"\x00\x00\x00\x01" + socket.inet_aton(ip) + sport.to_bytes(2, "big")
                inner.sendto(head + data, client)


def session(conn, client_ip, host, log):
    with conn:
        recv_exact(conn, recv_exact(conn, 2)[1])
        conn.sendall(b"\x05\x00")
        _, command, _, kind = recv_exact(conn, 4)
        if kind != 1:
            return
        raw = recv_exact(conn, 6)
        target = (socket.inet_ntoa(raw[:4]), int.from_bytes(raw[4:], "big"))
        if command == 3:
            relay_udp(conn, client_ip, host, log)
            return
        log(f"R tcp {target[0]}:{target[1]} from {client_ip}")
        upstream = socket.create_connection(target)
        conn.sendall(b"\x05\x00\x00\x01" + bytes(6))
        threading.Thread(target=pipe, args=(upstream, conn), daemon=True).start()
        pipe(conn, upstream)


def socks(host, port, path):
    def log(line):
        with open(path, "a") as out:
            out.write(line + "\n")

    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((host, port))
    srv.listen(1024)
    while True:
        conn, peer = srv.accept()
        args = (conn, peer[0], host, log)
        threading.Thread(target=session, args=args, daemon=True).start()


if sys.argv[1] == "--socks":
    socks(sys.argv[2], int(sys.argv[3]), sys.argv[4])

address, ports = sys.argv[1], [int(p) for p in sys.argv[2:]]


def echo(conn, peer):
    with conn:
        conn.sendall(f"PEER {peer[0]}\n".encode())
        while data := conn.recv(65536):
            conn.sendall(data)


def tcp(port):
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", port))
    srv.listen(1024)
    while True:
        conn, peer = srv.accept()
        threading.Thread(target=echo, args=(conn, peer), daemon=True).start()


def udp(port):
    # Bound to the target address so replies leave from it.
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind((address, port))
    while True:
        data, peer = sock.recvfrom(65536)
        sock.sendto(f"PEER {peer[0]}|".encode() + data, peer)


for p in ports:
    threading.Thread(target=tcp, args=(p,), daemon=True).start()
    threading.Thread(target=udp, args=(p,), daemon=True).start()
threading.Event().wait()
