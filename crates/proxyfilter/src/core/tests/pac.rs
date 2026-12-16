use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn request(addr: SocketAddr) -> String {
    let timeout = Duration::from_secs(4);
    let mut tcp = TcpStream::connect_timeout(&addr, timeout).unwrap();
    tcp.set_read_timeout(Some(timeout)).unwrap();
    tcp.set_write_timeout(Some(timeout)).unwrap();
    write!(tcp, "GET /proxy.pac HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
    let mut reply = String::new();
    if let Err(error) = tcp.take(8192).read_to_string(&mut reply) {
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
    }
    reply
}

#[test]
fn legacy_pac_requires_explicit_confirmation_even_at_startup() {
    let addr = free_addr();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let old = format!("active_engine='SystemProxyPac'\nmixed_listen_addr='{addr}'\n");
    fs::write(&file, &old).unwrap();
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    assert!(core.start_engine().is_err());
    assert!(core.diagnostic().unwrap().contains("manual_pac_enabled"));
    assert!(core.wait_for_exit(None).is_err());
    assert!(TcpListener::bind(addr).is_ok());
    assert_eq!(fs::read_to_string(&file).unwrap(), old);
    core.switch_engine(EngineMode::SystemProxyPac).unwrap();
    assert!(core.config.read().manual_pac_enabled);
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(request(addr).contains(&format!("SOCKS5 {addr}")));
    assert_eq!(
        fs::read_to_string(dir.path().join("config.toml.bak")).unwrap(),
        old
    );
    core.shutdown().unwrap();
    let next = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(next.engine_status(), EngineStatus::Running);
    assert_eq!(
        next.lifecycle.active_engine.read().mode(),
        EngineMode::SystemProxyPac
    );
}

#[test]
fn opt_in_and_revoke_pac_on_same_socket_without_downtime_or_sticky_permission() {
    let (dir, core, addr) = fixture();
    let active = Arc::clone(&core.lifecycle.active_engine.read());
    assert!(!request(addr).contains("FindProxyForURL"));
    let (revision, mut cfg) = core.config_snapshot();
    cfg.active_engine = EngineMode::SystemProxyPac;
    assert!(core.apply_config(cfg).is_err());
    assert_eq!(active.mode(), EngineMode::MixedInbound);
    core.switch_engine(EngineMode::SystemProxyPac).unwrap();
    assert!(Arc::ptr_eq(&active, &core.lifecycle.active_engine.read()));
    assert_eq!(active.mode(), EngineMode::SystemProxyPac);
    assert_eq!(core.config_revision(), revision + 1);
    assert!(request(addr).contains(&format!("SOCKS5 {addr}")));
    assert!(core.switch_engine(EngineMode::WfpCalloutRedirect).is_err());
    assert_eq!(active.mode(), EngineMode::SystemProxyPac);
    core.switch_engine(EngineMode::MixedInbound).unwrap();
    assert!(Arc::ptr_eq(&active, &core.lifecycle.active_engine.read()));
    assert_eq!(active.mode(), EngineMode::MixedInbound);
    assert!(!request(addr).contains("FindProxyForURL"));
    assert!(!core.config.read().manual_pac_enabled);
    assert_eq!(core.config_revision(), revision + 2);
    let persisted = PersistenceStore::new(dir.path()).load_or_default().unwrap();
    assert_eq!(persisted.active_engine, EngineMode::MixedInbound);
    assert!(!persisted.manual_pac_enabled);
}

#[test]
fn unsavable_consent_never_turns_on_a_live_url() {
    let (dir, core, addr) = fixture();
    fs::create_dir(dir.path().join("config.toml.bak")).unwrap();
    let before = core.rule_engine.version();
    assert!(core.switch_engine(EngineMode::SystemProxyPac).is_err());
    assert_eq!(core.rule_engine.version(), before);
    assert_eq!(
        core.lifecycle.active_engine.read().mode(),
        EngineMode::MixedInbound
    );
    assert!(!core.config.read().manual_pac_enabled);
    assert!(!request(addr).contains("FindProxyForURL"));
}

#[test]
fn recovering_an_old_backup_cannot_resurrect_revoked_pac_consent() {
    let (dir, core, addr) = fixture();
    core.switch_engine(EngineMode::SystemProxyPac).unwrap();
    core.switch_engine(EngineMode::MixedInbound).unwrap();
    core.shutdown().unwrap();
    let primary = dir.path().join("config.toml");
    fs::write(&primary, b"{broken").unwrap();
    let recovered = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(
        recovered.config.read().active_engine,
        EngineMode::SystemProxyPac
    );
    assert!(!recovered.config.read().manual_pac_enabled);
    assert_eq!(recovered.engine_status(), EngineStatus::Stopped);
    assert!(TcpListener::bind(addr).is_ok());
    assert!(recovered.diagnostic().unwrap().contains("未确认"));
    assert_eq!(fs::read(primary).unwrap(), b"{broken");
}
