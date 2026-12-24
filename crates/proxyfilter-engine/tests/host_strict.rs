//! Strict mode on a real Windows machine: what another program can still reach
//! with the block installed, with each permit open, and after recovery.
//!
//! It cuts the machine's outgoing traffic for a few seconds, so it runs only
//! on a throwaway CI machine that sets PROXYFILTER_HOST_ENGINES. A watchdog
//! runs the recovery script if the test dies with the block in place.
#![cfg(windows)]

use proxyfilter_engine::strict::{self, Scope};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const PUBLIC: &str = "1.1.1.1:80";

/// Whether `curl.exe`, a program strict mode knows nothing about, gets an answer.
fn curl(url: &str) -> bool {
    Command::new("curl.exe")
        .args(["-s", "-o", "NUL", "--max-time", "6", url])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn outside() -> bool {
    curl("http://1.1.1.1/")
}

/// A name lookup by another program, sent to a public resolver on port 53.
fn lookup() -> bool {
    let out = Command::new("nslookup.exe")
        .args(["-timeout=3", "-retry=1", "example.com", "8.8.8.8"])
        .output()
        .expect("nslookup");
    String::from_utf8_lossy(&out.stdout)
        .split("Name:")
        .nth(1)
        .is_some()
}

fn loopback() -> bool {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut conn, _)) = listener.accept() {
            let _ = conn.read(&mut [0; 1024]);
            let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    curl(&format!("http://{address}/"))
}

fn default_adapter() -> String {
    let script = "(Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object RouteMetric | \
                  Select-Object -First 1).InterfaceAlias";
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .expect("powershell");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Removes the block on every way out of the test.
struct Restore {
    script: PathBuf,
    watchdog: std::process::Child,
}

impl Restore {
    fn arm() -> Self {
        let script = std::env::temp_dir().join("pf-strict-recovery.ps1");
        std::fs::write(&script, strict::recovery_script()).unwrap();
        let watch = format!("Start-Sleep 180; & '{}'", script.display());
        let watchdog = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &watch,
            ])
            .spawn()
            .expect("watchdog");
        Self { script, watchdog }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = strict::disable();
        let _ = self.watchdog.kill();
    }
}

#[test]
#[ignore = "cuts this machine off the network for a few seconds"]
fn strict_mode_blocks_until_allowed_and_recovers() {
    if std::env::var_os("PROXYFILTER_HOST_ENGINES").is_none() {
        eprintln!("skipped: only on a CI machine that sets PROXYFILTER_HOST_ENGINES");
        return;
    }
    assert!(proxyfilter_engine::is_process_elevated());
    assert!(outside(), "no network before the test");
    assert!(lookup(), "no resolver before the test");
    let adapter = default_adapter();
    // The CI agent has to keep reporting while everything else is cut off.
    let agent: Vec<PathBuf> = proxyfilter_engine::list_running_processes()
        .into_iter()
        .filter(|p| p.name.starts_with("Runner."))
        .map(|p| PathBuf::from(p.path))
        .filter(|p| p.is_file())
        .collect();
    let restore = Restore::arm();

    let me = std::env::current_exe().unwrap();
    strict::enable(&me, &agent).expect("enable");
    assert!(strict::is_on());
    assert!(!outside(), "another program got out while blocked");
    assert!(!lookup(), "a lookup got out while blocked");
    assert!(loopback(), "loopback must stay open");
    let public: SocketAddr = PUBLIC.parse().unwrap();
    TcpStream::connect_timeout(&public, Duration::from_secs(6))
        .expect("this program must stay allowed");

    {
        let _open = strict::allow(&Scope::Everything).expect("allow everything");
        assert!(outside(), "blocked although allowed");
    }
    assert!(!outside(), "the permit outlived its owner");
    {
        let _open = strict::allow(&Scope::Resolver).expect("allow resolver");
        assert!(lookup(), "resolver blocked although allowed");
        assert!(!outside(), "the resolver permit let other traffic out");
    }
    {
        let _open = strict::allow(&Scope::Adapter {
            name: adapter.clone(),
            ipv6: false,
        })
        .expect("allow one adapter");
        assert!(outside(), "traffic on adapter {adapter} stayed blocked");
    }
    assert!(!outside());

    // Enabling again replaces the filters rather than failing.
    strict::enable(&me, &agent).expect("enable twice");
    assert!(!outside());

    // The way out for a user whose app no longer starts.
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&restore.script)
        .status()
        .expect("recovery script");
    assert!(status.success());
    assert!(!strict::is_on(), "filters left after recovery");
    assert!(outside(), "network not restored by the script");

    strict::enable(&me, &agent).expect("enable after recovery");
    assert!(!outside());
    strict::disable().expect("disable");
    assert!(!strict::is_on());
    assert!(outside(), "network not restored by disable");
}
