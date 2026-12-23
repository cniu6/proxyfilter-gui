use super::*;

fn host(name: &str, port: Option<u16>) -> Option<(String, Option<u16>)> {
    Some((name.to_owned(), port))
}

#[test]
fn targets_accept_what_people_paste() {
    assert_eq!(target("example.com"), host("example.com", None));
    assert_eq!(
        target(" example.com:8443 "),
        host("example.com", Some(8443))
    );
    assert_eq!(
        target("https://user:pw@example.com/a?b=1#c"),
        host("example.com", Some(443))
    );
    assert_eq!(target("http://192.0.2.1"), host("192.0.2.1", Some(80)));
    assert_eq!(target("http://192.0.2.1:81/"), host("192.0.2.1", Some(81)));
    assert_eq!(target("::1"), host("::1", None));
    assert_eq!(target("[::1]:443"), host("::1", Some(443)));
    assert_eq!(target("localhost"), host("localhost", None));
    assert_eq!(target("例子.测试:80"), host("例子.测试", Some(80)));
}

#[test]
fn targets_reject_what_a_lookup_cannot_use() {
    for bad in [
        "",
        " ",
        "a b",
        "example.com:0",
        "example.com:70000",
        "example.com:http",
        "[::1",
        "[::1]x",
        "[example.com]:80",
        "a..b",
        "https://",
    ] {
        assert_eq!(target(bad), None, "{bad:?}");
    }
}

#[test]
fn base64_reads_every_common_spelling() {
    assert_eq!(base64_encode("代理 a?"), "5Luj55CGIGE/");
    for text in ["5Luj55CGIGE/", "5Luj55CGIGE_"] {
        assert_eq!(base64_decode(text).as_deref(), Some("代理 a?"));
    }
    assert_eq!(base64_decode("YQ==").as_deref(), Some("a"));
    assert_eq!(base64_decode("YQ").as_deref(), Some("a"));
    assert_eq!(base64_decode("not base64!"), None);
    assert_eq!(base64_decode("//8="), None, "bytes that are not text");
}

#[test]
fn url_text_round_trips() {
    let text = "a b&c=代理/~";
    let encoded = url_encode(text);
    assert_eq!(encoded, "a%20b%26c%3D%E4%BB%A3%E7%90%86%2F~");
    assert_eq!(url_decode(&encoded).as_deref(), Some(text));
    assert_eq!(url_decode("%FF"), None);
}

#[test]
fn times_read_seconds_milliseconds_and_dates() {
    let seconds = instant("1700000000").unwrap();
    assert_eq!(utc_text(seconds), "2023-11-14T22:13:20Z");
    assert_eq!(instant("1700000000123").unwrap().timestamp(), 1700000000);
    assert_eq!(instant("-1").unwrap().timestamp(), -1);
    assert_eq!(instant("2023-11-14T22:13:20Z"), Some(seconds));
    assert_eq!(instant("2023-11-15T06:13:20+08:00"), Some(seconds));
    let local = local_text(seconds);
    assert_eq!(instant(&local[..19]), Some(seconds));
    assert!(instant("2023-11-14").is_some());
    for bad in ["", "soon", "2023-13-01", "99999999999999999999"] {
        assert_eq!(instant(bad), None, "{bad:?}");
    }
}

#[test]
fn speeds_convert_between_bits_and_bytes() {
    let speed = Speed::parse("100", false).unwrap();
    assert_eq!(speed.megabits(), "100");
    assert_eq!(speed.megabytes(), "12.5");
    assert_eq!(speed.mebibytes(), "11.92");
    assert_eq!(speed.seconds_for(1.), 80);
    assert_eq!(Speed::parse("12.5", true), Some(speed));
    assert_eq!(Speed::parse("1000000", true).unwrap().seconds_for(1.), 1);
    for bad in ["", "0", "-1", "fast", "inf", "NaN"] {
        assert_eq!(Speed::parse(bad, false), None, "{bad:?}");
    }
}

#[test]
fn passwords_use_only_readable_characters_and_skip_biased_bytes() {
    let mut next = 0_u8;
    let made = password(100, |bytes| {
        for byte in bytes {
            *byte = next;
            next = next.wrapping_add(1);
        }
        true
    })
    .unwrap();
    assert_eq!(made.len(), 100);
    assert!(made.bytes().all(|c| PASSWORD_CHARS.contains(&c)));
    assert!(!made.contains(['0', 'O', '1', 'l', 'I']));
    let mut calls = 0;
    let after_bias = password(1, |bytes| {
        calls += 1;
        bytes.fill(if calls == 1 { 255 } else { 0 });
        true
    });
    assert_eq!(after_bias.as_deref(), Some("2"));
    assert_eq!(password(8, |_| false), None);
}

#[test]
fn uuids_carry_version_and_variant() {
    assert_eq!(uuid([0; 16]), "00000000-0000-4000-8000-000000000000");
    assert_eq!(uuid([255; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
}
