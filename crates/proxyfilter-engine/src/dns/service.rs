//! DNS answering logic: FakeIP allocation, forwarding and real resolution.

use super::node::Cache;
use super::pool::{FakePool, PoolStats};
use super::transport;
use super::wire::{self, Query};
use crate::tun::device::OutboundGuard;
use anyhow::{ensure, Context, Result};
use proxyfilter_core::{DnsServerConfig, DnsServerMode, DnsUpstream};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// TTL placed on FakeIP answers. Short so clients re-ask and refresh the mapping.
const FAKE_TTL: u32 = 30;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Counters {
    queries: AtomicU64,
    fake_answers: AtomicU64,
    forwarded: AtomicU64,
    nodata: AtomicU64,
    malformed: AtomicU64,
    upstream_errors: AtomicU64,
    fail_closed: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DnsStats {
    pub queries: u64,
    pub fake_answers: u64,
    pub forwarded: u64,
    pub nodata: u64,
    pub malformed: u64,
    pub upstream_errors: u64,
    /// Flows refused because their fake address had no live mapping.
    pub fail_closed: u64,
    pub pool: PoolStats,
}

/// What a flow's destination address means to the resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeLookup {
    /// Not a FakeIP address; route by IP as usual.
    NotFake,
    /// Restored original domain; rules and upstream proxies use this.
    Domain(String),
    /// Inside the pool but unmapped or expired: drop, never leak.
    Unmapped,
}

pub struct DnsService {
    mode: DnsServerMode,
    pool: FakePool,
    resolvers: Vec<DnsUpstream>,
    /// Plain servers that may look up a DoH server written as a name.
    bootstrap: Vec<SocketAddr>,
    cache: Cache,
    /// None follows whichever capture engine is running.
    guard: Option<OutboundGuard>,
    timeout: Duration,
    counters: Counters,
}

/// Names that must keep resolving for real even in FakeIP mode, and that a
/// proxy or the local network is left to answer.
pub(super) fn public_name(name: &str) -> bool {
    let trimmed = name.trim().trim_end_matches('.');
    let Some((prefix, last)) = trimmed.rsplit_once('.') else {
        return false;
    };
    if prefix.is_empty() || last.is_empty() {
        return false;
    }
    !(last.bytes().all(|b| b.is_ascii_digit())
        || last.eq_ignore_ascii_case("local")
        || last.eq_ignore_ascii_case("localhost")
        || last.eq_ignore_ascii_case("arpa")
        || last.eq_ignore_ascii_case("internal")
        || last.eq_ignore_ascii_case("lan"))
}

pub(super) enum LocalDecision {
    Answered(Option<Vec<u8>>),
    Forward(Query),
}

impl DnsService {
    pub fn new(cfg: &DnsServerConfig, ipv6: bool, guard: OutboundGuard) -> Result<Self> {
        cfg.validate()?;
        let v6 = ipv6.then(|| cfg.pool_v6()).transpose()?;
        let pool = FakePool::new(
            cfg.pool_v4()?,
            v6,
            cfg.max_mappings as usize,
            Duration::from_secs(u64::from(cfg.mapping_ttl_secs)),
        )?;
        let bootstrap: Vec<SocketAddr> = cfg
            .resolvers()
            .into_iter()
            .filter(|r| !pool.contains(r.ip()) && !(cfg.doh && cfg.doh_only))
            .collect();
        // Hostname-based DoH servers require at least one plain bootstrap
        // upstream so they never fall back to unguarded OS DNS.
        let resolvers: Vec<DnsUpstream> = cfg
            .servers()
            .into_iter()
            .filter(|r| r.ip().is_none_or(|ip| !pool.contains(ip)))
            .filter(|r| r.ip().is_some() || !bootstrap.is_empty())
            .collect();
        ensure!(
            !resolvers.is_empty() || !cfg.in_use(),
            "内置 DNS 没有可用的上游"
        );
        Ok(Self {
            mode: cfg.mode,
            pool,
            resolvers,
            bootstrap,
            cache: Cache::default(),
            guard: Some(guard),
            timeout: UPSTREAM_TIMEOUT,
            counters: Counters::default(),
        })
    }

    /// Protect sockets with the guard of whatever capture engine is running
    /// when the query is sent.
    pub(super) fn following_guard(mut self) -> Self {
        self.guard = None;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Whether ip lies inside a FakeIP pool (mapped or not).
    pub fn owns(&self, ip: IpAddr) -> bool {
        self.mode == DnsServerMode::FakeIp && self.pool.contains(ip)
    }

    /// Whether `ip` is the pool's reserved TUN adapter address (`.1` / `::1`).
    pub fn is_gateway(&self, ip: IpAddr) -> bool {
        self.mode == DnsServerMode::FakeIp && self.pool.is_gateway(ip)
    }

    pub fn mode(&self) -> DnsServerMode {
        self.mode
    }

    pub fn stats(&self) -> DnsStats {
        let c = &self.counters;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        DnsStats {
            queries: get(&c.queries),
            fake_answers: get(&c.fake_answers),
            forwarded: get(&c.forwarded),
            nodata: get(&c.nodata),
            malformed: get(&c.malformed),
            upstream_errors: get(&c.upstream_errors),
            fail_closed: get(&c.fail_closed),
            pool: self.pool.stats(),
        }
    }

    /// Classify a flow destination. Unmapped addresses inside the pool are
    /// counted as fail-closed refusals.
    pub fn classify(&self, ip: IpAddr) -> FakeLookup {
        if self.mode != DnsServerMode::FakeIp || !self.pool.contains(ip) {
            return FakeLookup::NotFake;
        }
        match self.pool.lookup(ip) {
            Some(domain) => FakeLookup::Domain(domain),
            None => {
                self.counters.fail_closed.fetch_add(1, Ordering::Relaxed);
                FakeLookup::Unmapped
            }
        }
    }

    fn answer(&self, query: &Query, rcode: u8, ips: &[IpAddr]) -> Vec<u8> {
        wire::build_response(query, rcode, ips, FAKE_TTL)
    }

    fn nodata(&self, query: &Query) -> Vec<u8> {
        self.counters.nodata.fetch_add(1, Ordering::Relaxed);
        self.answer(query, wire::RCODE_OK, &[])
    }

    /// Synchronous fast path for in-memory answers (FakeIP, NODATA, malformed,
    /// non-IN, PTR-in-pool). Avoids spawning an async task per UDP datagram.
    pub(super) fn handle_local(&self, packet: &[u8]) -> LocalDecision {
        self.counters.queries.fetch_add(1, Ordering::Relaxed);
        let query = match wire::parse_query(packet) {
            Ok(q) => q,
            Err(reject) => {
                self.counters.malformed.fetch_add(1, Ordering::Relaxed);
                return LocalDecision::Answered(
                    reject.id.map(|id| wire::error_response(id, reject.rcode)),
                );
            }
        };
        if query.qclass != wire::CLASS_IN {
            return LocalDecision::Answered(Some(self.answer(&query, wire::RCODE_REFUSED, &[])));
        }
        let fake_mode = self.mode == DnsServerMode::FakeIp;
        match query.qtype {
            wire::TYPE_HTTPS | wire::TYPE_SVCB => {
                LocalDecision::Answered(Some(self.nodata(&query)))
            }
            // RFC 8482 / FakeIP hygiene: never forward ANY queries upstream in FakeIP mode.
            255 if fake_mode => {
                LocalDecision::Answered(Some(self.answer(&query, wire::RCODE_REFUSED, &[])))
            }
            wire::TYPE_A | wire::TYPE_AAAA if fake_mode && public_name(&query.name) => {
                let v6 = query.qtype == wire::TYPE_AAAA;
                if v6 && !self.pool.has_v6() {
                    return LocalDecision::Answered(Some(self.nodata(&query)));
                }
                LocalDecision::Answered(Some(match self.pool.map(&query.name, v6) {
                    Some(ip) => {
                        self.counters.fake_answers.fetch_add(1, Ordering::Relaxed);
                        self.answer(&query, wire::RCODE_OK, &[ip])
                    }
                    None => self.answer(&query, wire::RCODE_SERVFAIL, &[]),
                }))
            }
            wire::TYPE_PTR
                if fake_mode
                    && (wire::ptr_ipv4(&query.name)
                        .is_some_and(|ip| self.pool.contains(ip.into()))
                        || wire::ptr_ipv6(&query.name)
                            .is_some_and(|ip| self.pool.contains(ip.into()))) =>
            {
                LocalDecision::Answered(Some(self.answer(&query, wire::RCODE_NXDOMAIN, &[])))
            }
            _ => LocalDecision::Forward(query),
        }
    }

    /// Answer one DNS message. `None` means the datagram is dropped.
    pub async fn handle(&self, packet: &[u8]) -> Option<Vec<u8>> {
        match self.handle_local(packet) {
            LocalDecision::Answered(reply) => reply,
            LocalDecision::Forward(query) => Some(self.forward(packet, &query).await),
        }
    }

    pub(super) async fn forward(&self, packet: &[u8], query: &Query) -> Vec<u8> {
        for resolver in &self.resolvers {
            if let Ok(resp) = self.exchange(resolver, packet).await {
                self.counters.forwarded.fetch_add(1, Ordering::Relaxed);
                return resp;
            }
        }
        self.counters
            .upstream_errors
            .fetch_add(1, Ordering::Relaxed);
        self.answer(query, wire::RCODE_SERVFAIL, &[])
    }

    /// Real addresses for a direct flow, asked of the configured resolvers
    /// (never the system resolver, which may point back at this service).
    pub async fn resolve_real(&self, name: &str) -> Result<Vec<IpAddr>> {
        let name = name.trim_end_matches('.');
        if let Ok(ip) = name.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        ensure!(!name.is_empty(), "内置 DNS 无法解析空域名");
        if let Some(ips) = self.cache.get("", name) {
            return Ok(ips);
        }
        let (a, aaaa) = tokio::join!(
            self.lookup_family(name, wire::TYPE_A),
            self.lookup_family(name, wire::TYPE_AAAA)
        );
        let mut out: Vec<IpAddr> = Vec::new();
        for ip in a.into_iter().chain(aaaa).flatten() {
            if !self.owns(ip) && !out.contains(&ip) {
                out.push(ip);
            }
        }
        ensure!(!out.is_empty(), "内置 DNS 无法解析目标域名");
        self.cache.put("", name, &out);
        Ok(out)
    }

    async fn lookup_family(&self, name: &str, qtype: u16) -> Result<Vec<IpAddr>> {
        let packet = wire::build_query(next_id(), name, qtype).context("域名无法编码")?;
        let mut last = None;
        for resolver in &self.resolvers {
            match self.exchange(resolver, &packet).await {
                Ok(resp) => match wire::parse_response_addrs(&resp) {
                    Ok(parsed) if parsed.rcode == wire::RCODE_OK => return Ok(parsed.addrs),
                    Ok(parsed) => {
                        last = Some(anyhow::anyhow!("上游返回错误码 {}", parsed.rcode));
                    }
                    Err(e) => {
                        last = Some(anyhow::anyhow!("上游响应无效: {e:?}"));
                    }
                },
                Err(err) => last = Some(err),
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("没有可用的上游 DNS")))
    }

    async fn exchange(&self, resolver: &DnsUpstream, packet: &[u8]) -> Result<Vec<u8>> {
        let guard = self.guard.unwrap_or_else(super::outbound_guard);
        let pool = (self.mode == DnsServerMode::FakeIp).then_some(&self.pool);
        let work = transport::direct(resolver, packet, guard, &self.bootstrap, pool);
        tokio::time::timeout(self.timeout, work)
            .await
            .context("上游 DNS 超时")?
    }
}

pub(super) fn next_id() -> u16 {
    use ring::rand::{SecureRandom, SystemRandom};
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 2];
    for _ in 0..4 {
        if rng.fill(&mut bytes).is_ok() {
            let id = u16::from_be_bytes(bytes);
            if id != 0 {
                return id;
            }
        }
    }
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mix = u64::from(nanos)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed).wrapping_mul(40_503));
    let id = (mix >> 40) as u16;
    if id == 0 {
        1
    } else {
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(mode: DnsServerMode, upstreams: Vec<String>) -> DnsServerConfig {
        DnsServerConfig {
            enabled: true,
            mode,
            upstreams,
            ..DnsServerConfig::default()
        }
    }

    fn service(mode: DnsServerMode, ipv6: bool) -> DnsService {
        DnsService::new(
            &cfg(mode, vec!["127.0.0.1:9".into()]),
            ipv6,
            OutboundGuard::None,
        )
        .unwrap()
        .with_timeout(Duration::from_millis(200))
    }

    async fn ask(svc: &DnsService, name: &str, qtype: u16) -> wire::Answers {
        let q = wire::build_query(7, name, qtype).unwrap();
        let resp = svc.handle(&q).await.unwrap();
        assert_eq!(wire::response_id(&resp), Some(7));
        wire::parse_response_addrs(&resp).unwrap()
    }

    #[tokio::test]
    async fn fake_mode_answers_a_and_restores_domain_case_insensitively() {
        let svc = service(DnsServerMode::FakeIp, false);
        let first = ask(&svc, "Example.COM", wire::TYPE_A).await;
        assert_eq!(first.addrs.len(), 1);
        let ip = first.addrs[0];
        assert!(ip.is_ipv4());
        assert_eq!(ask(&svc, "example.com", wire::TYPE_A).await.addrs, vec![ip]);
        assert_eq!(svc.classify(ip), FakeLookup::Domain("example.com".into()));
        assert_eq!(
            svc.classify("8.8.8.8".parse().unwrap()),
            FakeLookup::NotFake
        );
        assert_eq!(svc.stats().fake_answers, 2);
    }

    #[tokio::test]
    async fn unmapped_pool_address_is_unmapped_and_counted() {
        let svc = service(DnsServerMode::FakeIp, false);
        let stray: IpAddr = "198.18.200.200".parse().unwrap();
        assert_eq!(svc.classify(stray), FakeLookup::Unmapped);
        assert_eq!(svc.stats().fail_closed, 1);
    }

    #[tokio::test]
    async fn aaaa_is_nodata_without_v6_pool_and_answered_with_it() {
        let v4_only = service(DnsServerMode::FakeIp, false);
        let none = ask(&v4_only, "v6.example", wire::TYPE_AAAA).await;
        assert!(none.addrs.is_empty() && none.rcode == wire::RCODE_OK);
        let dual = service(DnsServerMode::FakeIp, true);
        let a6 = ask(&dual, "v6.example", wire::TYPE_AAAA).await;
        assert!(matches!(a6.addrs[..], [IpAddr::V6(_)]));
        assert_eq!(
            dual.classify(a6.addrs[0]),
            FakeLookup::Domain("v6.example".into())
        );
    }

    #[tokio::test]
    async fn https_svcb_are_nodata_in_both_modes() {
        for mode in [DnsServerMode::FakeIp, DnsServerMode::Normal] {
            let svc = service(mode, false);
            for ty in [wire::TYPE_HTTPS, wire::TYPE_SVCB] {
                let ans = ask(&svc, "example.com", ty).await;
                assert!(ans.addrs.is_empty() && ans.rcode == wire::RCODE_OK);
            }
        }
    }

    #[tokio::test]
    async fn local_and_numeric_names_are_not_faked() {
        assert!(!public_name(""));
        assert!(!public_name("."));
        assert!(!public_name("..."));
        assert!(!public_name(".com"));
        assert!(!public_name("printer"));
        assert!(!public_name("printer."));
        assert!(!public_name("nas.local"));
        assert!(!public_name("printer.LOCAL"));
        assert!(!public_name("printer.LOCAL."));
        assert!(!public_name("app.LOCALHOST."));
        assert!(!public_name("host.INTERNAL"));
        assert!(!public_name("router.LAN."));
        assert!(!public_name("1.2.3.4"));
        assert!(!public_name("1.2.3.4."));
        assert!(!public_name("5.0.18.198.in-addr.arpa"));
        assert!(!public_name("5.0.18.198.IN-ADDR.ARPA."));
        assert!(public_name("example.org"));
        assert!(public_name("example.com."));
        assert!(public_name("EXAMPLE.ORG."));
    }

    #[test]
    fn named_doh_without_plain_bootstrap_fails_closed() {
        let cfg = DnsServerConfig {
            enabled: true,
            mode: DnsServerMode::Normal,
            upstreams: vec![],
            doh: true,
            doh_only: false,
            doh_urls: vec!["https://dns.example/dns-query".into()],
            ..DnsServerConfig::default()
        };
        assert!(DnsService::new(&cfg, false, OutboundGuard::None).is_err());
        for _ in 0..64 {
            assert_ne!(next_id(), 0);
        }
    }

    #[tokio::test]
    async fn ptr_for_pool_address_is_nxdomain_and_garbage_is_handled() {
        let svc = service(DnsServerMode::FakeIp, false);
        let q = wire::build_query(1, "5.0.18.198.in-addr.arpa", wire::TYPE_PTR).unwrap();
        let resp = svc.handle(&q).await.unwrap();
        assert_eq!(resp[3] & 0xF, wire::RCODE_NXDOMAIN);
        assert!(svc.handle(&[]).await.is_none());
        let bad = svc.handle(&[0, 9, 0, 0, 0, 7]).await.unwrap();
        assert_eq!(bad[3] & 0xF, wire::RCODE_FORMERR);
        assert_eq!(svc.stats().malformed, 2);
    }

    #[tokio::test]
    async fn unreachable_upstream_yields_servfail_not_a_hang() {
        let svc = service(DnsServerMode::Normal, false);
        let ans = ask(&svc, "example.com", wire::TYPE_A).await;
        assert_eq!(ans.rcode, wire::RCODE_SERVFAIL);
        assert_eq!(svc.stats().upstream_errors, 1);
        assert!(svc.resolve_real("example.com").await.is_err());
    }

    #[test]
    fn handle_local_fast_path_classifies_all_local_decisions_without_forwarding() {
        let fake = service(DnsServerMode::FakeIp, false);
        let a_q = wire::build_query(10, "fast.example", wire::TYPE_A).unwrap();
        assert!(matches!(
            fake.handle_local(&a_q),
            LocalDecision::Answered(Some(ref r)) if (r[3] & 0xF) == wire::RCODE_OK
        ));
        let https_q = wire::build_query(11, "fast.example", wire::TYPE_HTTPS).unwrap();
        assert!(matches!(
            fake.handle_local(&https_q),
            LocalDecision::Answered(Some(_))
        ));
        let mut ch_q = a_q.clone();
        // Flip QCLASS (last 2 bytes) from IN (1) to CH (3).
        let len = ch_q.len();
        ch_q[len - 1] = 3;
        assert!(matches!(
            fake.handle_local(&ch_q),
            LocalDecision::Answered(Some(ref r)) if (r[3] & 0xF) == wire::RCODE_REFUSED
        ));
        let ptr_q = wire::build_query(12, "5.0.18.198.in-addr.arpa", wire::TYPE_PTR).unwrap();
        assert!(matches!(
            fake.handle_local(&ptr_q),
            LocalDecision::Answered(Some(ref r)) if (r[3] & 0xF) == wire::RCODE_NXDOMAIN
        ));
        assert!(matches!(
            fake.handle_local(&[]),
            LocalDecision::Answered(None)
        ));
        let local_q = wire::build_query(13, "nas.local", wire::TYPE_A).unwrap();
        assert!(matches!(
            fake.handle_local(&local_q),
            LocalDecision::Forward(_)
        ));

        let normal = service(DnsServerMode::Normal, false);
        assert!(matches!(
            normal.handle_local(&a_q),
            LocalDecision::Forward(_)
        ));
    }
}
