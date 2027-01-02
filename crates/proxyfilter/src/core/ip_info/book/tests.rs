use super::*;
use proxyfilter_core::{Argon2Params, SessionKey};

const V4: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

fn found(lang: &'static str, cache: &Arc<IpCache>) {
    let attribution = Attribution {
        country_code: CountryCode::parse("CN"),
        country: Some("中国".into()),
        region: Some("浙江".into()),
        city: Some("丽水".into()),
        isp: Some("电信".into()),
        asn: None,
        provider: "ipwho.is",
    };
    cache.found(V4.into(), lang, Ok(attribution));
}

fn queued(cache: &IpCache) -> usize {
    cache.book.shelf.lock().queue.len()
}

fn node(host: &str) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: "n".into(),
        name: "n".into(),
        protocol: ProxyProtocol::Socks5,
        host: host.into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: Vec::new(),
        latency_ms: None,
        healthy: false,
    }
}

fn config(host: &str) -> AppConfig {
    AppConfig {
        proxies: vec![node(host)],
        ..Default::default()
    }
}

fn city(place: Place) -> String {
    match place {
        Place::Known(a) => a.city.unwrap_or_default(),
        other => format!("{other:?}"),
    }
}

#[test]
fn a_place_is_asked_once_and_again_only_after_thirty_days_or_a_refresh() {
    let cache = Arc::new(IpCache::default());
    assert!(matches!(cache.place(V4.into(), "zh-CN"), Place::Pending));
    assert!(matches!(cache.place(V4.into(), "zh-CN"), Place::Pending));
    assert_eq!(queued(&cache), 1, "one question per address");
    cache.book.shelf.lock().queue.clear();
    found("zh-CN", &cache);
    assert_eq!(city(cache.place(V4.into(), "zh-CN")), "丽水");
    assert_eq!(queued(&cache), 0);

    let age = |days: u64| {
        let mut shelf = cache.book.shelf.lock();
        shelf.queue.clear();
        shelf.asking.clear();
        for place in shelf.pages.places.values_mut() {
            place.at = now() - days * DAY;
        }
    };
    age(29);
    cache.place(V4.into(), "zh-CN");
    assert_eq!(queued(&cache), 0);
    age(31);
    assert_eq!(city(cache.place(V4.into(), "zh-CN")), "丽水", "still shown");
    assert_eq!(queued(&cache), 1);

    age(0);
    cache.forget([IpAddr::V4(V4)]);
    assert_eq!(city(cache.place(V4.into(), "zh-CN")), "丽水");
    assert_eq!(queued(&cache), 1);
}

#[test]
fn a_failed_question_waits_before_it_is_asked_again() {
    let cache = Arc::new(IpCache::default());
    cache.place(V4.into(), "en");
    cache.book.shelf.lock().queue.clear();
    let error = Problem::new(tr::err_provider_timeout, "PF7003");
    cache.found(V4.into(), "en", Err(error));
    assert!(matches!(cache.place(V4.into(), "en"), Place::Failed));
    assert_eq!(queued(&cache), 0);
    cache.forget([IpAddr::V4(V4)]);
    assert!(matches!(cache.place(V4.into(), "en"), Place::Pending));
    assert_eq!(queued(&cache), 1);
}

fn restarted(dir: &Path, session: SessionKeyHandle, host: &str) -> Arc<IpCache> {
    let cache = Arc::new(IpCache::default());
    cache.keep_in(dir, session);
    cache.retain(&config(host));
    cache
}

fn record(cache: &Arc<IpCache>) {
    cache.retain(&config("proxy.example"));
    found("zh-CN", cache);
    let exit = NodeIps {
        v4: Some(V4),
        ..Default::default()
    };
    let endpoint = Endpoint::from_node(&node("proxy.example"));
    cache.keep_exit(print(&endpoint), Some(exit));
    cache.server_ips("n", (Some(V4), None));
}

#[test]
fn places_and_addresses_survive_a_restart_until_the_endpoint_changes() {
    let dir = tempfile::tempdir().unwrap();
    record(&restarted(
        dir.path(),
        SessionKeyHandle::new(),
        "proxy.example",
    ));

    let next = restarted(dir.path(), SessionKeyHandle::new(), "proxy.example");
    assert_eq!(next.node_state("n", None).v4, Some(V4));
    assert!(!next.node_state("n", None).running);
    assert_eq!(next.server_ips("n", (None, None)), (Some(V4), None));
    assert_eq!(city(next.place(V4.into(), "zh-CN")), "丽水");
    assert_eq!(queued(&next), 0);

    let moved = restarted(dir.path(), SessionKeyHandle::new(), "other.example");
    assert_eq!(moved.node_state("n", None), NodeIps::default());
    assert_eq!(moved.server_ips("n", (None, None)), (None, None));
}

#[test]
fn an_encrypted_profile_keeps_the_book_encrypted() {
    let dir = tempfile::tempdir().unwrap();
    let session = SessionKeyHandle::new();
    let fast = Argon2Params {
        mem_kib: 1024,
        iterations: 1,
        parallelism: 1,
    };
    session.set(SessionKey::generate("correct horse battery staple", fast).unwrap());
    record(&restarted(dir.path(), session.clone(), "proxy.example"));

    let raw = std::fs::read(dir.path().join(FILE)).unwrap();
    assert!(is_encrypted_bytes(&raw));
    let next = restarted(dir.path(), session, "proxy.example");
    assert_eq!(next.node_state("n", None).v4, Some(V4));
    let locked = restarted(dir.path(), SessionKeyHandle::new(), "proxy.example");
    assert_eq!(locked.node_state("n", None), NodeIps::default());
}
