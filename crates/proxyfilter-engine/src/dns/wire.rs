//! Minimal DNS wire codec: one-question queries, A/AAAA answers, response scan.
//! Every read is bounds-checked; compression pointers must point strictly
//! backwards and are hop-limited.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_AAAA: u16 = 28;
const TYPE_OPT: u16 = 41;
pub const TYPE_SVCB: u16 = 64;
pub const TYPE_HTTPS: u16 = 65;
pub const CLASS_IN: u16 = 1;

pub const RCODE_OK: u8 = 0;
pub const RCODE_FORMERR: u8 = 1;
pub const RCODE_SERVFAIL: u8 = 2;
pub const RCODE_NXDOMAIN: u8 = 3;
pub const RCODE_NOTIMP: u8 = 4;
pub const RCODE_REFUSED: u8 = 5;

const MAX_POINTER_HOPS: u32 = 16;
const MAX_ANSWERS: u16 = 128;
/// UDP reply size every client takes without saying so (RFC 1035 §4.2.1).
const MIN_UDP_REPLY: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    Truncated,
    BadName,
    PointerLoop,
}

/// A query that cannot be served. `id` is `None` when not even an ID exists,
/// in which case the datagram is dropped without a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reject {
    pub id: Option<u16>,
    pub rcode: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub id: u16,
    pub recursion_desired: bool,
    /// Name as sent (case preserved for the echoed question).
    pub raw_name: String,
    /// Lower-cased, without the trailing dot.
    pub name: String,
    pub qtype: u16,
    pub qclass: u16,
}

fn be16(buf: &[u8], at: usize) -> Result<u16, WireError> {
    buf.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or(WireError::Truncated)
}

fn be32(buf: &[u8], at: usize) -> Result<u32, WireError> {
    buf.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(WireError::Truncated)
}

fn valid_label_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Read a host name starting at `start`. Returns the dotted name (no trailing
/// dot) and the offset just after the name in the *original* position.
pub fn read_name(buf: &[u8], start: usize) -> Result<(String, usize), WireError> {
    let mut pos = start;
    let mut resume = None;
    let mut hops = 0;
    let mut total = 0usize;
    let mut out = String::new();
    loop {
        let len = *buf.get(pos).ok_or(WireError::Truncated)? as usize;
        match len & 0xC0 {
            0x00 if len == 0 => {
                pos += 1;
                break;
            }
            0x00 => {
                let label = buf
                    .get(pos + 1..pos + 1 + len)
                    .ok_or(WireError::Truncated)?;
                total += len + 1;
                if total > 254 || !label.iter().copied().all(valid_label_byte) {
                    return Err(WireError::BadName);
                }
                if !out.is_empty() {
                    out.push('.');
                }
                out.extend(label.iter().map(|&b| b as char));
                pos += 1 + len;
            }
            0xC0 => {
                let low = *buf.get(pos + 1).ok_or(WireError::Truncated)? as usize;
                let target = ((len & 0x3F) << 8) | low;
                resume.get_or_insert(pos + 2);
                hops += 1;
                if hops > MAX_POINTER_HOPS || target >= pos {
                    return Err(WireError::PointerLoop);
                }
                if target < 12 {
                    return Err(WireError::BadName);
                }
                pos = target;
            }
            _ => return Err(WireError::BadName),
        }
    }
    Ok((out, resume.unwrap_or(pos)))
}

/// Advance over a name without validating label bytes (answer sections).
fn skip_name(buf: &[u8], mut pos: usize) -> Result<usize, WireError> {
    loop {
        let len = *buf.get(pos).ok_or(WireError::Truncated)? as usize;
        match len & 0xC0 {
            0x00 if len == 0 => return Ok(pos + 1),
            0x00 => pos += 1 + len,
            0xC0 => {
                buf.get(pos + 1).ok_or(WireError::Truncated)?;
                return Ok(pos + 2);
            }
            _ => return Err(WireError::BadName),
        }
    }
}

pub fn encode_name(name: &str) -> Option<Vec<u8>> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let mut out = Vec::with_capacity(name.len() + 2);
    if !name.is_empty() {
        for label in name.split('.') {
            if label.is_empty() || label.len() > 63 {
                return None;
            }
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
    }
    out.push(0);
    (out.len() <= 255).then_some(out)
}

pub fn parse_query(buf: &[u8]) -> Result<Query, Reject> {
    let id = be16(buf, 0).ok().map(Some).ok_or(Reject {
        id: None,
        rcode: RCODE_FORMERR,
    })?;
    let reject = |rcode| Reject { id, rcode };
    if buf.len() < 12 {
        return Err(reject(RCODE_FORMERR));
    }
    let flags = be16(buf, 2).map_err(|_| reject(RCODE_FORMERR))?;
    if flags & 0x8000 != 0 {
        // A response is never answered; that would invite reflection loops.
        return Err(Reject {
            id: None,
            rcode: RCODE_FORMERR,
        });
    }
    if (flags >> 11) & 0xF != 0 {
        return Err(reject(RCODE_NOTIMP));
    }
    if be16(buf, 4).map_err(|_| reject(RCODE_FORMERR))? != 1 {
        return Err(reject(RCODE_FORMERR));
    }
    let (raw_name, next) = read_name(buf, 12).map_err(|_| reject(RCODE_FORMERR))?;
    let qtype = be16(buf, next).map_err(|_| reject(RCODE_FORMERR))?;
    let qclass = be16(buf, next + 2).map_err(|_| reject(RCODE_FORMERR))?;
    Ok(Query {
        id: id.unwrap_or_default(),
        recursion_desired: flags & 0x0100 != 0,
        name: raw_name.to_ascii_lowercase(),
        raw_name,
        qtype,
        qclass,
    })
}

fn header(id: u16, rd: bool, rcode: u8, questions: u16, answers: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&id.to_be_bytes());
    let flags = 0x8000 | (u16::from(rd) << 8) | 0x0080 | u16::from(rcode & 0xF);
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&questions.to_be_bytes());
    out.extend_from_slice(&answers.to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    out
}

/// Answer built from a parsed query. `answers` are address records; an empty
/// list with `RCODE_OK` is NODATA.
pub fn build_response(query: &Query, rcode: u8, answers: &[IpAddr], ttl: u32) -> Vec<u8> {
    let mut out = header(
        query.id,
        query.recursion_desired,
        rcode,
        1,
        answers.len().min(usize::from(MAX_ANSWERS)) as u16,
    );
    out.extend_from_slice(&encode_name(&query.raw_name).unwrap_or_else(|| vec![0]));
    out.extend_from_slice(&query.qtype.to_be_bytes());
    out.extend_from_slice(&query.qclass.to_be_bytes());
    for ip in answers.iter().take(usize::from(MAX_ANSWERS)) {
        out.extend_from_slice(&[0xC0, 0x0C]);
        let (ty, data): (u16, Vec<u8>) = match ip {
            IpAddr::V4(v4) => (TYPE_A, v4.octets().to_vec()),
            IpAddr::V6(v6) => (TYPE_AAAA, v6.octets().to_vec()),
        };
        out.extend_from_slice(&ty.to_be_bytes());
        out.extend_from_slice(&CLASS_IN.to_be_bytes());
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(&data);
    }
    out
}

/// Header-only error reply for a query we could not parse.
pub fn error_response(id: u16, rcode: u8) -> Vec<u8> {
    header(id, false, rcode, 0, 0)
}

/// Build an RFC 1035 `REFUSED` reply for a client DNS query so local resolvers
/// back off instead of retrying silently dropped packets in a tight loop.
/// Returns `None` for responses (`QR=1`) or packets too short to hold a header ID.
pub fn build_refused(packet: &[u8]) -> Option<Vec<u8>> {
    match parse_query(packet) {
        Ok(query) => Some(build_response(&query, RCODE_REFUSED, &[], 0)),
        Err(reject) => reject.id.map(|id| error_response(id, RCODE_REFUSED)),
    }
}

pub fn build_query(id: u16, name: &str, qtype: u16) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(32);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&encode_name(name)?);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    Some(out)
}

pub fn response_id(buf: &[u8]) -> Option<u16> {
    be16(buf, 0).ok()
}

pub fn is_truncated(buf: &[u8]) -> bool {
    be16(buf, 2).is_ok_and(|f| f & 0x0200 != 0)
}

/// Largest UDP reply the sender of `query` takes: what its EDNS record says,
/// never less than 512 bytes.
fn udp_reply_limit(query: &[u8]) -> usize {
    let announced = || -> Result<Option<u16>, WireError> {
        let mut pos = 12;
        for _ in 0..be16(query, 4)? {
            pos = skip_name(query, pos)? + 4;
        }
        let records = [6, 8, 10].into_iter().try_fold(0u32, |sum, at| {
            be16(query, at).map(|count| sum + u32::from(count))
        })?;
        for _ in 0..records {
            pos = skip_name(query, pos)?;
            if be16(query, pos)? == TYPE_OPT {
                return be16(query, pos + 2).map(Some);
            }
            pos += 10 + usize::from(be16(query, pos + 8)?);
        }
        Ok(None)
    };
    let announced = announced().ok().flatten().unwrap_or_default();
    usize::from(announced).max(MIN_UDP_REPLY)
}

/// `reply` as it may leave over UDP. A longer one than the client takes would
/// arrive cut off; the question alone, marked as truncated, makes the client
/// ask again over TCP, where the whole answer fits.
pub fn fit_udp(query: &[u8], mut reply: Vec<u8>) -> Vec<u8> {
    if reply.len() <= udp_reply_limit(query) {
        return reply;
    }
    let question = match be16(&reply, 4) {
        Ok(1) => skip_name(&reply, 12).ok().map(|end| end + 4),
        _ => None,
    };
    let question = question.filter(|end| *end <= reply.len());
    reply.truncate(question.unwrap_or(12));
    reply[2] |= 0x02;
    reply[4..12].fill(0);
    reply[5] = u8::from(question.is_some());
    reply
}

pub fn is_response(buf: &[u8]) -> bool {
    be16(buf, 2).is_ok_and(|f| f & 0x8000 != 0)
}

/// Verify that a response echoes the single question (QNAME case-insensitively,
/// QTYPE, QCLASS) sent in `query`.
pub fn matches_question(resp: &[u8], query: &[u8]) -> bool {
    if resp.len() < 12 || query.len() < 12 {
        return false;
    }
    if be16(resp, 4).ok() != Some(1) || be16(query, 4).ok() != Some(1) {
        return false;
    }
    let (Ok((qname, q_end)), Ok((rname, r_end))) = (read_name(query, 12), read_name(resp, 12))
    else {
        return false;
    };
    if !qname.eq_ignore_ascii_case(&rname) {
        return false;
    }
    be16(query, q_end).ok() == be16(resp, r_end).ok()
        && be16(query, q_end + 2).ok() == be16(resp, r_end + 2).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Answers {
    pub rcode: u8,
    pub addrs: Vec<IpAddr>,
}

/// Collect A/AAAA records from a response (CNAME chains are skipped over).
pub fn parse_response_addrs(buf: &[u8]) -> Result<Answers, WireError> {
    if buf.len() < 12 {
        return Err(WireError::Truncated);
    }
    let rcode = (be16(buf, 2)? & 0xF) as u8;
    let questions = be16(buf, 4)?;
    let answers = be16(buf, 6)?.min(MAX_ANSWERS);
    let mut pos = 12;
    for _ in 0..questions {
        pos = skip_name(buf, pos)? + 4;
        if pos > buf.len() {
            return Err(WireError::Truncated);
        }
    }
    let mut addrs = Vec::new();
    for _ in 0..answers {
        pos = skip_name(buf, pos)?;
        let ty = be16(buf, pos)?;
        let _ttl = be32(buf, pos + 4)?;
        let len = usize::from(be16(buf, pos + 8)?);
        let data = buf
            .get(pos + 10..pos + 10 + len)
            .ok_or(WireError::Truncated)?;
        match (ty, len) {
            (TYPE_A, 4) => addrs.push(IpAddr::V4(Ipv4Addr::new(
                data[0], data[1], data[2], data[3],
            ))),
            (TYPE_AAAA, 16) => {
                let mut octets = [0u8; 16];
                octets.copy_from_slice(data);
                addrs.push(IpAddr::V6(Ipv6Addr::from(octets)));
            }
            _ => {}
        }
        pos += 10 + len;
    }
    Ok(Answers { rcode, addrs })
}

/// `d.c.b.a.in-addr.arpa` -> `a.b.c.d`.
pub fn ptr_ipv4(name: &str) -> Option<Ipv4Addr> {
    let stem = name.strip_suffix(".in-addr.arpa")?;
    let parts: Vec<u8> = stem
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match parts[..] {
        [d, c, b, a] => Some(Ipv4Addr::new(a, b, c, d)),
        _ => None,
    }
}

/// Extract an IPv6 address from a `*.ip6.arpa` reverse-lookup name.
pub fn ptr_ipv6(name: &str) -> Option<Ipv6Addr> {
    let stem = name.strip_suffix(".ip6.arpa")?;
    let mut nibbles = [0u8; 32];
    let mut count = 0usize;
    for part in stem.split('.') {
        if count >= 32 || part.len() != 1 {
            return None;
        }
        let b = part.as_bytes()[0];
        nibbles[count] = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        count += 1;
    }
    if count != 32 {
        return None;
    }
    let mut octets = [0u8; 16];
    for i in 0..16 {
        let hi = nibbles[31 - i * 2];
        let lo = nibbles[30 - i * 2];
        octets[i] = (hi << 4) | lo;
    }
    Some(Ipv6Addr::from(octets))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query_bytes(name: &str, qtype: u16) -> Vec<u8> {
        build_query(0x1234, name, qtype).unwrap()
    }

    #[test]
    fn parses_basic_query_and_lowercases() {
        let q = parse_query(&query_bytes("WWW.Example.COM", TYPE_A)).unwrap();
        assert_eq!(q.id, 0x1234);
        assert_eq!(q.name, "www.example.com");
        assert_eq!(q.raw_name, "WWW.Example.COM");
        assert_eq!((q.qtype, q.qclass), (TYPE_A, CLASS_IN));
        assert!(q.recursion_desired);
    }

    #[test]
    fn response_roundtrips_through_scanner() {
        let q = parse_query(&query_bytes("a.test", TYPE_A)).unwrap();
        let ips: Vec<IpAddr> = vec!["198.18.0.5".parse().unwrap(), "fd00::9".parse().unwrap()];
        let resp = build_response(&q, RCODE_OK, &ips, 30);
        let parsed = parse_response_addrs(&resp).unwrap();
        assert_eq!(parsed.addrs, ips);
        assert_eq!(parsed.rcode, 0);
        assert_eq!(response_id(&resp), Some(0x1234));
        assert!(is_response(&resp));
    }

    #[test]
    fn compression_pointer_in_answer_name_is_followed() {
        // Question "a.test", answer name is a pointer to offset 12 (as built).
        let q = parse_query(&query_bytes("a.test", TYPE_A)).unwrap();
        let resp = build_response(&q, RCODE_OK, &["1.2.3.4".parse().unwrap()], 1);
        assert_eq!(&resp[resp.len() - 16..resp.len() - 14], &[0xC0, 0x0C]);
        assert_eq!(read_name(&resp, 12).unwrap().0, "a.test");
        assert_eq!(read_name(&resp, resp.len() - 16).unwrap().0, "a.test");
    }

    #[test]
    fn pointer_loops_and_forward_pointers_are_rejected() {
        let mut buf = vec![0u8; 12];
        buf.extend_from_slice(&[0xC0, 12]); // points at itself
        assert_eq!(read_name(&buf, 12), Err(WireError::PointerLoop));
        let mut fwd = vec![0u8; 12];
        fwd.extend_from_slice(&[0xC0, 20, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(read_name(&fwd, 12), Err(WireError::PointerLoop));
        // A chain of valid backward pointers longer than the hop limit.
        let mut chain = vec![0u8; 12];
        chain.extend_from_slice(&[1, b'a', 0]);
        let mut prev = 12u16;
        for _ in 0..40 {
            let at = chain.len() as u16;
            chain.extend_from_slice(&[0xC0 | (prev >> 8) as u8, (prev & 0xFF) as u8]);
            prev = at;
        }
        assert_eq!(
            read_name(&chain, prev as usize),
            Err(WireError::PointerLoop)
        );
        // A compression pointer targeting inside the 12-byte DNS header must be rejected.
        let mut into_hdr = vec![
            0x01, b'a', 0x00, 0x00, 0x01, b'x', 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        into_hdr.extend_from_slice(&[0xC0, 0x04]);
        assert!(read_name(&into_hdr, 12).is_err());
    }

    #[test]
    fn malformed_and_truncated_queries() {
        assert_eq!(parse_query(&[]).unwrap_err().id, None);
        assert_eq!(parse_query(&[1]).unwrap_err().id, None);
        let short = parse_query(&[0xAB, 0xCD, 0, 0]).unwrap_err();
        assert_eq!((short.id, short.rcode), (Some(0xABCD), RCODE_FORMERR));
        let full = query_bytes("example.com", TYPE_A);
        for cut in 12..full.len() {
            assert!(parse_query(&full[..cut]).is_err(), "cut at {cut}");
        }
        // Response bit set: silently dropped.
        let mut resp = full.clone();
        resp[2] |= 0x80;
        assert_eq!(parse_query(&resp).unwrap_err().id, None);
        // Two questions and non-zero opcode.
        let mut two = full.clone();
        two[5] = 2;
        assert_eq!(parse_query(&two).unwrap_err().rcode, RCODE_FORMERR);
        let mut op = full.clone();
        op[2] |= 0x10;
        assert_eq!(parse_query(&op).unwrap_err().rcode, RCODE_NOTIMP);
        // Over-long label and illegal characters.
        let mut bad = full.clone();
        bad[12] = 64;
        assert!(parse_query(&bad).is_err());
        let mut chars = full;
        chars[13] = b'!';
        assert!(parse_query(&chars).is_err());
    }

    #[test]
    fn truncated_responses_do_not_panic() {
        let q = parse_query(&query_bytes("a.test", TYPE_A)).unwrap();
        let resp = build_response(&q, RCODE_OK, &["1.2.3.4".parse().unwrap()], 1);
        for cut in 0..resp.len() {
            let _ = parse_response_addrs(&resp[..cut]);
        }
        assert!(parse_response_addrs(&resp[..resp.len() - 1]).is_err());
    }

    #[test]
    fn a_reply_too_long_for_udp_asks_for_tcp_instead() {
        let plain = query_bytes("big.example", TYPE_A);
        let query = parse_query(&plain).unwrap();
        let many: Vec<IpAddr> = (0..100u8).map(|n| [10, 0, 0, n].into()).collect();
        let long = build_response(&query, RCODE_OK, &many, 60);
        assert!(long.len() > 1_232);

        let cut = fit_udp(&plain, long.clone());
        assert!(is_truncated(&cut) && is_response(&cut));
        assert!(matches_question(&cut, &plain));
        assert_eq!(cut.len(), plain.len());
        assert_eq!(response_id(&cut), Some(query.id));
        assert!(parse_response_addrs(&cut).unwrap().addrs.is_empty());

        // The same query from a client that says how much it takes.
        let with_edns = |size: u16| {
            let mut asked = plain.clone();
            asked[11] = 1;
            asked.extend_from_slice(&[0, 0, 41]);
            asked.extend_from_slice(&size.to_be_bytes());
            asked.extend_from_slice(&[0; 6]);
            asked
        };
        assert_eq!(fit_udp(&with_edns(4_096), long.clone()), long);
        assert!(is_truncated(&fit_udp(&with_edns(1_232), long.clone())));
        // An absurdly small size still means 512.
        let short = build_response(&query, RCODE_OK, &many[..20], 60);
        assert!(short.len() < 512);
        assert_eq!(fit_udp(&with_edns(0), short.clone()), short);

        // Nothing a client or a server sends can make it panic.
        for end in 0..plain.len() {
            let _ = fit_udp(&plain[..end], long.clone());
        }
        let cut = fit_udp(&plain, vec![0xff; 600]);
        assert_eq!((cut.len(), &cut[4..]), (12, &[0u8; 8][..]));
    }

    #[test]
    fn encode_name_limits_and_ptr_names() {
        assert_eq!(encode_name("").unwrap(), vec![0]);
        assert!(encode_name(&"a".repeat(64)).is_none());
        assert!(encode_name("a..b").is_none());
        assert_eq!(
            ptr_ipv4("5.0.18.198.in-addr.arpa"),
            Some("198.18.0.5".parse().unwrap())
        );
        assert_eq!(ptr_ipv4("1.2.3.in-addr.arpa"), None);
        assert_eq!(ptr_ipv4("example.com"), None);
        assert_eq!(
            ptr_ipv6("1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.6.7.8.9.a.b.c.d.e.f.d.f.ip6.arpa"),
            Some("fdfe:dcba:9876::1".parse().unwrap())
        );
        assert_eq!(ptr_ipv6("1.2.3.ip6.arpa"), None);
    }

    #[test]
    fn build_refused_answers_queries_and_skips_responses() {
        let query = build_query(0x1234, "example.com", TYPE_A).unwrap();
        let refused = build_refused(&query).expect("refused reply");
        assert_eq!(response_id(&refused), Some(0x1234));
        assert_eq!(refused[3] & 0x0F, RCODE_REFUSED);
        assert_eq!(refused[2] & 0x80, 0x80);

        // Truncated packet with a header ID gets a header-only REFUSED reply.
        let truncated = [0xab, 0xcd, 0x01, 0x00];
        let short = build_refused(&truncated).expect("header-only refused");
        assert_eq!(response_id(&short), Some(0xabcd));
        assert_eq!(short[3] & 0x0F, RCODE_REFUSED);

        // Responses (QR=1) and <2-byte packets must never be answered.
        assert!(build_refused(&refused).is_none());
        assert!(build_refused(&[0x01]).is_none());
        assert!(build_refused(&[]).is_none());
    }
}
