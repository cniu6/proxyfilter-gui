use super::*;
use proxyfilter_core::{PortAuth, PortProtocol};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::time::timeout;

async fn pair() -> (TcpStream, BufReader<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sender = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (receiver, _) = listener.accept().await.unwrap();
    (sender, BufReader::with_capacity(7, receiver))
}

const LIMIT: Duration = Duration::from_secs(3);

#[tokio::test]
async fn split_http_request_includes_bracketed_ipv6_and_preserves_binary_payload() {
    timeout(LIMIT, async {
        let (mut wire, mut receiver) = pair().await;
        let send = async {
            for part in [
                b"CON".as_slice(),
                b"NECT [::1]:443 HTTP/1.1\r\nHost: [::1]:443\r\n\r",
                b"\n\x00\xff",
            ] {
                wire.write_all(part).await.unwrap();
                tokio::task::yield_now().await;
            }
        };
        let (_, request) = tokio::join!(send, negotiate(&mut receiver, None, PortProtocol::Mixed));
        let request = request.unwrap();
        assert_eq!(request.command, Command::HttpConnect);
        assert_eq!(request.target.host, "::1");
        assert_eq!(request.target.port, 443);
        assert_eq!(receiver.read_u16().await.unwrap(), 255);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn plain_http_proxy_rewrites_to_origin_form_strips_proxy_headers_and_preserves_body() {
    timeout(LIMIT, async {
        let (mut wire, mut receiver) = pair().await;
        let send = async {
            wire.write_all(
                b"POST http://[::1]:8080/api/items?k=1#frag HTTP/1.1\r\n\
                  Host: [::1]:8080\r\n\
                  Proxy-Connection: keep-alive\r\n\
                  Proxy-Authorization: Basic secret\r\n\
                  Content-Length: 4\r\n\r\nbody",
            )
            .await
            .unwrap();
        };
        let (_, request) = tokio::join!(send, negotiate(&mut receiver, None, PortProtocol::Mixed));
        let request = request.unwrap();
        assert_eq!(request.command, Command::HttpPlain);
        assert_eq!(request.target.host, "::1");
        assert_eq!(request.target.port, 8080);
        let rewritten = String::from_utf8(request.initial_payload).unwrap();
        assert!(rewritten.starts_with("POST /api/items?k=1 HTTP/1.1\r\n"));
        assert!(rewritten.contains("Host: [::1]:8080\r\n"));
        assert!(rewritten.contains("Content-Length: 4\r\n"));
        assert!(rewritten.contains("Connection: close\r\n\r\n"));
        assert!(!rewritten.contains("Proxy-Connection"));
        assert!(!rewritten.contains("Proxy-Authorization"));
        let mut body = [0u8; 4];
        receiver.read_exact(&mut body).await.unwrap();
        assert_eq!(&body, b"body");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn plain_http_proxy_defaults_port_80_and_rejects_relative_or_userinfo_uri() {
    timeout(LIMIT, async {
        let (mut wire, mut receiver) = pair().await;
        wire.write_all(b"GET http://example.com HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let req = negotiate(&mut receiver, None, PortProtocol::Mixed)
            .await
            .unwrap();
        assert_eq!(req.command, Command::HttpPlain);
        assert_eq!(req.target.host, "example.com");
        assert_eq!(req.target.port, 80);
        let head = String::from_utf8(req.initial_payload).unwrap();
        assert!(head.starts_with("GET / HTTP/1.1\r\n"));
        assert!(head.contains("Host: example.com\r\n"));

        for bad in [
            "GET /relative HTTP/1.1\r\nHost: example.com\r\n\r\n",
            "GET http://user@example.com/ HTTP/1.1\r\n\r\n",
            "GET https://example.com/ HTTP/1.1\r\n\r\n",
        ] {
            let (mut w, mut r) = pair().await;
            w.write_all(bad.as_bytes()).await.unwrap();
            assert!(
                http::request(&mut r, None).await.is_err(),
                "should reject {bad}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn reject_bad_connect_authority_malformed_headers_and_header_flood() {
    timeout(LIMIT, async {
        for target in [
            "abc:0",
            "a:65536",
            "::1:53",
            "[abc]:443",
            "user@a:1",
            "a:b:1",
            "host:1/",
            "a:2 HTTP/1.1 extra",
        ] {
            let (mut wire, mut receiver) = pair().await;
            wire.write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes())
                .await
                .unwrap();
            assert!(
                http::request(&mut receiver, None).await.is_err(),
                "{target}"
            );
        }
        for header in [
            "bad line".to_owned(),
            "name: bad\rvalue".to_owned(),
            "key: ".to_string() + &"x".repeat(16 * 1024),
        ] {
            let (mut wire, mut receiver) = pair().await;
            wire.write_all(format!("CONNECT a:80 HTTP/1.1\r\n{header}\r\n\r\n").as_bytes())
                .await
                .unwrap();
            assert!(http::request(&mut receiver, None).await.is_err());
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks_rejects_no_common_method_invalid_commands_and_bad_domains() {
    timeout(LIMIT, async {
        for (frame, reply) in [
            (vec![5, 1, 2], vec![5, 255]),
            (vec![5, 0], vec![5, 255]),
            (vec![5, 1, 0, 5, 2, 0, 1], vec![5, 0, 5, 7]),
            (vec![5, 1, 0, 5, 1, 7, 1], vec![5, 0, 5, 1]),
            (vec![5, 1, 0, 5, 1, 0, 9], vec![5, 0, 5, 8]),
            (
                vec![5, 1, 0, 5, 1, 0, 3, 3, b'a', 13, 10, 0, 80],
                vec![5, 0, 5, 8],
            ),
        ] {
            let (mut wire, mut receiver) = pair().await;
            wire.write_all(&frame).await.unwrap();
            assert!(negotiate(&mut receiver, None, PortProtocol::Mixed)
                .await
                .is_err());
            let mut got = vec![0; reply.len()];
            wire.read_exact(&mut got).await.unwrap();
            assert_eq!(got, reply);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks_upstream_exact_frame_preserves_early_data_for_all_bound_address_types() {
    timeout(LIMIT, async {
        for bound in [
            vec![1, 127, 0, 0, 1],
            vec![3, 2, b'o', b'k'],
            [vec![4], vec![0; 16]].concat(),
        ] {
            let (mut wire, receiver) = pair().await;
            let mut receiver = receiver.into_inner();
            let peer = async {
                let mut greeting = [0; 3];
                wire.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, 0]);
                wire.write_all(&[5, 0]).await.unwrap();
                let mut request = [0; 22];
                wire.read_exact(&mut request).await.unwrap();
                assert_eq!(request[..4], [5, 1, 0, 4]);
                assert_eq!(request[4..20], std::net::Ipv6Addr::LOCALHOST.octets());
                assert_eq!(request[20..], [0, 80]);
                wire.write_all(&[5, 0, 0]).await.unwrap();
                wire.write_all(&[bound, vec![0, 1, 42]].concat())
                    .await
                    .unwrap();
            };
            let (_, result) = tokio::join!(
                peer,
                crate::upstream::socks5::request(&mut receiver, None, 1, "::1", 80)
            );
            assert_eq!(result.unwrap().1, 1);
            assert_eq!(receiver.read_u8().await.unwrap(), 42);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn upstream_http_checks_status_line_and_preserves_buffered_tail() {
    timeout(LIMIT, async {
        let target = Endpoint::new("::1", 443).unwrap();
        for (response, accepted) in [
            ("HTTP/1.1 407 Failure\r\nX-N: 200\r\n\r\n", false),
            ("HTTP/1.1 2000 Bad\r\n\r\n", false),
            ("NOTHTTP 200 OK\r\n\r\n", false),
            (
                "HTTP/1.1 103 Early Hints\r\n\r\nHTTP/1.1 200 OK\r\n\r\n",
                true,
            ),
            ("HTTP/1.0 204 No Content\r\n\r\n", true),
        ] {
            let (mut wire, mut stream) = pair().await;
            let peer = async {
                let expected = b"CONNECT [::1]:443 HTTP/1.1\r\nHost: [::1]:443\r\n\r\n";
                let mut data = vec![0; expected.len()];
                wire.read_exact(&mut data).await.unwrap();
                assert_eq!(data, expected);
                wire.write_all(format!("{response}!").as_bytes())
                    .await
                    .unwrap();
            };
            let (_, reply) = tokio::join!(
                peer,
                crate::upstream::http::connect(&mut stream, None, &target.host, target.port)
            );
            assert_eq!(reply.is_ok(), accepted);
            if accepted {
                assert_eq!(stream.read_u8().await.unwrap(), b'!');
            }
        }
    })
    .await
    .unwrap();
}

/// Made up at run time, so that no password is kept in the source.
fn made_up() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    RandomState::new().build_hasher().finish().to_string()
}

/// The password holds a colon, which `user:password` has to carry through.
fn password() -> PortAuth {
    PortAuth {
        username: "me".into(),
        password: format!("{}:{}", made_up(), made_up()),
    }
}

#[tokio::test]
async fn socks4_and_4a_connect_and_get_a_socks4_answer() {
    timeout(LIMIT, async {
        for (frame, host) in [
            (
                b"\x04\x01\x01\xbb\x7f\x00\x00\x01me\x00".to_vec(),
                "127.0.0.1",
            ),
            (
                b"\x04\x01\x01\xbb\x00\x00\x00\x01\x00Example.org\x00".to_vec(),
                "example.org",
            ),
        ] {
            let (mut wire, mut receiver) = pair().await;
            wire.write_all(&frame).await.unwrap();
            let request = negotiate(&mut receiver, None, PortProtocol::Mixed)
                .await
                .unwrap();
            assert_eq!(request.command, Command::Socks4Connect);
            assert_eq!(
                (request.target.host.as_str(), request.target.port),
                (host, 443)
            );
            request
                .command
                .reply(
                    receiver.get_mut(),
                    Reply::Connected("127.0.0.1:1".parse().unwrap()),
                )
                .await
                .unwrap();
            let mut answer = [0; 8];
            wire.read_exact(&mut answer).await.unwrap();
            assert_eq!(&answer[..2], &[0, 90]);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_password_port_refuses_socks4_and_requests_without_the_password() {
    timeout(LIMIT, async {
        let auth = password();
        let refused: [(&[u8], &[u8]); 4] = [
            (b"\x04\x01\x01\xbb\x7f\x00\x00\x01me\x00", b"\x00\x5b"),
            // Only "no authentication" offered.
            (b"\x05\x01\x00", b"\x05\xff"),
            (b"\x05\x01\x02\x01\x02me\x05wrong", b"\x05\x02\x01\x01"),
            (
                b"CONNECT example.org:443 HTTP/1.1\r\n\r\n",
                b"HTTP/1.1 407 ",
            ),
        ];
        for (frame, answer) in refused {
            let (mut wire, mut receiver) = pair().await;
            wire.write_all(frame).await.unwrap();
            assert!(negotiate(&mut receiver, Some(&auth), PortProtocol::Mixed)
                .await
                .is_err());
            let mut got = vec![0; answer.len()];
            wire.read_exact(&mut got).await.unwrap();
            assert_eq!(got, answer);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_right_password_is_accepted_and_not_forwarded() {
    timeout(LIMIT, async {
        let auth = password();
        let token = crate::upstream::basic_token(&auth.username, &auth.password);
        let (mut wire, mut receiver) = pair().await;
        wire.write_all(
            format!(
                "GET http://example.org/ HTTP/1.1\r\nProxy-Authorization: basic {token}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let request = negotiate(&mut receiver, Some(&auth), PortProtocol::Mixed)
            .await
            .unwrap();
        assert!(!String::from_utf8(request.initial_payload)
            .unwrap()
            .contains(&token));

        let (mut wire, mut receiver) = pair().await;
        let mut hello = b"\x05\x02\x00\x02\x01\x02me".to_vec();
        hello.push(u8::try_from(auth.password.len()).unwrap());
        hello.extend_from_slice(auth.password.as_bytes());
        hello.extend_from_slice(b"\x05\x01\x00\x01\x7f\x00\x00\x01\x00\x50");
        wire.write_all(&hello).await.unwrap();
        let request = negotiate(&mut receiver, Some(&auth), PortProtocol::Mixed)
            .await
            .unwrap();
        assert_eq!(request.command, Command::SocksConnect);
        assert_eq!(request.target.port, 80);
        let mut answer = [0; 4];
        wire.read_exact(&mut answer).await.unwrap();
        assert_eq!(answer, [5, 2, 1, 0]);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_port_limited_to_one_family_refuses_the_other_in_its_own_protocol() {
    timeout(LIMIT, async {
        let cases: [(PortProtocol, &[u8], &[u8]); 3] = [
            (PortProtocol::Http, b"\x05\x01\x00", b"\x05\xff"),
            (
                PortProtocol::Http,
                b"\x04\x01\x00\x50\x7f\x00\x00\x01\x00",
                b"\x00\x5b\x00\x00\x00\x00\x00\x00",
            ),
            (
                PortProtocol::Socks,
                b"CONNECT a.test:443 HTTP/1.1\r\n\r\n",
                b"HTTP/1.1 400 Bad Request",
            ),
        ];
        for (accepts, hello, answer) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let (server, _) = listener.accept().await.unwrap();
            client.write_all(hello).await.unwrap();
            let mut server = BufReader::new(server);
            assert!(negotiate(&mut server, None, accepts).await.is_err());
            drop(server);
            let mut got = vec![0; answer.len()];
            client.read_exact(&mut got).await.unwrap();
            assert_eq!(got, answer, "{accepts:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks5_reply_canonicalizes_ipv4_mapped_ipv6_bound_address_to_atyp_v4() {
    timeout(LIMIT, async {
        let (mut wire, mut receiver) = pair().await;
        let mapped: SocketAddr = "[::ffff:127.0.0.1]:8080".parse().unwrap();
        socks::reply(receiver.get_mut(), 0, Some(mapped))
            .await
            .unwrap();
        drop(receiver);
        let mut got = Vec::new();
        wire.read_to_end(&mut got).await.unwrap();
        assert_eq!(
            got,
            vec![5, 0, 0, 1, 127, 0, 0, 1, 0x1f, 0x90],
            "IPv4-mapped IPv6 BND.ADDR must be encoded as ATYP=1 IPv4"
        );
    })
    .await
    .unwrap();
}
