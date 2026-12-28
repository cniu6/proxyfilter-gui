use super::*;
use crate::tun::stack::build_record_for_target;
use proxyfilter_core::{EngineMode, RuleAction, RuleSource, TelemetryStore};
use ring::aead;

fn len16(body: &[u8]) -> Vec<u8> {
    [&(body.len() as u16).to_be_bytes()[..], body].concat()
}

/// A ClientHello naming `host`, with `padding` bytes of another extension in
/// front of the name, as browsers with post-quantum keys send.
pub(crate) fn client_hello(host: Option<&str>, padding: usize) -> Vec<u8> {
    let mut exts = [&[0, 51][..], &len16(&vec![7; padding])].concat();
    if let Some(host) = host {
        let entry = [&[0][..], &len16(host.as_bytes())].concat();
        exts.extend([&[0, 0][..], &len16(&len16(&entry))].concat());
    }
    let mut body = vec![3, 3];
    body.extend([9; 32]);
    body.push(4);
    body.extend([1; 4]);
    body.extend(len16(&[0x13, 1]));
    body.extend([1, 0]);
    body.extend(len16(&exts));
    let mut hello = vec![1, 0];
    hello.extend(len16(&body));
    hello
}

fn records(hello: &[u8], size: usize) -> Vec<u8> {
    hello
        .chunks(size)
        .flat_map(|part| [&[0x16, 3, 1][..], &len16(part)].concat())
        .collect()
}

fn host(name: &str) -> Found {
    Found::Host(name.into())
}

#[test]
fn tls_names_are_found_however_the_hello_is_cut() {
    let hello = client_hello(Some("Api.Example.org"), 1_700);
    for size in [16_000, 700, 100] {
        let wire = records(&hello, size);
        assert_eq!(tcp_host(&wire), host("api.example.org"));
        for end in 0..wire.len() {
            assert_eq!(tcp_host(&wire[..end]), Found::More, "cut at {end}");
        }
    }
    assert_eq!(
        tcp_host(&records(&client_hello(None, 10), 500)),
        Found::Nothing
    );
    // An address, or junk, is not a name.
    for bad in ["203.0.113.5", "a b", "", "x..y", &"a".repeat(300)] {
        let wire = records(&client_hello(Some(bad), 0), 500);
        assert_eq!(tcp_host(&wire), Found::Nothing, "{bad}");
    }
}

#[test]
fn http_names_come_from_the_host_header() {
    let req = b"GET http://ignored/ HTTP/1.1\r\nAccept: */*\r\nhOsT: Www.Example.org:8080\r\n\r\n";
    assert_eq!(tcp_host(req), host("www.example.org"));
    assert_eq!(tcp_host(&req[..40]), Found::More);
    assert_eq!(tcp_host(b"PO"), Found::More);
    for nothing in [
        &b"GET / HTTP/1.0\r\nAccept: */*\r\n\r\n"[..],
        b"GET / HTTP/1.1\r\nHost: 10.0.0.1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: [2001:db8::1]:80\r\n\r\n",
        b"PRI * HTTP/2.0\r\n\r\n",
        b"SSH-2.0-OpenSSH_9.6\r\n",
        b"\x13BitTorrent protocol",
    ] {
        assert_eq!(tcp_host(nothing), Found::Nothing);
    }
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// Seal a client Initial packet carrying CRYPTO `frames`, padded to 1200 bytes.
pub(crate) fn initial(dcid: &[u8], number: u8, frames: &[(usize, &[u8])]) -> Vec<u8> {
    let two = |n: usize| (n as u16 | 0x4000).to_be_bytes();
    let keys = quic::v1_keys(dcid);
    let mut plain = vec![1]; // PING
    for (at, data) in frames {
        plain.push(6);
        plain.extend(two(*at));
        plain.extend(two(data.len()));
        plain.extend_from_slice(data);
    }
    plain.resize(plain.len().max(1_150), 0);
    let mut head = vec![0xc0, 0, 0, 0, 1, dcid.len() as u8];
    head.extend_from_slice(dcid);
    head.extend([0, 0]); // no source id, no token
    head.extend(two(1 + plain.len() + 16));
    let pn_at = head.len();
    head.push(number);
    let mut nonce = keys.iv;
    nonce[11] ^= number;
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &keys.key).unwrap());
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(&head),
        &mut plain,
    )
    .unwrap();
    let mut packet = [head, plain].concat();
    let mask = aead::quic::HeaderProtectionKey::new(&aead::quic::AES_128, &keys.hp)
        .unwrap()
        .new_mask(&packet[pn_at + 4..pn_at + 20])
        .unwrap();
    packet[0] ^= mask[0] & 0x0f;
    packet[pn_at] ^= mask[1];
    packet
}

#[test]
fn quic_keys_match_rfc_9001() {
    let keys = quic::v1_keys(&hex("8394c8f03e515708"));
    assert_eq!(keys.key.to_vec(), hex("1f369613dd76d5467730efcbe3b1a22d"));
    assert_eq!(keys.iv.to_vec(), hex("fa044b2f42a3fd3b46fb255c"));
    assert_eq!(keys.hp.to_vec(), hex("9f50449e04a0e810283a1e9933adedd2"));
}

#[test]
fn quic_names_survive_shuffled_frames_and_a_second_datagram() {
    let hello = client_hello(Some("video.example.org"), 1_300);
    let id = hex("8394c8f03e515708");
    let first = initial(&id, 0, &[(900, &hello[900..1_000]), (0, &hello[..900])]);
    let second = initial(&id, 1, &[(1_000, &hello[1_000..])]);
    assert_eq!(quic_host(std::slice::from_ref(&first)), Found::More);
    let both = [first.clone(), second.clone()];
    assert_eq!(quic_host(&both), host("video.example.org"));
    assert_eq!(
        quic_host(&[second, first.clone()]),
        host("video.example.org")
    );

    for not_quic in [&b""[..], b"\x12\x34 dns", &[0xff; 1_200]] {
        assert_eq!(quic_host(&[not_quic.to_vec()]), Found::Nothing);
    }
    // Damage anywhere is refused without panicking.
    for at in (0..first.len()).step_by(7) {
        let mut bad = first.clone();
        bad[at] ^= 0x55;
        let _ = quic_host(&[bad]);
        let _ = quic_host(&[first[..at].to_vec()]);
    }
}

#[tokio::test]
async fn read_host_returns_every_byte_it_took() {
    let wire = records(&client_hello(Some("a.example"), 0), 500);
    let (tx, mut rx) = mpsc::channel(8);
    tx.send(wire[..20].to_vec()).await.unwrap();
    tx.send(wire[20..].to_vec()).await.unwrap();
    let (found, taken) = read_host(&mut rx, 443).await;
    assert_eq!((found.as_deref(), taken), (Some("a.example"), wire));

    // A protocol where the server greets is not kept waiting.
    let begun = Instant::now();
    assert_eq!(read_host(&mut rx, 22).await, (None, vec![]));
    assert!(begun.elapsed() < Duration::from_millis(100));
    // An unknown one gets a short chance to speak first.
    assert_eq!(read_host(&mut rx, 9_999).await, (None, vec![]));
    assert!(begun.elapsed() < Duration::from_secs(2));
}

#[test]
fn tls13_coalesced_ccs_and_early_data_keep_sni_and_complete_no_ext_hello_returns_nothing() {
    // TLS 1.3 0-RTT / middlebox-compat coalesces ClientHello (0x16), ChangeCipherSpec (0x14),
    // and early ApplicationData (0x17) in the first flight.
    let mut flight = records(&client_hello(Some("early.example.org"), 32), 4096);
    flight.extend_from_slice(&[0x14, 0x03, 0x03, 0x00, 0x01, 0x01]);
    flight.extend_from_slice(&[0x17, 0x03, 0x03, 0x00, 0x04, 0xaa, 0xbb, 0xcc, 0xdd]);
    assert_eq!(tcp_host(&flight), host("early.example.org"));

    // RFC 5246 TLS 1.2 ClientHello without extensions omits the extensions length completely.
    // Because the handshake message is complete, it must return Nothing (not More, which stalls 2s).
    let mut body = vec![3, 3];
    body.extend([9; 32]);
    body.push(0); // empty session_id
    body.extend(len16(&[0x00, 0x2f]));
    body.extend([1, 0]); // compression_methods, no extensions field
    let mut no_ext_hello = vec![1, 0];
    no_ext_hello.extend(len16(&body));
    assert_eq!(tcp_host(&records(&no_ext_hello, 512)), Found::Nothing);

    // Complete ClientHello whose internal extension length overflows the message must also be Nothing.
    let mut bad_body = body;
    bad_body.extend([0, 8, 0, 21, 0, 99, 1, 2, 3, 4]);
    let mut bad_hello = vec![1, 0];
    bad_hello.extend(len16(&bad_body));
    assert_eq!(tcp_host(&records(&bad_hello, 512)), Found::Nothing);
}

fn listed_flow() -> (std::sync::Arc<TelemetryStore>, FlowGuard) {
    let store = std::sync::Arc::new(TelemetryStore::new());
    let addr = "192.0.2.7:443".parse().unwrap();
    let record = build_record_for_target(
        EngineMode::Tun,
        "tun-client",
        1,
        "app",
        "",
        TransportProtocol::Tcp,
        "192.0.2.1:5000".parse().unwrap(),
        None,
        addr,
        &MatchOutcome {
            rule_id: "default".into(),
            rule_name: "default".into(),
            rule_source: RuleSource::UdpGuard,
            action: RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: Default::default(),
            eval_ns: 0,
        },
        None,
    );
    let flow = store.begin_flow(record, 0, &RuleAction::Direct, true);
    (store, flow)
}

fn listed(store: &TelemetryStore) -> String {
    store.snapshot(1).recent_connections[0].dst_host.clone()
}

#[test]
fn a_listed_flow_takes_the_name_from_what_it_sends() {
    let hello = records(&client_hello(Some("www.example.org"), 1_700), 16_000);
    let http = |line: &str| format!("{line}\r\nHost: www.example.org\r\n\r\n").into_bytes();
    let ech = records(&client_hello(Some("cloudflare-ech.com"), 0), 500);
    for (sent, shown) in [
        (hello.clone(), "www.example.org"),
        (http("GET / HTTP/1.1"), "www.example.org"),
        // A request to an HTTP proxy names a site this connection does not go to.
        (http("CONNECT www.example.org:443 HTTP/1.1"), "192.0.2.7"),
        (http("GET http://www.example.org/ HTTP/1.1"), "192.0.2.7"),
        (ech, "192.0.2.7"),
        (b"SSH-2.0-client\r\n".to_vec(), "192.0.2.7"),
    ] {
        for size in [sent.len(), 100, 7] {
            let (store, flow) = listed_flow();
            let mut probe = NameProbe::new(&flow);
            sent.chunks(size).for_each(|part| probe.stream(&flow, part));
            assert_eq!(listed(&store), shown, "{size}: {sent:?}");
        }
    }
    // Only the first message is read.
    let (store, flow) = listed_flow();
    let mut probe = NameProbe::new(&flow);
    probe.stream(&flow, b"\x05\x01\x00");
    probe.stream(&flow, &hello);
    assert_eq!(listed(&store), "192.0.2.7");
}

#[test]
fn a_quic_hello_split_over_two_datagrams_names_its_flow() {
    let hello = client_hello(Some("quic.example.org"), 1_200);
    let (head, tail) = hello.split_at(600);
    let (store, flow) = listed_flow();
    let mut probe = NameProbe::new(&flow);
    probe.datagram(&flow, &initial(&[7; 8], 0, &[(0, head)]));
    assert_eq!(listed(&store), "192.0.2.7");
    probe.datagram(&flow, &initial(&[7; 8], 1, &[(600, tail)]));
    assert_eq!(listed(&store), "quic.example.org");
}
