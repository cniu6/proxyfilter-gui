//! DoH against loopback servers with a test root, and forced DoH against a
//! plain resolver that counts what reaches it.

use super::super::service::DnsService;
use super::super::wire;
use super::*;
use hyper::server::conn::{http1, http2};
use hyper::service::service_fn;
use hyper::Response;
use proxyfilter_core::{parse_dns_upstream, DnsServerConfig, DnsServerMode};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

/// A certificate for 127.0.0.1 from a root the client is told to trust.
fn acceptor(alpn: &str) -> TlsAcceptor {
    let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let cert = leaf
        .signed_by(&leaf_key, &rcgen::Issuer::from_params(&ca, &ca_key))
        .unwrap();
    tls::trust_for_tests(ca_cert.der().clone());
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
    )]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
        )
        .unwrap();
    config.alpn_protocols = vec![alpn.as_bytes().to_vec()];
    TlsAcceptor::from(Arc::new(config))
}

/// A DoH server answering every A query with 192.0.2.7.
async fn doh_server(alpn: &'static str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}/dns-query", listener.local_addr().unwrap());
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&seen);
    let acceptor = acceptor(alpn);
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(stream).await.unwrap();
            let counter = Arc::clone(&counter);
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let counter = Arc::clone(&counter);
                async move {
                    assert_eq!(request.method(), "POST");
                    assert_eq!(request.uri().path(), "/dns-query");
                    let body = request.into_body().collect().await?.to_bytes();
                    let query = wire::parse_query(&body).unwrap();
                    counter.fetch_add(1, Ordering::SeqCst);
                    let ips: &[IpAddr] = if query.qtype == wire::TYPE_A {
                        &[IpAddr::V4([192, 0, 2, 7].into())]
                    } else {
                        &[]
                    };
                    let answer = wire::build_response(&query, wire::RCODE_OK, ips, 60);
                    Ok::<_, hyper::Error>(Response::new(Full::new(Bytes::from(answer))))
                }
            });
            tokio::spawn(async move {
                if alpn == "h2" {
                    let _ = http2::Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(tls), service)
                        .await;
                } else {
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(tls), service)
                        .await;
                }
            });
        }
    });
    (url, seen)
}

#[tokio::test]
async fn doh_answers_over_http2_and_http1() {
    for alpn in ["h2", "http/1.1"] {
        let (url, seen) = doh_server(alpn).await;
        let server = parse_dns_upstream(&url).unwrap();
        let query = wire::build_query(7, "name.example", wire::TYPE_A).unwrap();
        let response = direct(&server, &query, OutboundGuard::None, &[], None)
            .await
            .unwrap();
        let parsed = wire::parse_response_addrs(&response).unwrap();
        assert_eq!(
            parsed.addrs,
            ["192.0.2.7".parse::<IpAddr>().unwrap()],
            "{alpn}"
        );
        assert_eq!(seen.load(Ordering::SeqCst), 1, "{alpn}");
    }
}

#[tokio::test]
async fn forced_doh_never_asks_plain_dns_even_when_it_fails() {
    let plain = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let plain_addr = plain.local_addr().unwrap().to_string();
    let (good, seen) = doh_server("h2").await;
    // Nothing listens here: the port is taken and dropped.
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bad = format!("https://{}/dns-query", gone.local_addr().unwrap());
    drop(gone);
    let service = |url: &str| {
        let cfg = DnsServerConfig {
            mode: DnsServerMode::Normal,
            app_lookups: true,
            upstreams: vec![plain_addr.clone()],
            doh: true,
            doh_only: true,
            doh_urls: vec![url.to_owned()],
            ..DnsServerConfig::default()
        };
        DnsService::new(&cfg, false, OutboundGuard::None)
            .unwrap()
            .with_timeout(Duration::from_secs(2))
    };
    let ips = service(&good).resolve_real("name.example").await.unwrap();
    assert_eq!(ips, ["192.0.2.7".parse::<IpAddr>().unwrap()]);
    assert_eq!(seen.load(Ordering::SeqCst), 2, "A and AAAA over DoH");
    assert!(service(&bad).resolve_real("name.example").await.is_err());
    let mut buf = [0u8; 512];
    let waited = tokio::time::timeout(Duration::from_millis(200), plain.recv_from(&mut buf)).await;
    assert!(waited.is_err(), "a plain query was sent");
}

#[tokio::test]
async fn doh_bootstrap_without_upstreams_fails_closed() {
    let DnsUpstream::Https(url) = parse_dns_upstream("https://localhost/dns-query").unwrap() else {
        panic!("expected DoH url");
    };
    let err = addresses(&url, OutboundGuard::None, &[], None)
        .await
        .expect_err("empty bootstrap must not fall back to OS lookup_host");
    assert!(err.to_string().contains("引导 DNS"), "{err}");
}

#[tokio::test]
async fn doh_bootstrap_validates_txid_rcode_filters_bad_ips_and_falls_back_to_aaaa() {
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = udp.local_addr().unwrap();
    let seen_a_id = Arc::new(AtomicUsize::new(0));
    let seen_aaaa_id = Arc::new(AtomicUsize::new(0));
    let (a_id_tx, aaaa_id_tx) = (Arc::clone(&seen_a_id), Arc::clone(&seen_aaaa_id));
    let task = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        for _ in 0..2 {
            let (n, peer) = udp.recv_from(&mut buf).await.unwrap();
            let q = wire::parse_query(&buf[..n]).unwrap();
            assert_ne!(q.id, 0, "bootstrap query must use non-zero random TXID");
            if q.qtype == wire::TYPE_A {
                a_id_tx.store(usize::from(q.id), Ordering::SeqCst);
                // First send a spoofed wrong-TXID answer that must be ignored.
                let mut spoof =
                    wire::build_response(&q, wire::RCODE_OK, &["192.0.2.99".parse().unwrap()], 60);
                let bad_id = q.id.wrapping_add(1);
                spoof[..2].copy_from_slice(&bad_id.to_be_bytes());
                udp.send_to(&spoof, peer).await.unwrap();
                // Real A answer carries only unusable/FakeIP/custom-pool addresses.
                let reply = wire::build_response(
                    &q,
                    wire::RCODE_OK,
                    &[
                        "127.0.0.1".parse().unwrap(),
                        "0.0.0.0".parse().unwrap(),
                        "198.18.0.5".parse().unwrap(),
                        "10.200.0.5".parse().unwrap(),
                    ],
                    60,
                );
                udp.send_to(&reply, peer).await.unwrap();
            } else if q.qtype == wire::TYPE_AAAA {
                aaaa_id_tx.store(usize::from(q.id), Ordering::SeqCst);
                let reply = wire::build_response(
                    &q,
                    wire::RCODE_OK,
                    &[
                        "::1".parse().unwrap(),
                        "fdfe:dcba:9876::5".parse().unwrap(),
                        "2001:db8::42".parse().unwrap(),
                    ],
                    60,
                );
                udp.send_to(&reply, peer).await.unwrap();
            }
        }
    });

    let pool = FakePool::new(
        "10.200.0.0/16".parse().unwrap(),
        Some("fdfe:dcba:9876::/64".parse().unwrap()),
        128,
        Duration::from_secs(60),
    )
    .unwrap();
    let DnsUpstream::Https(url) = parse_dns_upstream("https://dns.example/dns-query").unwrap()
    else {
        panic!("expected DoH url");
    };
    let ips = tokio::time::timeout(
        Duration::from_secs(3),
        addresses(&url, OutboundGuard::None, &[addr], Some(&pool)),
    )
    .await
    .unwrap()
    .unwrap();
    task.await.unwrap();
    assert_eq!(ips, vec!["2001:db8::42".parse::<IpAddr>().unwrap()]);
    assert_ne!(seen_a_id.load(Ordering::SeqCst), 0);
    assert_ne!(seen_aaaa_id.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn doh_bootstrap_rejects_nonzero_rcode_and_retries_tcp_on_truncation() {
    let err_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let err_addr = err_udp.local_addr().unwrap();
    let err_task = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        // Reply SERVFAIL to A (even with an IP in the answer section).
        let (n, peer) = err_udp.recv_from(&mut buf).await.unwrap();
        let q = wire::parse_query(&buf[..n]).unwrap();
        let reply = wire::build_response(
            &q,
            wire::RCODE_SERVFAIL,
            &["192.0.2.1".parse().unwrap()],
            60,
        );
        err_udp.send_to(&reply, peer).await.unwrap();
    });

    // Second resolver replies TC=1 on UDP and gives the real answer on TCP.
    let (std_udp, std_tcp) =
        super::super::server::bind_pair("127.0.0.1:0".parse().unwrap()).unwrap();
    let good_addr = std_udp.local_addr().unwrap();
    let good_udp = UdpSocket::from_std(std_udp).unwrap();
    let good_tcp = TcpListener::from_std(std_tcp).unwrap();
    let good_task = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        let (n, peer) = good_udp.recv_from(&mut buf).await.unwrap();
        let q = wire::parse_query(&buf[..n]).unwrap();
        let mut truncated = wire::build_response(&q, wire::RCODE_OK, &[], 60);
        // Set TC bit (0x0200).
        truncated[2] |= 0x02;
        good_udp.send_to(&truncated, peer).await.unwrap();

        let (mut stream, _) = good_tcp.accept().await.unwrap();
        let mut len_buf = [0u8; 2];
        stream.read_exact(&mut len_buf).await.unwrap();
        let mut qbuf = vec![0u8; usize::from(u16::from_be_bytes(len_buf))];
        stream.read_exact(&mut qbuf).await.unwrap();
        let tq = wire::parse_query(&qbuf).unwrap();
        let full = wire::build_response(&tq, wire::RCODE_OK, &["192.0.2.88".parse().unwrap()], 60);
        stream
            .write_all(&(full.len() as u16).to_be_bytes())
            .await
            .unwrap();
        stream.write_all(&full).await.unwrap();
    });

    let DnsUpstream::Https(url) = parse_dns_upstream("https://dns.example/dns-query").unwrap()
    else {
        panic!("expected DoH url");
    };
    let ips = tokio::time::timeout(
        Duration::from_secs(3),
        addresses(&url, OutboundGuard::None, &[err_addr, good_addr], None),
    )
    .await
    .unwrap()
    .unwrap();
    err_task.await.unwrap();
    good_task.await.unwrap();
    assert_eq!(ips, vec!["192.0.2.88".parse::<IpAddr>().unwrap()]);
}
