//! Loopback-only protocol tests for SOCKS5 auth, SOCKS4/4a, HTTP Basic, HTTPS
//! (TLS via rustls with a test-only root), Shadowsocks AEAD TCP/UDP, and a
//! mixed-protocol multi-hop chain. No external network or host state is used.

use super::{base64, http, shadowsocks, socks4, socks5, tls, Credentials, UpstreamStream};
use crate::chain;
use proxyfilter_core::{ProxyNode, ProxyProtocol, ShadowsocksCipher, UpstreamRoute};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{copy_bidirectional, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

const LIMIT: Duration = Duration::from_secs(10);

fn random_test_key() -> String {
    let bytes = ring::rand::generate::<[u8; 16]>(&ring::rand::SystemRandom::new())
        .expect("system random")
        .expose();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn distinct_test_key(other: &str) -> String {
    let mut key = random_test_key();
    if key == other {
        key.push('0');
    }
    key
}

fn node(addr: SocketAddr, protocol: ProxyProtocol) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "n".into(),
        name: "n".into(),
        protocol,
        host: addr.ip().to_string(),
        port: addr.port(),
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: false,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

async fn echo_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    addr
}

async fn read_socks5_addr<S: AsyncReadExt + Unpin>(s: &mut S) -> (String, u16) {
    let atyp = s.read_u8().await.unwrap();
    let host = match atyp {
        1 => {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            std::net::Ipv4Addr::from(b).to_string()
        }
        4 => {
            let mut b = [0u8; 16];
            s.read_exact(&mut b).await.unwrap();
            std::net::Ipv6Addr::from(b).to_string()
        }
        3 => {
            let len = s.read_u8().await.unwrap();
            let mut buf = vec![0u8; usize::from(len)];
            s.read_exact(&mut buf).await.unwrap();
            String::from_utf8(buf).unwrap()
        }
        other => panic!("unexpected atyp {other}"),
    };
    let port = s.read_u16().await.unwrap();
    (host, port)
}

async fn socks5_auth_accept<S: AsyncReadExt + AsyncWriteExt + Unpin>(
    mut stream: S,
    expected_user: &str,
    expected_pass: &str,
    choose_no_auth: bool,
) -> Option<(S, String, u16)> {
    let ver = stream.read_u8().await.unwrap();
    assert_eq!(ver, 5);
    let nmethods = stream.read_u8().await.unwrap();
    let mut methods = vec![0u8; usize::from(nmethods)];
    stream.read_exact(&mut methods).await.unwrap();
    if choose_no_auth {
        assert!(methods.contains(&0));
        stream.write_all(&[5, 0]).await.unwrap();
    } else {
        assert!(methods.contains(&2));
        stream.write_all(&[5, 2]).await.unwrap();
        let mut hdr = [0u8; 2];
        stream.read_exact(&mut hdr).await.unwrap();
        assert_eq!(hdr[0], 1);
        let mut user = vec![0u8; usize::from(hdr[1])];
        stream.read_exact(&mut user).await.unwrap();
        let plen = stream.read_u8().await.unwrap();
        let mut pass = vec![0u8; usize::from(plen)];
        stream.read_exact(&mut pass).await.unwrap();
        let ok = user == expected_user.as_bytes() && pass == expected_pass.as_bytes();
        stream.write_all(&[1, u8::from(!ok)]).await.unwrap();
        if !ok {
            return None;
        }
    }
    let mut req = [0u8; 3];
    stream.read_exact(&mut req).await.unwrap();
    assert_eq!(req, [5, 1, 0]);
    let (host, port) = read_socks5_addr(&mut stream).await;
    stream
        .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
        .await
        .unwrap();
    Some((stream, host, port))
}

async fn read_http_head<S: AsyncReadExt + Unpin>(stream: &mut S) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}

fn tls_pair(dns_name: &str) -> (CertificateDer<'static>, Arc<ServerConfig>) {
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();

    let leaf_params = rcgen::CertificateParams::new(vec![dns_name.to_owned()]).unwrap();
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &rcgen::Issuer::from_params(&ca_params, &ca_key))
        .unwrap();

    let server_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
    )]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let server_cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf_cert.der().clone()], server_key)
        .unwrap();
    (ca_cert.der().clone(), Arc::new(server_cfg))
}

#[tokio::test]
async fn socks5_rfc1929_auth_accepts_valid_rejects_wrong_and_skips_when_no_auth_chosen() {
    timeout(LIMIT, async {
        let ok_pw = random_test_key();
        let wrong = distinct_test_key(&ok_pw);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_pw = ok_pw.clone();
        let server = tokio::spawn(async move {
            // 1. Valid credentials
            let (s, _) = listener.accept().await.unwrap();
            let (mut s, host, port) = socks5_auth_accept(s, "alice", &server_pw, false)
                .await
                .unwrap();
            assert_eq!((host.as_str(), port), ("example.test", 443));
            let mut b = [0u8; 2];
            s.read_exact(&mut b).await.unwrap();
            s.write_all(&b).await.unwrap();

            // 2. Wrong password
            let (s, _) = listener.accept().await.unwrap();
            assert!(socks5_auth_accept(s, "alice", &server_pw, false)
                .await
                .is_none());

            // 3. Server chooses no-auth even though credentials were configured
            let (s, _) = listener.accept().await.unwrap();
            let (mut s, host, port) = socks5_auth_accept(s, "alice", &server_pw, true)
                .await
                .unwrap();
            assert_eq!((host.as_str(), port), ("noauth.test", 80));
            s.write_all(b"ok").await.unwrap();
        });

        let ok_auth = Some(Credentials {
            username: "alice",
            password: &ok_pw,
        });
        let mut c1 = TcpStream::connect(addr).await.unwrap();
        socks5::request(&mut c1, ok_auth, socks5::CONNECT, "example.test", 443)
            .await
            .unwrap();
        c1.write_all(b"hi").await.unwrap();
        let mut got = [0u8; 2];
        c1.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hi");

        let bad_auth = Some(Credentials {
            username: "alice",
            password: &wrong,
        });
        let mut c2 = TcpStream::connect(addr).await.unwrap();
        let err = socks5::request(&mut c2, bad_auth, socks5::CONNECT, "example.test", 443)
            .await
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(!msg.contains("alice") && !msg.contains(&wrong));

        let mut c3 = TcpStream::connect(addr).await.unwrap();
        socks5::request(&mut c3, ok_auth, socks5::CONNECT, "noauth.test", 80)
            .await
            .unwrap();
        c3.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ok");
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks4a_sends_domain_after_userid_and_rejects_ipv6() {
    timeout(LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // 1. SOCKS4a domain request
            let (mut s, _) = listener.accept().await.unwrap();
            let mut hdr = [0u8; 8];
            s.read_exact(&mut hdr).await.unwrap();
            assert_eq!(&hdr, &[4, 1, 0x01, 0xbb, 0, 0, 0, 1]);
            let mut rest = Vec::new();
            let mut zeros = 0;
            while zeros < 2 {
                let b = s.read_u8().await.unwrap();
                if b == 0 {
                    zeros += 1;
                }
                rest.push(b);
            }
            assert_eq!(rest, b"ident-user\0remote.example\0");
            s.write_all(&[0, 0x5a, 0, 0, 0, 0, 0, 0]).await.unwrap();
            s.write_all(b"!").await.unwrap();

            // 2. Rejected userid
            let (mut s, _) = listener.accept().await.unwrap();
            let mut hdr = [0u8; 8];
            s.read_exact(&mut hdr).await.unwrap();
            assert_eq!(&hdr[4..8], &[127, 0, 0, 1]);
            while s.read_u8().await.unwrap() != 0 {}
            s.write_all(&[0, 0x5d, 0, 0, 0, 0, 0, 0]).await.unwrap();
        });

        let mut c1 = TcpStream::connect(addr).await.unwrap();
        socks4::connect(&mut c1, "ident-user", "remote.example", 443)
            .await
            .unwrap();
        assert_eq!(c1.read_u8().await.unwrap(), b'!');

        let mut c2 = TcpStream::connect(addr).await.unwrap();
        let err = socks4::connect(&mut c2, "bad-ident-secret", "127.0.0.1", 80)
            .await
            .unwrap_err();
        assert!(!format!("{err:#}").contains("bad-ident-secret"));

        let (mut c3, _) = tokio::io::duplex(64);
        assert!(socks4::connect(&mut c3, "u", "::1", 80).await.is_err());
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn http_basic_auth_sends_header_preserves_banner_and_redacts_407() {
    timeout(LIMIT, async {
        let ok_pw = random_test_key();
        let wrong = distinct_test_key(&ok_pw);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected = format!(
            "Proxy-Authorization: Basic {}",
            base64(format!("bob:{ok_pw}").as_bytes())
        );
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let head = read_http_head(&mut s).await;
            assert!(head.contains(&expected));
            s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nBANNER")
                .await
                .unwrap();

            let (mut s, _) = listener.accept().await.unwrap();
            let _ = read_http_head(&mut s).await;
            s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await
                .unwrap();
        });

        let mut c1 = TcpStream::connect(addr).await.unwrap();
        http::connect(
            &mut c1,
            Some(Credentials {
                username: "bob",
                password: &ok_pw,
            }),
            "target.test",
            443,
        )
        .await
        .unwrap();
        let mut banner = [0u8; 6];
        c1.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"BANNER");

        let mut c2 = TcpStream::connect(addr).await.unwrap();
        let err = http::connect(
            &mut c2,
            Some(Credentials {
                username: "bob",
                password: &wrong,
            }),
            "target.test",
            443,
        )
        .await
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("407"));
        assert!(!msg.contains("bob") && !msg.contains(&wrong));
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn https_proxy_verifies_root_sni_and_honors_explicit_skip_verify() {
    timeout(LIMIT, async {
        let (trusted_ca, trusted_cfg) = tls_pair("trusted-upstream.test");
        tls::trust_for_tests(trusted_ca);
        let (_untrusted_ca, untrusted_cfg) = tls_pair("untrusted-upstream.test");

        let trusted_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let trusted_addr = trusted_listener.local_addr().unwrap();
        let untrusted_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let untrusted_addr = untrusted_listener.local_addr().unwrap();

        let trusted_srv = tokio::spawn(async move {
            let acceptor = TlsAcceptor::from(trusted_cfg);
            // 1. Verified connection succeeds
            let (s, _) = trusted_listener.accept().await.unwrap();
            let mut tls_s = acceptor.accept(s).await.unwrap();
            let head = read_http_head(&mut tls_s).await;
            assert!(head.contains("CONNECT echo.test:443 HTTP/1.1"));
            tls_s
                .write_all(b"HTTP/1.1 200 OK\r\n\r\nTLS-OK")
                .await
                .unwrap();

            // 2. Hostname mismatch must be rejected by client
            let (s, _) = trusted_listener.accept().await.unwrap();
            let _ = acceptor.accept(s).await;
        });

        let untrusted_srv = tokio::spawn(async move {
            let acceptor = TlsAcceptor::from(untrusted_cfg);
            // 1. Default strict verification rejects
            let (s, _) = untrusted_listener.accept().await.unwrap();
            let _ = acceptor.accept(s).await;

            // 2. Explicit skip_verify succeeds
            let (s, _) = untrusted_listener.accept().await.unwrap();
            let mut tls_s = acceptor.accept(s).await.unwrap();
            let _ = read_http_head(&mut tls_s).await;
            tls_s
                .write_all(b"HTTP/1.1 200 OK\r\n\r\nSKIP-OK")
                .await
                .unwrap();
        });

        let raw1 = TcpStream::connect(trusted_addr).await.unwrap();
        let mut s1 = tls::connect(Box::new(raw1), "trusted-upstream.test", false)
            .await
            .unwrap();
        http::connect(&mut s1, None, "echo.test", 443)
            .await
            .unwrap();
        let mut got = [0u8; 6];
        s1.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"TLS-OK");

        let raw2 = TcpStream::connect(trusted_addr).await.unwrap();
        assert!(tls::connect(Box::new(raw2), "wrong-name.test", false)
            .await
            .is_err());

        let raw3 = TcpStream::connect(untrusted_addr).await.unwrap();
        assert!(
            tls::connect(Box::new(raw3), "untrusted-upstream.test", false)
                .await
                .is_err()
        );

        let raw4 = TcpStream::connect(untrusted_addr).await.unwrap();
        let mut s4 = tls::connect(Box::new(raw4), "untrusted-upstream.test", true)
            .await
            .unwrap();
        http::connect(&mut s4, None, "echo.test", 443)
            .await
            .unwrap();
        let mut skip_got = [0u8; 7];
        s4.read_exact(&mut skip_got).await.unwrap();
        assert_eq!(&skip_got, b"SKIP-OK");

        trusted_srv.await.unwrap();
        untrusted_srv.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shadowsocks_aead_tcp_roundtrips_multi_chunk_and_rejects_wrong_password() {
    timeout(LIMIT, async {
        let key = random_test_key();
        let wrong = distinct_test_key(&key);
        for cipher in ShadowsocksCipher::ALL {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server_key = key.clone();
            let server = tokio::spawn(async move {
                // 1. Valid password echoes multi-chunk payload
                let (s, _) = listener.accept().await.unwrap();
                let mut ss = shadowsocks::ShadowsocksStream::new(s, cipher, &server_key);
                let (host, port) = read_socks5_addr(&mut ss).await;
                assert_eq!((host.as_str(), port), ("ss-target.test", 9000));
                let mut buf = vec![0u8; shadowsocks::MAX_CHUNK + 2048];
                ss.read_exact(&mut buf).await.unwrap();
                ss.write_all(&buf).await.unwrap();
                ss.flush().await.unwrap();

                // 2. Wrong password fails authentication
                let (s, _) = listener.accept().await.unwrap();
                let mut ss = shadowsocks::ShadowsocksStream::new(s, cipher, &server_key);
                let mut b = [0u8; 1];
                assert!(ss.read(&mut b).await.is_err());
            });

            let payload: Vec<u8> = (0..(shadowsocks::MAX_CHUNK + 2048))
                .map(|i| (i % 251) as u8)
                .collect();
            let raw = TcpStream::connect(addr).await.unwrap();
            let mut client =
                shadowsocks::connect(Box::new(raw), cipher, &key, "ss-target.test", 9000)
                    .await
                    .unwrap();
            client.write_all(&payload).await.unwrap();
            client.flush().await.unwrap();
            let mut echoed = vec![0u8; payload.len()];
            client.read_exact(&mut echoed).await.unwrap();
            assert_eq!(echoed, payload, "cipher {cipher}");

            let raw_bad = TcpStream::connect(addr).await.unwrap();
            let mut bad =
                shadowsocks::connect(Box::new(raw_bad), cipher, &wrong, "ss-target.test", 9000)
                    .await
                    .unwrap();
            let mut b = [0u8; 1];
            let res = bad.read(&mut b).await;
            if let Err(err) = res {
                assert!(!err.to_string().contains(&wrong));
            }
            server.await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shadowsocks_aead_udp_roundtrips_and_drops_tampered_packets() {
    timeout(LIMIT, async {
        let udp_key = random_test_key();
        let server_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = server_sock.local_addr().unwrap();
        let mut srv_node = node(server_addr, ProxyProtocol::Shadowsocks);
        srv_node.cipher = Some(ShadowsocksCipher::Chacha20IetfPoly1305);
        srv_node.password = Some(udp_key.clone());
        let srv_ss = shadowsocks::UdpSession::from_node(&srv_node).unwrap();

        let server = tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            let (n, peer) = server_sock.recv_from(&mut buf).await.unwrap();
            let ((host, port), data) = srv_ss.open(&buf[..n]).unwrap();
            assert_eq!((host.as_str(), port), ("198.51.100.5", 53));
            assert_eq!(data, b"dns-ping");
            let reply = srv_ss.seal(&host, port, b"dns-pong").unwrap();
            server_sock.send_to(&reply, peer).await.unwrap();
        });

        let client_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_ss = shadowsocks::UdpSession::from_node(&srv_node).unwrap();
        let packet = client_ss.seal("198.51.100.5", 53, b"dns-ping").unwrap();
        client_sock.send_to(&packet, server_addr).await.unwrap();
        let mut buf = vec![0u8; 2048];
        let (n, _) = client_sock.recv_from(&mut buf).await.unwrap();
        let mut tampered = buf[..n].to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(client_ss.open(&tampered).is_none());
        let ((host, port), data) = client_ss.open(&buf[..n]).unwrap();
        assert_eq!((host.as_str(), port), ("198.51.100.5", 53));
        assert_eq!(data, b"dns-pong");
        assert!(!format!("{client_ss:?}").contains(&udp_key));
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn mixed_protocol_chain_https_socks5_shadowsocks_reaches_echo_target() {
    timeout(LIMIT, async {
        let echo = echo_server().await;
        let (ca, server_cfg) = tls_pair("chain-entry.test");
        tls::trust_for_tests(ca);
        let hop1_pw = random_test_key();
        let hop2_pw = random_test_key();
        let hop3_key = random_test_key();

        // Hop 3: Shadowsocks AEAD exit
        let ss_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ss_addr = ss_listener.local_addr().unwrap();
        let srv_hop3_key = hop3_key.clone();
        tokio::spawn(async move {
            let (s, _) = ss_listener.accept().await.unwrap();
            let mut ss = shadowsocks::ShadowsocksStream::new(
                s,
                ShadowsocksCipher::Chacha20IetfPoly1305,
                &srv_hop3_key,
            );
            let (host, port) = read_socks5_addr(&mut ss).await;
            let mut dst = TcpStream::connect((host.as_str(), port)).await.unwrap();
            let _ = copy_bidirectional(&mut ss, &mut dst).await;
        });

        // Hop 2: Authenticated SOCKS5
        let socks_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_listener.local_addr().unwrap();
        let srv_hop2_pw = hop2_pw.clone();
        tokio::spawn(async move {
            let (s, _) = socks_listener.accept().await.unwrap();
            let (mut s, host, port) = socks5_auth_accept(s, "hop2", &srv_hop2_pw, false)
                .await
                .unwrap();
            let mut next = TcpStream::connect((host.as_str(), port)).await.unwrap();
            let _ = copy_bidirectional(&mut s, &mut next).await;
        });

        // Hop 1: HTTPS proxy with Basic auth
        let https_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let https_addr = https_listener.local_addr().unwrap();
        let expected_auth = format!(
            "Proxy-Authorization: Basic {}",
            base64(format!("hop1:{hop1_pw}").as_bytes())
        );
        tokio::spawn(async move {
            let acceptor = TlsAcceptor::from(server_cfg);
            let (s, _) = https_listener.accept().await.unwrap();
            let mut tls_s = acceptor.accept(s).await.unwrap();
            let head = read_http_head(&mut tls_s).await;
            assert!(head.contains(&expected_auth));
            let target = head.split(' ').nth(1).unwrap().to_owned();
            let mut next = TcpStream::connect(&target).await.unwrap();
            tls_s
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let _ = copy_bidirectional(&mut tls_s, &mut next).await;
        });

        let mut h1 = node(https_addr, ProxyProtocol::Https);
        h1.host = "chain-entry.test".into();
        h1.username = Some("hop1".into());
        h1.password = Some(hop1_pw);

        let mut h2 = node(socks_addr, ProxyProtocol::Socks5);
        h2.username = Some("hop2".into());
        h2.password = Some(hop2_pw);

        let mut h3 = node(ss_addr, ProxyProtocol::Shadowsocks);
        h3.cipher = Some(ShadowsocksCipher::Chacha20IetfPoly1305);
        h3.password = Some(hop3_key);

        let route = UpstreamRoute {
            via: vec![h1, h2],
            exit: h3,
        };
        chain::check_route(&route).unwrap();
        let tcp = TcpStream::connect(https_addr).await.unwrap();
        let mut stream = chain::connect_route(
            UpstreamStream::new(tcp).unwrap(),
            &route,
            &echo.ip().to_string(),
            echo.port(),
        )
        .await
        .unwrap();
        stream.write_all(b"mixed-chain-ok").await.unwrap();
        stream.flush().await.unwrap();
        let mut out = [0u8; 14];
        stream.read_exact(&mut out).await.unwrap();
        assert_eq!(&out, b"mixed-chain-ok");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shadowsocks_stream_handles_one_byte_fragments_and_large_coalesced_payloads() {
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    struct TrickleStream {
        inner: TcpStream,
        step: usize,
    }
    impl AsyncRead for TrickleStream {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            let cap = buf.remaining().min((self.step % 7) + 1);
            let mut limited = [0u8; 7];
            let mut sub = ReadBuf::new(&mut limited[..cap]);
            match Pin::new(&mut self.inner).poll_read(cx, &mut sub) {
                Poll::Ready(Ok(())) => {
                    self.step = self.step.wrapping_add(1);
                    buf.put_slice(sub.filled());
                    Poll::Ready(Ok(()))
                }
                other => other,
            }
        }
    }
    impl AsyncWrite for TrickleStream {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.inner).poll_write(cx, buf)
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }
        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    timeout(LIMIT, async {
        // 256 KiB spans >16 AEAD chunks (4-frame TX coalescing + 0->64 KiB RX sliding window).
        let payload: Vec<u8> = (0..(256 * 1024))
            .map(|i| ((i * 31 + 17) & 0xff) as u8)
            .collect();
        let frag_key = random_test_key();
        let tamper_key = random_test_key();
        for cipher in [
            ShadowsocksCipher::Aes128Gcm,
            ShadowsocksCipher::Chacha20IetfPoly1305,
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server_key = frag_key.clone();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                let mut ss = shadowsocks::ShadowsocksStream::new(
                    TrickleStream { inner: s, step: 0 },
                    cipher,
                    &server_key,
                );
                let mut buf = vec![0u8; 256 * 1024];
                ss.read_exact(&mut buf).await.unwrap();
                ss.write_all(&buf).await.unwrap();
                ss.flush().await.unwrap();
                ss.shutdown().await.unwrap();
            });
            let c = TcpStream::connect(addr).await.unwrap();
            let mut client = shadowsocks::ShadowsocksStream::new(
                TrickleStream { inner: c, step: 3 },
                cipher,
                &frag_key,
            );
            client.write_all(&payload).await.unwrap();
            client.flush().await.unwrap();
            let mut echoed = vec![0u8; payload.len()];
            client.read_exact(&mut echoed).await.unwrap();
            assert_eq!(echoed, payload, "mismatch for {cipher:?}");
            server.await.unwrap();
        }

        // Single flipped bit inside ciphertext must fail decryption cleanly.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 1024];
            let n = s.read(&mut buf).await.unwrap();
            let last = n - 1;
            buf[last] ^= 1;
            let _ = s.write_all(&buf[..n]).await;
            let _ = s.shutdown().await;
        });
        let c = TcpStream::connect(addr).await.unwrap();
        let mut client =
            shadowsocks::ShadowsocksStream::new(c, ShadowsocksCipher::Aes128Gcm, &tamper_key);
        client.write_all(b"hello-world").await.unwrap();
        client.flush().await.unwrap();
        let mut out = [0u8; 16];
        assert!(client.read(&mut out).await.is_err());
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[test]
fn http_connect_and_chain_reject_crlf_or_whitespace_in_host() {
    let evil = "evil.example:443 HTTP/1.1\r\nX-Injected: 1\r\n\r\nGET /";
    assert!(http::request(None, evil, 443).is_err());
    assert!(http::request(None, "good.example\r\nHost: bad", 443).is_err());
    assert!(http::request(None, "good.example/path", 443).is_err());
    assert!(http::request(None, "good.example", 443).is_ok());

    let mut hop = node("127.0.0.1:8080".parse().unwrap(), ProxyProtocol::Http);
    hop.host = evil.into();
    let exit = node("127.0.0.1:8081".parse().unwrap(), ProxyProtocol::Http);
    let route = UpstreamRoute {
        via: vec![hop],
        exit,
    };
    assert!(chain::check_route(&route).is_err());
}

#[tokio::test]
async fn shadowsocks_coalesced_valid_and_tampered_frames_preserve_valid_prefix() {
    timeout(LIMIT, async {
        let key = random_test_key();
        let cipher = ShadowsocksCipher::Aes128Gcm;
        let (mut server_raw, client_raw) = tokio::io::duplex(4096);

        // Seal a valid first chunk into a memory pipe, then append a corrupted second chunk
        // in the exact same read buffer.
        let (mut seal_side, mut capture_side) = tokio::io::duplex(4096);
        let mut sealer = shadowsocks::ShadowsocksStream::new(&mut seal_side, cipher, &key);
        sealer.write_all(b"first-ok").await.unwrap();
        sealer.flush().await.unwrap();
        let mut wire = vec![0u8; 256];
        let n1 = capture_side.read(&mut wire).await.unwrap();
        wire.truncate(n1);

        sealer.write_all(b"second-bad").await.unwrap();
        sealer.flush().await.unwrap();
        let mut frame2 = vec![0u8; 256];
        let n2 = capture_side.read(&mut frame2).await.unwrap();
        frame2.truncate(n2);
        *frame2.last_mut().unwrap() ^= 0x01;
        wire.extend_from_slice(&frame2);

        server_raw.write_all(&wire).await.unwrap();
        server_raw.shutdown().await.unwrap();

        let mut client = shadowsocks::ShadowsocksStream::new(client_raw, cipher, &key);
        let mut out = vec![0u8; 1024];
        let got = client
            .read(&mut out)
            .await
            .expect("authenticated first frame must be delivered before reporting frame 2 error");
        assert_eq!(&out[..got], b"first-ok");
        assert!(client.read(&mut out).await.is_err());
        // Retrying after authentication failure must remain failed, never advancing nonces.
        assert!(client.read(&mut out).await.is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks5_connect_route_splits_client_hello_only_when_tls_fragment_enabled() {
    timeout(LIMIT, async {
        // Minimal TLS 1.2 ClientHello carrying an SNI extension.
        let sni = b"frag.example.test";
        let mut body = vec![0x01, 0, 0, 0, 0x03, 0x03];
        body.extend_from_slice(&[0x11; 32]);
        body.extend_from_slice(&[0, 0x00, 0x02, 0xc0, 0x2f, 0x01, 0x00]);
        let sni_len = sni.len() as u16;
        let list_len = sni_len + 3;
        let ext_len = list_len + 2;
        body.extend_from_slice(&(ext_len + 4).to_be_bytes());
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(&ext_len.to_be_bytes());
        body.extend_from_slice(&list_len.to_be_bytes());
        body.push(0x00);
        body.extend_from_slice(&sni_len.to_be_bytes());
        body.extend_from_slice(sni);
        let hs_len = body.len() - 4;
        body[1] = ((hs_len >> 16) & 0xff) as u8;
        body[2] = ((hs_len >> 8) & 0xff) as u8;
        body[3] = (hs_len & 0xff) as u8;
        let mut client_hello = vec![0x16, 0x03, 0x01];
        client_hello.extend_from_slice(&(body.len() as u16).to_be_bytes());
        client_hello.extend_from_slice(&body);

        for enabled in [false, true] {
            let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target_addr = target_listener.local_addr().unwrap();
            let expected = client_hello.clone();
            let target_task = tokio::spawn(async move {
                let (mut sock, _) = target_listener.accept().await.unwrap();
                let mut first = [0u8; 512];
                let n1 = sock.read(&mut first).await.unwrap();
                let mut received = first[..n1].to_vec();
                while received.len() < expected.len() {
                    let mut more = [0u8; 512];
                    let n = sock.read(&mut more).await.unwrap();
                    assert!(n > 0);
                    received.extend_from_slice(&more[..n]);
                }
                assert_eq!(received, expected);
                n1
            });

            let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy_addr = proxy_listener.local_addr().unwrap();
            let proxy_task = tokio::spawn(async move {
                let (s, _) = proxy_listener.accept().await.unwrap();
                let _ = s.set_nodelay(true);
                let (mut s, host, port) = socks5_auth_accept(s, "", "", true).await.unwrap();
                let mut next = TcpStream::connect((host.as_str(), port)).await.unwrap();
                let _ = next.set_nodelay(true);
                let _ = copy_bidirectional(&mut s, &mut next).await;
            });

            let mut proxy = node(proxy_addr, ProxyProtocol::Socks5);
            proxy.tls_fragment = enabled;
            let route = UpstreamRoute::direct(proxy);
            chain::check_route(&route).unwrap();

            let tcp = TcpStream::connect(proxy_addr).await.unwrap();
            let _ = tcp.set_nodelay(true);
            let mut stream = chain::connect_route(
                UpstreamStream::new(tcp).unwrap(),
                &route,
                &target_addr.ip().to_string(),
                target_addr.port(),
            )
            .await
            .unwrap();

            assert_eq!(
                stream.tcp_ref().is_some(),
                !enabled,
                "plain TCP must stay unwrapped when tls_fragment=false"
            );
            stream.write_all(&client_hello).await.unwrap();
            stream.flush().await.unwrap();
            let first_chunk = target_task.await.unwrap();
            if enabled {
                assert_eq!(
                    first_chunk, 5,
                    "tls_fragment=true must split after 5-byte header"
                );
            } else {
                assert_eq!(
                    first_chunk,
                    client_hello.len(),
                    "tls_fragment=false must deliver ClientHello in one chunk"
                );
            }
            drop(stream);
            let _ = proxy_task.await;
        }
    })
    .await
    .unwrap();
}

#[test]
fn exit_tls_fragment_flags_cover_all_multi_hop_chain_shapes() {
    let addr: SocketAddr = "127.0.0.1:1080".parse().unwrap();
    let hop = |proto: ProxyProtocol, frag: bool| {
        let mut n = node(addr, proto);
        n.tls_fragment = frag;
        n
    };
    let s5_off = || hop(ProxyProtocol::Socks5, false);
    let s5_on = || hop(ProxyProtocol::Socks5, true);
    let https = || hop(ProxyProtocol::Https, false);
    let ss = || hop(ProxyProtocol::Shadowsocks, false);

    let cases = [
        ("single socks5 off", vec![], s5_off(), (false, false), false),
        ("single socks5 on", vec![], s5_on(), (false, true), true),
        (
            "plaintext chain keeps flag",
            vec![s5_on()],
            s5_off(),
            (false, true),
            true,
        ),
        (
            "plaintext off chain stays unwrapped",
            vec![s5_off()],
            s5_off(),
            (false, false),
            false,
        ),
        (
            "socks5 on -> https splits outer tls only",
            vec![s5_on()],
            https(),
            (true, false),
            true,
        ),
        (
            "socks5 on -> socks5 off -> https splits outer tls",
            vec![s5_on(), s5_off()],
            https(),
            (true, false),
            true,
        ),
        (
            "socks5 off -> https does not split",
            vec![s5_off()],
            https(),
            (false, false),
            false,
        ),
        (
            "socks5 on -> https -> socks5 off shields inner hop",
            vec![s5_on(), https()],
            s5_off(),
            (false, false),
            true,
        ),
        (
            "https -> socks5 on splits inner hop",
            vec![https()],
            s5_on(),
            (false, true),
            true,
        ),
        (
            "socks5 on -> https -> socks5 on splits both",
            vec![s5_on(), https()],
            s5_on(),
            (false, true),
            true,
        ),
        (
            "socks5 on -> shadowsocks shields exit",
            vec![s5_on()],
            ss(),
            (false, false),
            false,
        ),
    ];

    for (label, via, exit, expected_flags, expected_any) in cases {
        let route = UpstreamRoute { via, exit };
        assert_eq!(
            chain::exit_tls_fragment_flags(&route),
            expected_flags,
            "{label}"
        );
        assert_eq!(
            chain::route_uses_tls_fragment(&route),
            expected_any,
            "{label}"
        );
    }
}

#[tokio::test]
async fn socks5_tls_fragment_splits_following_https_hop_client_hello() {
    timeout(LIMIT, async {
        let echo = echo_server().await;
        let (ca, server_cfg) = tls_pair("inner-https.test");
        tls::trust_for_tests(ca);
        let https_pw = random_test_key();

        // Hop 2: HTTPS proxy sitting behind a TCP chunk recorder.
        let https_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let https_addr = https_listener.local_addr().unwrap();
        let expected_auth = format!(
            "Proxy-Authorization: Basic {}",
            base64(format!("u:{https_pw}").as_bytes())
        );
        let https_task = tokio::spawn(async move {
            let acceptor = TlsAcceptor::from(server_cfg);
            let (s, _) = https_listener.accept().await.unwrap();
            let mut tls_s = acceptor.accept(s).await.unwrap();
            let head = read_http_head(&mut tls_s).await;
            assert!(head.contains(&expected_auth));
            let target = head.split(' ').nth(1).unwrap().to_owned();
            let mut next = TcpStream::connect(&target).await.unwrap();
            tls_s
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let _ = copy_bidirectional(&mut tls_s, &mut next).await;
        });

        // Hop 1: SOCKS5 proxy forwarding to Hop 2 while recording the size of
        // the very first TLS ClientHello chunk emitted by the client.
        let socks_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_listener.local_addr().unwrap();
        let socks_task = tokio::spawn(async move {
            let (s, _) = socks_listener.accept().await.unwrap();
            let _ = s.set_nodelay(true);
            let (mut s, host, port) = socks5_auth_accept(s, "", "", true).await.unwrap();
            assert_eq!(host, "inner-https.test");
            assert_eq!(port, https_addr.port());
            let mut next = TcpStream::connect(https_addr).await.unwrap();
            let _ = next.set_nodelay(true);
            let mut first = [0u8; 512];
            let n1 = s.read(&mut first).await.unwrap();
            assert_eq!(n1, 5, "first ClientHello read from SOCKS5 must be 5 bytes");
            next.write_all(&first[..n1]).await.unwrap();
            next.flush().await.unwrap();
            let _ = copy_bidirectional(&mut s, &mut next).await;
        });

        let mut h1 = node(socks_addr, ProxyProtocol::Socks5);
        h1.tls_fragment = true;
        let mut h2 = node(https_addr, ProxyProtocol::Https);
        h2.host = "inner-https.test".into();
        h2.username = Some("u".into());
        h2.password = Some(https_pw);
        // Covers `exit_tls_fragment_flags` + `connect_route` feeding the HTTPS
        // exit's own TLS handshake through `TlsFragmentIo`.
        let route = UpstreamRoute {
            via: vec![h1],
            exit: h2,
        };
        chain::check_route(&route).unwrap();
        let tcp = TcpStream::connect(socks_addr).await.unwrap();
        let _ = tcp.set_nodelay(true);
        let mut stream = chain::connect_route(
            UpstreamStream::new(tcp).unwrap(),
            &route,
            &echo.ip().to_string(),
            echo.port(),
        )
        .await
        .unwrap();
        stream.write_all(b"chain-tls-frag-ok").await.unwrap();
        stream.flush().await.unwrap();
        let mut out = [0u8; 17];
        stream.read_exact(&mut out).await.unwrap();
        assert_eq!(&out, b"chain-tls-frag-ok");
        drop(stream);
        socks_task.await.unwrap();
        let _ = https_task.await;
    })
    .await
    .unwrap();
}
