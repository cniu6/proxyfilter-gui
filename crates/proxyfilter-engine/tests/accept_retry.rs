//! Alone in its file: it lowers the file handle limit of the whole process.
#![cfg(unix)]

use arc_swap::ArcSwap;
use proxyfilter_core::{RuleAction, RuleEngine, TelemetryStore};
use proxyfilter_engine::{mixed::serve_listener, EngineContext, LoopGuard};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::watch;

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is writable for the whole call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    limit
}

fn set_limit(limit: &libc::rlimit) {
    // SAFETY: `limit` is readable for the whole call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, limit) }, 0);
}

#[tokio::test]
async fn the_listener_survives_running_out_of_file_handles() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(vec![], vec![], RuleAction::Direct)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(Default::default())),
        protection: Arc::new(ArcSwap::from_pointee(Default::default())),
        mixed_listen_addr: addr.to_string(),
        tun_name: String::new(),
        tun_mtu: 1500,
        tun_ipv6: false,
        port: None,
        stack: Default::default(),
    });
    let (stop, stopped) = watch::channel(false);
    let server = tokio::spawn(serve_listener(listener, ctx, stopped));

    // The client has its handle already; no new one may be made after this.
    let client = TcpSocket::new_v4().unwrap();
    let usual = limit();
    let none_left = libc::rlimit {
        rlim_cur: 0,
        ..usual
    };
    // macOS reports "unlimited" but refuses to be given it back.
    let enough = libc::rlimit {
        rlim_cur: usual.rlim_cur.min(1024),
        ..usual
    };
    set_limit(&none_left);
    let connected = client.connect(addr).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let gave_up = server.is_finished();
    set_limit(&enough);

    assert!(!gave_up, "the listener must wait for handles to come back");
    // macOS drops the connection it had no handle for; the next one works.
    drop(connected);
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0; 2];
    tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut method))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(method, [5, 0]);

    stop.send(true).unwrap();
    server.await.unwrap();
}
