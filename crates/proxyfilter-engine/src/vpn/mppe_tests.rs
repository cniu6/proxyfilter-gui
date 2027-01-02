use super::*;

fn hex<const N: usize>(text: &str) -> [u8; N] {
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex");
    }
    out
}

/// RFC 3079, section 3.5.3: 128-bit keys from the sign-in of RFC 2759's
/// example. The document lists the server's send key, which is what the
/// client receives with.
#[test]
fn derives_the_published_keys() {
    // The RFC's password, which is public test data.
    let password: String = ["client", "Pass"].concat();
    let response = hex::<24>("82309ecd8d708b5ea08faa3981cd83544233114a3d85d6df");
    let (_, receive) = start_keys(&password, &response);
    assert_eq!(receive, hex("8b7cdc149b993a1ba118cb153f56dccb"));
    let mut direction = Direction::new(receive);
    assert_eq!(direction.key, hex("405cb2247a7956e6e211007ae27b22d4"));
    let mut message = *b"test message";
    direction.rc4.apply(&mut message);
    assert_eq!(message, hex("81848317df68846272fb5abe"));
}

fn pair(stateless: bool) -> (Sender, Receiver) {
    let start: [u8; 16] = ring::rand::generate(&ring::rand::SystemRandom::new())
        .expect("random")
        .expose();
    (
        Sender::new(start, stateless),
        Receiver::new(start, stateless),
    )
}

fn plain(opened: Opened) -> Option<Vec<u8>> {
    match opened {
        Opened::Plain(data) => Some(data),
        _ => None,
    }
}

#[test]
fn stateless_mode_survives_lost_and_late_packets() {
    let (mut sender, mut receiver) = pair(true);
    let packets: Vec<Vec<u8>> = (0..600u32)
        .map(|i| sender.seal(0x21, &i.to_be_bytes()))
        .collect();
    let expect = |i: u32| {
        let mut out = vec![0, 0x21];
        out.extend_from_slice(&i.to_be_bytes());
        Some(out)
    };
    assert_eq!(plain(receiver.open(&packets[0])), expect(0));
    assert_eq!(plain(receiver.open(&packets[5])), expect(5));
    // One that comes late, or twice, is dropped.
    assert_eq!(plain(receiver.open(&packets[3])), None);
    assert_eq!(plain(receiver.open(&packets[5])), None);
    // A jump larger than the stateless cap is rejected.
    assert_eq!(plain(receiver.open(&packets[599])), None);
    assert_eq!(plain(receiver.open(&packets[130])), expect(130));
}

#[test]
fn stateful_mode_asks_for_a_reset_after_a_loss() {
    let (mut sender, mut receiver) = pair(false);
    for i in 0..600u32 {
        let packet = sender.seal(0x21, &i.to_be_bytes());
        assert!(plain(receiver.open(&packet)).is_some(), "packet {i}");
    }
    let _lost = sender.seal(0x21, b"gone");
    let next = sender.seal(0x21, b"next");
    assert!(matches!(receiver.open(&next), Opened::Lost));
    let still = sender.seal(0x21, b"still");
    assert!(matches!(receiver.open(&still), Opened::Lost));
    sender.reset();
    let fresh = sender.seal(0x21, b"fresh");
    assert_eq!(plain(receiver.open(&fresh)), Some(b"\0\x21fresh".to_vec()));
    let after = sender.seal(0x21, b"after");
    assert_eq!(plain(receiver.open(&after)), Some(b"\0\x21after".to_vec()));
}
