"""Throwaway: compare split routing on a Windows runner (admin)."""
import os, statistics, subprocess, sys, tempfile, time, pathlib, traceback

BIN = pathlib.Path(sys.argv[1]).resolve()      # holds base.exe fix.exe mihomo.exe split_*.exe
TARGET = "198.51.100.7:9000"
results, checks, stats = [], [], []

def run(args, timeout=60, check=False):
    try:
        p = subprocess.run(args, capture_output=True, text=True, timeout=timeout,
                           encoding="utf-8", errors="replace")
    except subprocess.TimeoutExpired:
        return 124, "timeout"
    return p.returncode, (p.stdout + p.stderr).strip()

def ps(script):
    return run(["powershell", "-NoProfile", "-Command", script])[1]

def cpu_ms(pid):
    try:
        return float(ps(f"(Get-Process -Id {pid}).TotalProcessorTime.TotalMilliseconds"))
    except ValueError:
        return -1.0

def state():
    """Routes, adapters and proxy settings that a capture engine could leave behind."""
    out = ps("Get-NetRoute -AddressFamily IPv4 | ForEach-Object { 'route ' + $_.DestinationPrefix + ' ' + $_.NextHop + ' ' + $_.InterfaceAlias };"
             "Get-NetAdapter -IncludeHidden | ForEach-Object { 'adapter ' + $_.Name };"
             "$k = Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings';"
             "'proxy ' + $k.ProxyEnable + ' ' + $k.ProxyServer;"
             "Get-DnsClientServerAddress -AddressFamily IPv4 | ForEach-Object { 'dns ' + $_.InterfaceAlias + ' ' + ($_.ServerAddresses -join ',') }")
    return set(l.strip() for l in out.splitlines() if l.strip())

def diff(label, before):
    after = state()
    added, gone = sorted(after - before), sorted(before - after)
    code, out = run(["curl.exe", "-sS", "-o", "NUL", "-w", "%{http_code} %{time_total}s",
                     "--max-time", "15", "https://api.github.com/zen"])
    checks.append(f"{label}: left={added or 'nothing'} missing={gone or 'nothing'} internet={out}")

def config(mode, chain=False, mtu=1500, ring=None, schema=6):
    text = f'''schema_version = {schema}
active_engine = "{mode}"
auto_start_listener = true
auto_elevate = false
mixed_listen_addr = "127.0.0.1:8765"
tun_name = "ProxyFilter-TUN"
tun_mtu = {mtu}
default_action = "Direct"
'''
    if ring:
        text += f'''
[advanced_protection]
max_concurrent_flows = 8192

[advanced_protection.tun_buffer]
profile = "Custom"
ring_buffer_kb = {ring}
adaptive_min_kb = 4
adaptive_max_kb = 256
'''
    for ident, port in (("node", 18080), ("exit", 18081)):
        text += f'''
[[proxies]]
id = "{ident}"
name = "{ident}"
protocol = "Socks5"
host = "127.0.0.1"
port = {port}
supports_udp = true
'''
    if chain:
        text += '''
[[proxy_chains]]
id = "chain"
name = "chain"
hops = ["node", "exit"]
'''
    return text

def retransmits():
    for line in run(["netstat", "-s", "-p", "tcp"])[1].splitlines():
        if "Retransmitted" in line:
            return int(line.split("=")[1])
    return 0

def load(label, mode_arg, pid):
    before, again = cpu_ms(pid) if pid else 0, retransmits()
    code, out = run([str(BIN / "split_load.exe"), mode_arg, TARGET], timeout=200)
    used = (cpu_ms(pid) - before) / 1000 if pid else 0
    good = [l for l in out.splitlines() if l.startswith("conn50=")]
    shown = good[-1] if good else f"exit={code} {out[-700:]}"
    line = f"{label:22} {shown} cpu_s={used:.1f} retrans={retransmits() - again}"
    print(line, flush=True)
    results.append(line)

def ours(label, exe, mode, cleanup=None, env=None, **kw):
    data = pathlib.Path(tempfile.mkdtemp())
    (data / "config.toml").write_text(config(mode, **kw), encoding="utf-8")
    app = str(BIN / exe)
    action = "proxy:chain" if kw.get("chain") else "proxy:node"
    code, out = run([app, "--data-dir", str(data), "rules", "add", "--name", "bench",
                     "--cidr", "198.51.100.0/24", "--action", action])
    if code:
        results.append(f"{label}: rules add failed: {out[:300]}")
        return
    before = state()
    log = open(data / "out.log", "w")
    proc = subprocess.Popen([app, "--headless", "--data-dir", str(data)], stdout=log, stderr=log,
                            env={**os.environ, **(env or {})})
    try:
        time.sleep(4)
        for _ in range(3):
            code, out = run([app, "--data-dir", str(data), "engine", "start"])
            if not code:
                break
            time.sleep(5)
        time.sleep(3)
        _, status = run([app, "--data-dir", str(data), "status"])
        if code or '"running":true' not in status.replace(" ", ""):
            _, logs = run([app, "--data-dir", str(data), "logs", "--limit", "20"])
            results.append(f"{label}: engine did not start: {out[:300]} | {status[:300]} | {logs[-900:]}")
            return
        if mode == "Tun":
            _, links = run(["netsh", "interface", "ipv4", "show", "subinterfaces"])
            _, peek = run([app, "--data-dir", str(data), "logs", "--limit", "30"])
            saved = [l for l in (data / "config.toml").read_text(errors="replace").splitlines() if l.startswith(("tun_mtu", "schema_version"))]
            stack_kind = [l.strip()[-90:] for l in peek.splitlines() if "System Stack" in l or "smoltcp" in l][:2]
            checks.append(f"{label}: saved={saved} adapter={[l.split()[0] for l in links.splitlines() if 'ProxyFilter' in l]} stack={stack_kind}")
        load(label, "socks=127.0.0.1:8765" if mode == "MixedInbound" else "direct", proc.pid)
        stages = {}
        for l in (data / "out.log").read_text(errors="replace").splitlines():
            if "PFMIX " in l:
                key, _, value = l.split("PFMIX ", 1)[1].partition("=")
                stages.setdefault(key, []).append(int(value.split()[0]))
        pf = [l for l in (data / "out.log").read_text(errors="replace").splitlines() if "PFSTAT" in l]
        if pf:
            stats.append(f"{label}: " + pf[-1][pf[-1].index("PFSTAT"):][:200])
        if stages:
            stats.append(f"{label}: " + " ".join(
                f"{k} median={statistics.median(v):g} max={max(v)} n={len(v)}" for k, v in stages.items()))
        if cleanup == "stop":
            run([app, "--data-dir", str(data), "engine", "stop"])
            time.sleep(3)
            diff(f"{label} after stop", before)
        if cleanup == "kill":
            proc.kill()
            time.sleep(8)
            diff(f"{label} after kill", before)
    finally:
        if proc.poll() is None:
            run([app, "--data-dir", str(data), "engine", "stop"], timeout=30)
            proc.kill()
        time.sleep(3)

def mihomo(label, tun, chain=False, stack="mixed", find="strict"):
    data = pathlib.Path(tempfile.mkdtemp())
    exit_node = "exit" if chain else "node"
    (data / "config.yaml").write_text(f'''mixed-port: 7890
mode: rule
log-level: warning
find-process-mode: {find}
ipv6: false
tun:
  enable: {str(tun).lower()}
  stack: {stack}
  auto-route: true
  auto-detect-interface: true
proxies:
  - {{name: node, type: socks5, server: 127.0.0.1, port: 18080, udp: true}}
  - {{name: exit, type: socks5, server: 127.0.0.1, port: 18081, udp: true, dialer-proxy: node}}
rules:
  - IP-CIDR,198.51.100.0/24,{exit_node},no-resolve
  - MATCH,DIRECT
''', encoding="utf-8")
    log = open(data / "out.log", "w")
    proc = subprocess.Popen([str(BIN / "mihomo.exe"), "-d", str(data), "-f", str(data / "config.yaml")],
                            stdout=log, stderr=log)
    try:
        time.sleep(10)
        load(label, "direct" if tun else "socks=127.0.0.1:7890", proc.pid)
    finally:
        proc.kill()
        time.sleep(5)

if __name__ == "__main__":
    server = subprocess.Popen([str(BIN / "split_server.exe")])
    time.sleep(1)
    MB4 = str(4 * 1024 * 1024)
    def table():
        rows = run(["netstat", "-an", "-p", "tcp"])[1].splitlines()
        checks.append(f"tcp table rows before step: {len(rows)}")

    os.environ["SPLIT_UPLOADS"] = "1"
    def tun(name, **env):
        return (name, lambda: ours(name, "fix.exe", "Tun", env=env))
    def paced(name, step):
        def run_paced():
            os.environ["SPLIT_PACED"] = "1"
            try:
                step()
            finally:
                del os.environ["SPLIT_PACED"]
        return (name, run_paced)
    variants = [
        tun("ours 50us", PF_LINGER="50"),
        tun("ours 200us", PF_LINGER="200"),
        tun("ours 500us", PF_LINGER="500"),
        tun("ours sleep", PF_LINGER="0"),
        ("mihomo tun", lambda: mihomo("mihomo tun", True)),
        paced("paced 200us", lambda: ours("paced 200us", "fix.exe", "Tun", env={"PF_LINGER": "200"})),
        paced("paced sleep", lambda: ours("paced sleep", "fix.exe", "Tun", env={"PF_LINGER": "0"})),
        paced("paced nogate", lambda: ours("paced nogate", "fix.exe", "Tun", env={"PF_LINGER": "200", "PF_POLLMIN": "0"})),
        paced("paced mihomo", lambda: mihomo("paced mihomo", True)),
    ]
    def drain():
        time.sleep(15)
        table()

    steps = []
    for rep in range(3):
        for name, step in (variants if rep % 2 == 0 else list(reversed(variants))):
            steps += [drain, step]
    started = time.monotonic()

    def medians():
        rows = {}
        for line in results:
            if " conn50=" not in line:
                continue
            label, _, rest = line.partition(" conn50=")
            for pair in ("conn50=" + rest).split():
                key, _, value = pair.partition("=")
                try:
                    rows.setdefault(label.strip(), {}).setdefault(key, []).append(float(value))
                except ValueError:
                    pass
        keys = ("open50", "cps", "c64k", "c1m", "c16m", "c16mopen", "c16mwrite", "c16mack",
                "uplong", "up1", "up2", "up4", "up8", "paced", "down1", "failed", "cpu_s")
        return [f"{label:16} n={len(v.get('conn50', []))} " + " ".join(
            f"{k}={statistics.median(v[k]):g}" for k in keys if k in v) for label, v in rows.items()]

    def report():
        for title, lines in (("median", medians()), ("bench", results), ("cleanup", checks), ("stats", stats)):
            print(f"::notice title={title}::" + "%0A".join(l.replace("%", "%25") for l in lines), flush=True)

    try:
        for step in steps:
            if time.monotonic() - started > 72 * 60:
                results.append("out of time, remaining steps skipped")
                break
            try:
                step()
            except Exception:
                results.append("step failed: " + traceback.format_exc()[-400:])
    finally:
        server.kill()
        report()
