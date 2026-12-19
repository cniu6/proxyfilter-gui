"""Server side for tests/route_exits.rs: one TCP and one UDP server per port.

usage: python3 exit_server.py ADDRESS PORT...

TCP: first sends 'PEER <client ip>\\n', then echoes. UDP: replies with
'PEER <client ip>|' followed by the datagram. The client address tells the
test which interface or proxy a flow left through.
"""
import socket
import sys
import threading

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
