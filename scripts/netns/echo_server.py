"""TCP and UDP echo on port 7 for both IP families, for the redirect netns tests."""
import socket
import threading


def v6only(sock, family):
    # Linux binds `::` to both families by default, which then collides with
    # the separate IPv4 socket on the same port.
    if family == socket.AF_INET6:
        sock.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)


def tcp(family, addr):
    srv = socket.socket(family, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    v6only(srv, family)
    srv.bind(addr)
    srv.listen(64)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=echo_tcp, args=(conn,), daemon=True).start()


def echo_tcp(conn):
    with conn:
        while data := conn.recv(65536):
            conn.sendall(data)


def udp(family, addr):
    sock = socket.socket(family, socket.SOCK_DGRAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    v6only(sock, family)
    if family == socket.AF_INET6:
        # Echo from the exact destination address when `srv` holds multiple aliases.
        sock.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_RECVPKTINFO, 1)
    sock.bind(addr)
    while True:
        if family == socket.AF_INET6:
            data, anc, _, peer = sock.recvmsg(65536, 256)
            sock.sendmsg([data], anc, 0, peer)
        else:
            data, peer = sock.recvfrom(65536)
            sock.sendto(data, peer)


for target, family, addr in [
    (tcp, socket.AF_INET, ("0.0.0.0", 7)),
    (tcp, socket.AF_INET6, ("::", 7)),
    (udp, socket.AF_INET, ("0.0.0.0", 7)),
    (udp, socket.AF_INET6, ("::", 7)),
]:
    if family == socket.AF_INET6 and not socket.has_ipv6:
        continue
    try:
        socket.socket(family, socket.SOCK_DGRAM).close()
    except OSError:
        continue
    threading.Thread(target=target, args=(family, addr), daemon=True).start()
threading.Event().wait()
