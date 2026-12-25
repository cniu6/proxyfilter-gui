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
