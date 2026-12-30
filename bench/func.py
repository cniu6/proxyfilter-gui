"""Throwaway: every split mode on a Windows runner (admin), switching live."""
import hashlib, json, os, pathlib, socket, struct, subprocess, sys, tempfile, threading, time, traceback

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from bench import state  # noqa: E402  (same route/adapter/proxy/DNS snapshot)

BIN = pathlib.Path(sys.argv[1]).resolve()
APP = str(BIN / "fix.exe")
SOCKS = ("127.0.0.1", 8765)
lines = []
DOWNLOAD = "https://github.com/cniu6/proxyfilter-gui/archive/c1335e36.zip"

def say(ok, text):
    line = f"{'PASS' if ok else 'FAIL'} {text}"
    print(line, flush=True)
    lines.append(line)

def run(args, timeout=60):
    try:
        p = subprocess.run(args, capture_output=True, text=True, timeout=timeout, encoding="utf-8", errors="replace")
    except subprocess.TimeoutExpired:
        return 124, "timeout"
    return p.returncode, (p.stdout + p.stderr).strip()

def address(host, port):
    return b"\x01" + socket.inet_aton(host) + struct.pack("!H", port)

def socks_connect(host, port, cmd=1):
    s = socket.create_connection(SOCKS, timeout=8)
    s.sendall(b"\x05\x01\x00")
    assert s.recv(2) == b"\x05\x00"
    s.sendall(bytes([5, cmd, 0]) + address(host, port))
    reply = s.recv(10)
    if reply[1] != 0:
        s.close()
        raise ConnectionRefusedError(f"socks reply {reply[1]}")
    return s, reply

def exact(s, n):
    out = b""
    while len(out) < n:
        part = s.recv(n - len(out))
        if not part:
            raise ConnectionError("closed early")
        out += part
    return out

def echo(host, mixed, timeout=8):
    s = socks_connect(host, 9000)[0] if mixed else socket.create_connection((host, 9000), timeout=timeout)
    s.settimeout(timeout)
    with s:
        msg = os.urandom(64)
        s.sendall(b"O" + msg)
        return exact(s, 64) == msg

def dns_query(ident):
    return struct.pack("!HHHHHH", ident, 0x0100, 1, 0, 0, 0) + b"\x07example\x03com\x00\x00\x01\x00\x01"

def udp(host, port, payload, mixed):
    if not mixed:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.settimeout(5)
        with s:
            s.connect((host, port))
            s.send(payload)
            return s.recv(4096)
    control, reply = socks_connect("0.0.0.0", 0, cmd=3)
    with control, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.settimeout(5)
        relay = ("127.0.0.1", struct.unpack("!H", reply[8:10])[0])
        s.sendto(b"\x00\x00\x00" + address(host, port) + payload, relay)
        return s.recv(4096)[10:]

def attempt(label, fn, expect_ok=True):
    start = time.monotonic()
    try:
        ok, note = bool(fn()), ""
    except Exception as err:
        ok, note = False, f"{type(err).__name__}: {err}"
    took = (time.monotonic() - start) * 1000
    say(ok == expect_ok, f"{label} ({took:.0f} ms{'; ' + note if note else ''})")

def fetch(mixed, out):
    args = ["curl.exe", "-sS", "-L", "--max-time", "60", "-o", str(out), "-w", "%{http_code}", DOWNLOAD]
    if mixed:
        args[1:1] = ["--proxy", "socks5h://127.0.0.1:8765"]
    code, text = run(args, timeout=90)
    if code:
        raise OSError(text[:200])
    return hashlib.sha256(out.read_bytes()).hexdigest()

def parallel(mixed, count=300):
    failed = []
    def one():
        try:
            if not echo("198.51.100.7", mixed, timeout=20):
                failed.append("mismatch")
        except Exception as err:
            failed.append(type(err).__name__)
    threads = [threading.Thread(target=one) for _ in range(count)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    if failed:
        raise AssertionError(f"{len(failed)}/{count} failed, e.g. {failed[0]}")
    return True

def checks(mode, data, reference):
    mixed = mode == "MixedInbound"
    attempt(f"{mode}: proxy rule TCP", lambda: echo("198.51.100.7", mixed))
    attempt(f"{mode}: proxy chain TCP", lambda: echo("198.51.102.7", mixed))
    attempt(f"{mode}: block rule refuses TCP", lambda: echo("198.51.101.7", mixed, timeout=5), expect_ok=False)
    attempt(f"{mode}: direct HTTPS download intact", lambda: fetch(mixed, data / "dl.bin") == reference)
    attempt(f"{mode}: proxy rule UDP", lambda: udp("198.51.100.7", 9999, b"ping", mixed) == b"ping")
    attempt(f"{mode}: DNS through a node without UDP", lambda: udp("198.51.103.53", 53, dns_query(7), mixed)[:2] == b"\x00\x07")
    if mode == "Tun":
        def refused():
            try:
                udp("198.51.103.7", 443, b"x", False)
            except ConnectionResetError:
                return True
            return False
        attempt(f"{mode}: unrelayable UDP is refused at once (ICMP)", refused)
    attempt(f"{mode}: 300 connections at once", lambda: parallel(mixed))
    if mode == "Tun":
        run(["netsh", "advfirewall", "set", "allprofiles", "state", "off"])
        time.sleep(2)
        attempt(f"{mode} firewall OFF: DNS through a node without UDP", lambda: udp("198.51.103.53", 53, dns_query(8), False)[:2] == b"\x00\x08")
        def refused_again():
            try:
                udp("198.51.103.8", 443, b"x", False)
            except ConnectionResetError:
                return True
            return False
        attempt(f"{mode} firewall OFF: unrelayable UDP refused", refused_again)
        run(["netsh", "advfirewall", "set", "allprofiles", "state", "on"])
        _, seen = run([APP, "--data-dir", str(data), "connections", "--limit", "200"])
        try:
            rows = [r for r in json.loads(seen).get("connections", []) if "198.51.103" in json.dumps(r)]
            for r in rows[:3]:
                lines.append("CONN " + json.dumps({k: r[k] for k in ("protocol", "dst_ip", "dst_port", "rule_name", "action_label", "state", "failure") if k in r}))
            lines.append(f"CONN rows for 198.51.103: {len(rows)}")
        except Exception:
            lines.append("CONN raw " + seen[:600])
        _, logs = run([APP, "--data-dir", str(data), "logs", "--limit", "400"])
        hits = [l for l in logs.split("},{") if "103." in l or "Warn" in l or "Error" in l]
        lines.extend("APPLOG " + h[-260:] for h in hits[-6:])

def status(data):
    _, out = run([APP, "--data-dir", str(data), "status"])
    return out.replace(" ", "")

def diff(label, before):
    time.sleep(4)
    after = state()
    added, gone = sorted(after - before), sorted(before - after)
    say(not added and not gone, f"{label}: left={added or 'nothing'} missing={gone or 'nothing'}")

def main():
    data = pathlib.Path(tempfile.mkdtemp())
    text = '''schema_version = 6
active_engine = "Tun"
auto_start_listener = true
auto_elevate = false
mixed_listen_addr = "127.0.0.1:8765"
tun_name = "ProxyFilter-TUN"
tun_mtu = 1500
default_action = "Direct"
'''
    for ident, port, udp_on in (("node", 18080, "true"), ("exit", 18081, "true"), ("noudp", 18080, "false")):
        text += f'''
[[proxies]]
id = "{ident}"
name = "{ident}"
protocol = "Socks5"
host = "127.0.0.1"
port = {port}
supports_udp = {udp_on}
'''
    text += '''
[[proxy_chains]]
id = "chain"
name = "chain"
hops = ["node", "exit"]
'''
    (data / "config.toml").write_text(text, encoding="utf-8")
    for n, (cidr, action) in enumerate((("198.51.100.0/24", "proxy:node"), ("198.51.101.0/24", "block"),
                                        ("198.51.102.0/24", "proxy:chain"), ("198.51.103.0/24", "proxy:noudp"))):
        code, out = run([APP, "--data-dir", str(data), "rules", "add", "--name", f"r{n}", "--cidr", cidr, "--action", action])
        if code:
            say(False, f"rules add {action}: {out[:200]}")
    reference = fetch(False, data / "ref.bin")
    before = state()
    log = open(data / "out.log", "w")
    proc = subprocess.Popen([APP, "--headless", "--data-dir", str(data)], stdout=log, stderr=log)
    try:
        time.sleep(4)
        run([APP, "--data-dir", str(data), "engine", "start"])
        time.sleep(3)
        for mode in ("Tun", "WinDivert", "MixedInbound", "Tun", "NdisFilter"):
            if '"engine":"%s"' % mode not in status(data) or '"running":true' not in status(data):
                code, out = run([APP, "--data-dir", str(data), "engine", "mode", mode], timeout=120)
                time.sleep(4)
                if code or '"running":true' not in status(data):
                    say(mode == "NdisFilter", f"switch to {mode} did not start: {out[:300]}")
                    if mode == "NdisFilter":
                        lines[-1] = "SKIP " + lines[-1][5:]
                        _, seen = run([APP, "--data-dir", str(data), "logs", "--limit", "40"])
                        hits = [h for h in seen.split("},{") if "NDIS" in h or "Ndis" in h or "PF10" in h or '"Error"' in h]
                        lines.extend("NDISLOG " + h[-400:] for h in hits[-6:])
                        lines.extend("NDISOUT " + l[-400:] for l in (data / "out.log").read_text(errors="replace").splitlines()[-200:] if "ndis" in l.lower())
                    continue
                say(True, f"switched to {mode}")
            checks(mode, data, reference)
        run([APP, "--data-dir", str(data), "engine", "stop"])
        diff("after engine stop", before)
        run([APP, "--data-dir", str(data), "engine", "start"])
        time.sleep(3)
        attempt("Tun after stop and start: proxy rule TCP", lambda: echo("198.51.100.7", False))
        proc.kill()
        time.sleep(6)
        diff("after killing the process", before)
        proc = subprocess.Popen([APP, "--headless", "--data-dir", str(data)], stdout=log, stderr=log,
                                env={**os.environ, "PF_BENCH_SMOLTCP": "1"})
        time.sleep(4)
        run([APP, "--data-dir", str(data), "engine", "mode", "Tun"])
        run([APP, "--data-dir", str(data), "engine", "start"])
        time.sleep(3)
        lines.append("--- smoltcp fallback stack ---")
        checks("Tun", data, reference)
        proc.kill()
        time.sleep(6)
        diff("smoltcp: after killing the process", before)
    finally:
        if proc.poll() is None:
            proc.kill()
        for l in (data / "out.log").read_text(errors="replace").splitlines():
            if " ERROR " in l or "panic" in l.lower():
                lines.append("LOG " + l[-200:])

server = subprocess.Popen([str(BIN / "split_server.exe")])
time.sleep(1)
try:
    main()
except Exception:
    say(False, "script: " + traceback.format_exc()[-500:])
finally:
    server.kill()
    print("::notice title=func::" + "%0A".join(l.replace("%", "%25") for l in lines), flush=True)
