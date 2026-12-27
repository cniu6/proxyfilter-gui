use super::*;
use china::{parse_china, parse_china_body, ChinaPlace};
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

#[test]
fn a_mainland_line_splits_into_province_city_and_carrier() {
    let read = |line: &str| parse_china(line).map(|p| format!("{p:?}"));
    let expect = |region: &str, city: Option<&str>, isp: Option<&str>| {
        Some(format!(
            "{:?}",
            ChinaPlace {
                region: region.into(),
                city: city.map(str::to_owned),
                isp: isp.map(str::to_owned),
            }
        ))
    };
    assert_eq!(
        read("浙江省丽水市 电信"),
        expect("浙江", Some("丽水"), Some("电信"))
    );
    assert_eq!(
        read("北京市北京市 联通"),
        expect("北京", Some("北京"), Some("联通"))
    );
    assert_eq!(
        read("广西壮族自治区南宁市青秀区"),
        expect("广西", Some("南宁"), None)
    );
    assert_eq!(read("中国浙江省 移动"), expect("浙江", None, Some("移动")));
    assert_eq!(read("美国 加利福尼亚"), None);
    assert_eq!(read(""), None);
    let body = r#"{"status":"0","data":[{"location":"浙江省丽水市 电信"}]}"#;
    assert!(parse_china_body(body.as_bytes()).is_some());
    assert!(parse_china_body(br#"{"status":"-1","data":[]}"#).is_none());
}

#[test]
fn private_addresses_are_named_without_asking_anyone() {
    let named = |ip: &str| local_place(ip.parse().unwrap()).map(|p| format!("{p:?}"));
    for lan in [
        "192.168.120.1",
        "10.1.2.3",
        "100.64.0.1",
        "fe80::1",
        "fd00::1",
    ] {
        assert_eq!(named(lan).as_deref(), Some("Lan"), "{lan}");
    }
    assert_eq!(named("127.0.0.1").as_deref(), Some("Loopback"));
    assert_eq!(named("::1").as_deref(), Some("Loopback"));
    assert_eq!(named("198.18.0.1").as_deref(), Some("Reserved"));
    assert_eq!(named("1.1.1.1"), None);
}

#[test]
fn chinese_screens_ask_in_chinese() {
    assert_eq!(language(Locale::Zh), "zh-CN");
    assert_eq!(language(Locale::ZhTw), "zh-CN");
    assert_eq!(language(Locale::Ko), "en");
    assert_eq!(provider_name("ipapi.co"), ENGLISH_ONLY);
    assert_eq!(provider_name(WITH_DETAIL), WITH_DETAIL);
    assert_eq!(provider_name("anything else"), "ipwho.is");
}
