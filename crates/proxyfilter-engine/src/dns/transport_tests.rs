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
        let response = direct(&server, &query, OutboundGuard::None, &[])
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

/// A DoH server that counts TLS connections and hangs up on request.
async fn counting_server() -> (String, Arc<AtomicUsize>, Arc<tokio::sync::Notify>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}/dns-query", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let hang_up = Arc::new(tokio::sync::Notify::new());
    let (count, close) = (Arc::clone(&connections), Arc::clone(&hang_up));
    let acceptor = acceptor("h2");
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(stream).await.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let service = service_fn(|request: Request<hyper::body::Incoming>| async move {
                let body = request.into_body().collect().await?.to_bytes();
                let query = wire::parse_query(&body).unwrap();
                let answer = wire::build_response(&query, wire::RCODE_OK, &[], 60);
                Ok::<_, hyper::Error>(Response::new(Full::new(Bytes::from(answer))))
            });
            let close = Arc::clone(&close);
            tokio::spawn(async move {
                let serve = http2::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls), service);
                tokio::select! {
                    _ = serve => {}
                    _ = close.notified() => {}
                }
            });
        }
    });
    (url, connections, hang_up)
}

#[tokio::test]
async fn a_kept_doh_connection_serves_later_queries_and_is_replaced_once_closed() {
    let (url, connections, hang_up) = counting_server().await;
    let server = parse_dns_upstream(&url).unwrap();
    let pool = DohPool::default();
    let ask = |id: u16| {
        let (pool, server) = (&pool, &server);
        async move {
            let query = wire::build_query(id, "name.example", wire::TYPE_A).unwrap();
            direct_kept(Some(pool), server, &query, OutboundGuard::None, &[])
                .await
                .unwrap();
        }
    };
    for id in 1..4 {
        ask(id).await;
    }
    assert_eq!(connections.load(Ordering::SeqCst), 1, "one handshake");
    hang_up.notify_waiters();
    tokio::time::sleep(Duration::from_millis(100)).await;
    ask(4).await;
    assert_eq!(connections.load(Ordering::SeqCst), 2, "a new connection");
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
            // A busy runner can need more than 2 s for the first TLS handshake
            // of the server that answers.
            .with_timeout(Duration::from_secs(15))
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
async fn doh_bootstrap_randomizes_txid_and_falls_back_to_aaaa_when_no_a_record_exists() {
    let Ok(v6_doh) = TcpListener::bind("[::1]:0").await else {
        return; // IPv6 loopback disabled on host
    };
    let doh_port = v6_doh.local_addr().unwrap().port();
    drop(v6_doh);

    let bootstrap_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let bootstrap_addr = bootstrap_sock.local_addr().unwrap();
    let seen_non_zero_id = Arc::new(AtomicUsize::new(0));
    let seen_aaaa = Arc::new(AtomicUsize::new(0));
    let id_counter = Arc::clone(&seen_non_zero_id);
    let aaaa_counter = Arc::clone(&seen_aaaa);

    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((n, peer)) = bootstrap_sock.recv_from(&mut buf).await {
            let Ok(q) = wire::parse_query(&buf[..n]) else {
                continue;
            };
            if q.id != 0 {
                id_counter.fetch_add(1, Ordering::SeqCst);
            }
            let ips: &[IpAddr] = if q.qtype == wire::TYPE_AAAA {
                aaaa_counter.fetch_add(1, Ordering::SeqCst);
                &[IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)]
            } else {
                &[] // NODATA for TYPE_A
            };
            let resp = wire::build_response(&q, wire::RCODE_OK, ips, 60);
            let _ = bootstrap_sock.send_to(&resp, peer).await;
        }
    });

    let DnsUpstream::Https(url) =
        parse_dns_upstream(&format!("https://v6only.example:{doh_port}/dns-query")).unwrap()
    else {
        unreachable!()
    };
    let addrs = super::addresses(&url, OutboundGuard::None, &[bootstrap_addr])
        .await
        .expect("DoH bootstrap must query AAAA when A returns NODATA");
    assert_eq!(addrs, vec![IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)]);
    assert!(
        seen_aaaa.load(Ordering::SeqCst) >= 1,
        "bootstrap never queried TYPE_AAAA"
    );
    // Out of multiple queries (A + AAAA), randomized 16-bit IDs should not all be hardcoded 0.
    // Retry once if by 1-in-2^32 chance both random 16-bit IDs rolled 0.
    if seen_non_zero_id.load(Ordering::SeqCst) == 0 {
        let _ = super::addresses(&url, OutboundGuard::None, &[bootstrap_addr]).await;
    }
    assert!(
        seen_non_zero_id.load(Ordering::SeqCst) >= 1,
        "DoH bootstrap used hardcoded transaction ID 0"
    );
}

#[tokio::test]
async fn doh_pool_forget_only_removes_matching_generation_id() {
    let (url, _, _) = counting_server().await;
    let DnsUpstream::Https(doh) = parse_dns_upstream(&url).unwrap() else {
        unreachable!()
    };
    let key = format!("{}{}", doh.authority(), doh.path);
    let pool = DohPool::default();
    let stream = tokio::net::TcpStream::connect((doh.host.as_str(), doh.port))
        .await
        .unwrap();
    let (io, _) = tls::connect_https(Box::new(stream), &doh.host)
        .await
        .unwrap();
    let (sender1, conn1) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(io))
            .await
            .unwrap();
    tokio::spawn(conn1);
    let id1 = pool.put(key.clone(), OutboundGuard::None, sender1);

    let stream2 = tokio::net::TcpStream::connect((doh.host.as_str(), doh.port))
        .await
        .unwrap();
    let (io2, _) = tls::connect_https(Box::new(stream2), &doh.host)
        .await
        .unwrap();
    let (sender2, conn2) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(io2))
            .await
            .unwrap();
    tokio::spawn(conn2);
    let id2 = pool.put(key.clone(), OutboundGuard::None, sender2);
    assert_ne!(id1, id2);

    // Forgetting the superseded entry must leave the newer one intact.
    pool.forget(&key, id1);
    assert_eq!(
        pool.get(&key, OutboundGuard::None).map(|(id, _)| id),
        Some(id2)
    );
    // Forgetting the current entry removes it.
    pool.forget(&key, id2);
    assert!(pool.get(&key, OutboundGuard::None).is_none());
}

#[tokio::test]
async fn reused_doh_connection_with_mismatched_response_reconnects() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}/dns-query", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let (conn_count, req_count) = (Arc::clone(&connections), Arc::clone(&requests));
    let acceptor = acceptor("h2");
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(stream).await.unwrap();
            conn_count.fetch_add(1, Ordering::SeqCst);
            let req_count = Arc::clone(&req_count);
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let req_count = Arc::clone(&req_count);
                async move {
                    let body = request.into_body().collect().await?.to_bytes();
                    let mut query = wire::parse_query(&body).unwrap();
                    let n = req_count.fetch_add(1, Ordering::SeqCst);
                    if n == 1 {
                        // Second request (reused conn) returns mismatched txid.
                        query.id = query.id.wrapping_add(1);
                    }
                    let answer = wire::build_response(
                        &query,
                        wire::RCODE_OK,
                        &[IpAddr::V4([192, 0, 2, 9].into())],
                        60,
                    );
                    Ok::<_, hyper::Error>(Response::new(Full::new(Bytes::from(answer))))
                }
            });
            tokio::spawn(async move {
                let _ = http2::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls), service)
                    .await;
            });
        }
    });
    let server = parse_dns_upstream(&url).unwrap();
    let pool = DohPool::default();
    let q1 = wire::build_query(10, "ok.example", wire::TYPE_A).unwrap();
    direct_kept(Some(&pool), &server, &q1, OutboundGuard::None, &[])
        .await
        .unwrap();
    assert_eq!(connections.load(Ordering::SeqCst), 1);

    let q2 = wire::build_query(11, "ok.example", wire::TYPE_A).unwrap();
    let resp = direct_kept(Some(&pool), &server, &q2, OutboundGuard::None, &[])
        .await
        .unwrap();
    assert_eq!(wire::response_id(&resp), Some(11));
    assert_eq!(connections.load(Ordering::SeqCst), 2);
}
