//! Against a real L2TP server. Skipped unless one is named:
//! `PROXYFILTER_L2TP_TEST=address,user,password,echo-address`, where the echo
//! address is a TCP and UDP echo service reached through the server.

use super::carrier::Carrier;
use super::session::Session;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UdpSocket;

struct Server {
    address: SocketAddr,
    user: String,
    password: String,
    echo: SocketAddr,
}

fn server() -> Server {
    let value = std::env::var("PROXYFILTER_L2TP_TEST").expect("PROXYFILTER_L2TP_TEST");
    let mut parts = value.split(',');
    let mut next = || parts.next().expect("four fields").to_owned();
    Server {
        address: next().parse().expect("server address"),
        user: next(),
        password: next(),
        echo: next().parse().expect("echo address"),
    }
}

async fn sign_in(server: &Server, password: &str) -> anyhow::Result<Arc<Session>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    // `PROXYFILTER_L2TP_PSK` makes it L2TP/IPsec.
    let carrier = match std::env::var("PROXYFILTER_L2TP_PSK") {
        Ok(psk) => Carrier::ipsec(socket, server.address, &psk).await?,
        Err(_) => Carrier::udp(socket, server.address),
    };
    Session::connect(carrier, &server.user, password).await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an L2TP server"]
async fn carries_tcp_and_udp() {
    let server = server();
    let session = sign_in(&server, &server.password).await.expect("sign in");
    eprintln!("lease: {:?}", session.lease());

    let stream = session.tcp_connect(server.echo).await.expect("connect");
    let (mut read, mut write) = tokio::io::split(stream);
    let data: Vec<u8> = (0..8 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let sent = data.clone();
    let started = std::time::Instant::now();
    let writer = tokio::spawn(async move {
        write.write_all(&sent).await.expect("write");
        write
    });
    let mut back = vec![0; data.len()];
    tokio::time::timeout(Duration::from_secs(60), read.read_exact(&mut back))
        .await
        .expect("echo in time")
        .expect("read");
    assert!(back == data, "the echo differs");
    eprintln!("8 MiB each way in {:?}", started.elapsed());
    let mut write = writer.await.expect("writer");
    write.shutdown().await.expect("shutdown");
    assert_eq!(read.read(&mut back).await.expect("end"), 0);

    let udp = session.udp_bind().expect("bind");
    let mut buf = [0; 2048];
    for i in 0..20u8 {
        let message = vec![i; 1200];
        udp.send_to(&message, server.echo).expect("send");
        let (n, from) = tokio::time::timeout(Duration::from_secs(5), udp.recv_from(&mut buf))
            .await
            .expect("datagram in time")
            .expect("receive");
        assert_eq!((&buf[..n], from), (&message[..], server.echo));
    }

    // Many connections share the one link.
    let mut connections = Vec::new();
    for i in 0..32u8 {
        let session = Arc::clone(&session);
        let echo = server.echo;
        connections.push(tokio::spawn(async move {
            let mut stream = session.tcp_connect(echo).await.expect("connect");
            let message = vec![i; 4096];
            stream.write_all(&message).await.expect("write");
            let mut back = vec![0; message.len()];
            stream.read_exact(&mut back).await.expect("read");
            assert_eq!(back, message);
        }));
    }
    for connection in connections {
        tokio::time::timeout(Duration::from_secs(30), connection)
            .await
            .expect("in time")
            .expect("connection");
    }
    assert!(session.is_alive());

    // Hang up properly before the runtime goes: every socket holds the link.
    drop((udp, read, write, session));
    tokio::time::sleep(Duration::from_millis(2500)).await;
}

#[tokio::test]
#[ignore = "needs an L2TP server"]
async fn a_wrong_password_is_refused() {
    let server = server();
    let error = sign_in(&server, &crate::udp_chain::tests::random_password())
        .await
        .err()
        .expect("refused");
    eprintln!("{error}");
}
