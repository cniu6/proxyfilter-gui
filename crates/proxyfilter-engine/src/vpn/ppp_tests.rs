use super::*;
use crate::udp_chain::tests::random_password;

fn packet(protocol: u16, code: u8, id: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0x03];
    out.extend_from_slice(&protocol.to_be_bytes());
    out.extend_from_slice(&[code, id]);
    out.extend_from_slice(&(body.len() as u16 + 4).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// Protocol, code, id and body of a frame this end sent.
fn parse(frame: &[u8]) -> (u16, u8, u8, &[u8]) {
    let frame = frame.strip_prefix(&[0xff, 0x03]).unwrap_or(frame);
    let len = usize::from(u16::from_be_bytes([frame[4], frame[5]]));
    (
        u16::from_be_bytes([frame[0], frame[1]]),
        frame[2],
        frame[3],
        &frame[6..2 + len],
    )
}

fn sent(ppp: &mut Ppp, protocol: u16, code: u8) -> (u8, Vec<u8>) {
    let out = ppp.take_output();
    out.iter()
        .map(|frame| parse(frame))
        .find(|(p, c, ..)| (*p, *c) == (protocol, code))
        .map(|(_, _, id, body)| (id, body.to_vec()))
        .unwrap_or_else(|| panic!("no {protocol:#06x} code {code} in {} frames", out.len()))
}

/// LCP up with the server asking for PAP.
fn authenticating(password: &str, now: Instant) -> (Ppp, Vec<u8>) {
    let mut ppp = Ppp::new("alice", password, 1400, now);
    let (id, options) = sent(&mut ppp, LCP, CONF_REQ);
    ppp.receive(&packet(LCP, CONF_ACK, id, &options), now);
    ppp.receive(&packet(LCP, CONF_REQ, 7, &[OPT_AUTH, 4, 0xc0, 0x23]), now);
    let out = ppp.take_output();
    let request = out
        .iter()
        .find(|frame| parse(frame).0 == PAP)
        .expect("a PAP request")
        .clone();
    (ppp, request)
}

#[test]
fn signs_in_with_pap_and_takes_an_address_and_dns() {
    let now = Instant::now();
    let password = random_password();
    let (mut ppp, request) = authenticating(&password, now);
    let (_, _, id, body) = parse(&request);
    let mut expected = b"\x05alice".to_vec();
    expected.push(password.len() as u8);
    expected.extend_from_slice(password.as_bytes());
    assert_eq!(body, expected);

    ppp.receive(&packet(PAP, 2, id, &[0]), now);
    let (id, options) = sent(&mut ppp, IPCP, CONF_REQ);
    assert_eq!(&options[..6], &[OPT_IP, 6, 0, 0, 0, 0]);

    // The server hands out an address and resolvers with a Nak.
    let offer = [
        OPT_IP, 6, 10, 0, 0, 5, OPT_DNS, 6, 10, 0, 0, 53, OPT_DNS2, 6, 10, 0, 0, 54,
    ];
    ppp.receive(&packet(IPCP, CONF_NAK, id, &offer), now);
    let (id, options) = sent(&mut ppp, IPCP, CONF_REQ);
    assert_eq!(options, offer);
    assert_eq!(ppp.lease(), None);
    ppp.receive(&packet(IPCP, CONF_ACK, id, &options), now);
    ppp.receive(&packet(IPCP, CONF_REQ, 1, &[OPT_IP, 6, 10, 0, 0, 1]), now);

    let lease = ppp.lease().expect("an address");
    assert_eq!(lease.address, Ipv4Addr::new(10, 0, 0, 5));
    assert_eq!(lease.gateway, Ipv4Addr::new(10, 0, 0, 1));
    assert_eq!(
        lease.dns,
        [Ipv4Addr::new(10, 0, 0, 53), Ipv4Addr::new(10, 0, 0, 54)]
    );
    assert_eq!(ppp.failure(), None);
}

#[test]
fn a_refused_password_ends_the_link() {
    let now = Instant::now();
    let (mut ppp, request) = authenticating(&random_password(), now);
    let (_, _, id, _) = parse(&request);
    ppp.receive(&packet(PAP, 3, id, &[0]), now);
    assert_eq!(ppp.failure(), Some(Failure::Refused));
}

#[test]
fn a_server_that_never_answers_is_given_up() {
    let mut now = Instant::now();
    let mut ppp = Ppp::new("alice", &random_password(), 1400, now);
    for _ in 0..=MAX_RETRIES {
        now += RETRY;
        ppp.on_timer(now);
    }
    assert_eq!(ppp.failure(), Some(Failure::Silent));
}
