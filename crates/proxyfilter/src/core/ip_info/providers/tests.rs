use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn rate_limit_and_invalid_response_advance_to_a_healthy_service() {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let urls = ["limited", "invalid", "available"].map(|name| format!("{base}/{name}/{{ip}}"));
    let endpoints = [
        ("first", urls[0].as_str()),
        ("second", urls[1].as_str()),
        ("third", urls[2].as_str()),
    ];
    let task = tokio::spawn(async move {
        for (key, status, body) in [
            ("limited", "429 Too Many Requests", ""),
            ("invalid", "200 OK", r#"{"success":false}"#),
            ("available", "200 OK", r#"{"country":"Example"}"#),
            ("available", "200 OK", r#"{"country":"Example"}"#),
        ] {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                assert!(header.len() < 4096);
                header.push(stream.read_u8().await.unwrap());
            }
            assert!(header.starts_with(format!("GET /{key}/1.1.1.1 ").as_bytes()));
            let reply = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let client = client().https_only(false).build().unwrap();
    let state = ProviderState::default();
    assert!(
        request_geo("::1".parse().unwrap(), &state, &client, &endpoints)
            .await
            .is_err()
    );
    for _ in 0..2 {
        let result = request_geo("1.1.1.1".parse().unwrap(), &state, &client, &endpoints)
            .await
            .unwrap();
        assert_eq!(result.provider, "third");
        assert_eq!(result.country.as_deref(), Some("Example"));
    }
    timeout(Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap();
}
