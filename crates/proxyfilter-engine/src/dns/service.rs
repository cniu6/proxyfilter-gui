//! DNS answering logic: FakeIP allocation, forwarding and real resolution.

use super::node::Cache;
use super::pool::{FakePool, PoolStats};
use super::transport;
use super::wire::{self, Query};
use crate::tun::device::OutboundGuard;
use anyhow::{ensure, Context, Result};
use proxyfilter_core::rulesets::resolved;
use proxyfilter_core::{DnsServerConfig, DnsServerMode, DnsUpstream, RuleEngine};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// TTL placed on FakeIP answers. Short so clients re-ask and refresh the mapping.
const FAKE_TTL: u32 = 30;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(4);
/// Delay before hedging a real lookup against the next configured upstream.
const UPSTREAM_HEDGE_DELAY: Duration = Duration::from_millis(750);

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
    /// The engine's rules, when FakeIP answers have to feed `geoip:` rules.
    rules: OnceLock<Arc<RuleEngine>>,
    /// DoH connections kept between lookups.
    doh: Arc<transport::DohPool>,
}

/// Names that must keep resolving for real even in FakeIP mode, and that a
/// proxy or the local network is left to answer.
pub(super) fn public_name(name: &str) -> bool {
    let trimmed = name.trim_end_matches('.');
    let Some((stem, last)) = trimmed.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || last.is_empty() {
        return false;
    }
    !(last.bytes().all(|b| b.is_ascii_digit())
        || last.eq_ignore_ascii_case("local")
        || last.eq_ignore_ascii_case("localhost")
        || last.eq_ignore_ascii_case("arpa")
        || last.eq_ignore_ascii_case("internal")
        || last.eq_ignore_ascii_case("lan"))
}

/// Public domains that rely on real IP addresses (STUN/TURN, NTP, connectivity
/// probes) and must bypass FakeIP synthesis.
fn skip_fake_ip(name: &str) -> bool {
    let lower = name.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if matches!(
        lower.as_str(),
        "time.windows.com"
            | "time.apple.com"
            | "pool.ntp.org"
            | "msftconnecttest.com"
            | "dns.msftncsi.com"
            | "captive.apple.com"
    ) {
        return true;
    }
    if lower.ends_with(".pool.ntp.org") || lower.ends_with(".msftconnecttest.com") {
        return true;
    }
    let mut labels = lower.split('.');
    let Some(first) = labels.next() else {
        return false;
    };
    if matches!(first, "stun" | "turn" | "ntp") {
        return labels.next().is_some();
    }
    // Interior labels (excluding the first label and the TLD) match `*.stun.*` / `*.turn.*`.
    let Some(mut prev) = labels.next() else {
        return false;
    };
    for next in labels {
        if matches!(prev, "stun" | "turn") {
            return true;
        }
        prev = next;
    }
    false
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
        let self_loop = |ip: IpAddr, port: u16| {
            cfg.enabled
                && cfg.listen_port != 0
                && ip.to_canonical().is_loopback()
                && port == cfg.listen_port
        };
        let bootstrap: Vec<SocketAddr> = cfg
            .resolvers()
            .into_iter()
            .filter(|r| {
                !pool.contains(r.ip()) && !self_loop(r.ip(), r.port()) && !(cfg.doh && cfg.doh_only)
            })
            .collect();
        let resolvers: Vec<DnsUpstream> = cfg
            .servers()
            .into_iter()
            .filter(|r| match r {
                DnsUpstream::Plain(addr) => {
                    !pool.contains(addr.ip()) && !self_loop(addr.ip(), addr.port())
                }
                DnsUpstream::Https(url) => match url.ip() {
                    Some(ip) => !pool.contains(ip) && !self_loop(ip, url.port),
                    None => !bootstrap.is_empty(),
                },
            })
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
            rules: OnceLock::new(),
            doh: Arc::default(),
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
    /// A FakeIP answer hides the real address from the rules, so while one of
    /// them asks for it the name is looked up before the answer goes out.
    pub fn follow_rules(&self, rules: Arc<RuleEngine>) {
        let _ = self.rules.set(rules);
    }

    fn fakes(&self, query: &Query) -> bool {
        self.mode == DnsServerMode::FakeIp
            && matches!(query.qtype, wire::TYPE_A | wire::TYPE_AAAA)
            && public_name(&query.name)
            && !skip_fake_ip(&query.name)
    }

    fn needs_lookup(&self, name: &str) -> bool {
        self.rules
            .get()
            .is_some_and(|rules| rules.snapshot().uses_address_sets())
            && !resolved::settled(name)
    }

    fn fake_answer(&self, query: &Query) -> Vec<u8> {
        let v6 = query.qtype == wire::TYPE_AAAA;
        if v6 && !self.pool.has_v6() {
            return self.nodata(query);
        }
        match self.pool.map(&query.name, v6) {
            Some(ip) => {
                self.counters.fake_answers.fetch_add(1, Ordering::Relaxed);
                self.answer(query, wire::RCODE_OK, &[ip])
            }
            None => self.answer(query, wire::RCODE_SERVFAIL, &[]),
        }
    }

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
            wire::TYPE_A | wire::TYPE_AAAA if self.fakes(&query) => {
                if query.qtype == wire::TYPE_AAAA && !self.pool.has_v6() {
                    LocalDecision::Answered(Some(self.nodata(&query)))
                } else if self.needs_lookup(&query.name) {
                    LocalDecision::Forward(query)
                } else {
                    LocalDecision::Answered(Some(self.fake_answer(&query)))
                }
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
        // A FakeIP question only gets here to be looked up for the rules first.
        if self.fakes(query) {
            if !resolved::settled(&query.name) {
                super::learn_address(self, &query.name).await;
            }
            return self.fake_answer(query);
        }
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
        if let Ok(ip) = name.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        let name = name.trim_end_matches('.');
        if let Some(ips) = self.cache.get("", name) {
            let valid: Vec<IpAddr> = ips
                .into_iter()
                .filter(|ip| !self.owns(*ip) && super::node::usable(ip))
                .collect();
            if !valid.is_empty() {
                return Ok(valid);
            }
        }
        let (a, aaaa) = tokio::join!(
            self.lookup_family(name, wire::TYPE_A),
            self.lookup_family(name, wire::TYPE_AAAA)
        );
        let mut out: Vec<IpAddr> = Vec::new();
        for ip in a.into_iter().chain(aaaa).flatten() {
            if !self.owns(ip) && super::node::usable(&ip) && !out.contains(&ip) {
                out.push(ip);
            }
        }
        ensure!(!out.is_empty(), "内置 DNS 无法解析目标域名");
        self.cache.put("", name, &out);
        Ok(out)
    }

    async fn lookup_family(&self, name: &str, qtype: u16) -> Result<Vec<IpAddr>> {
        let packet = wire::build_query(next_id(), name, qtype).context("域名无法编码")?;
        if self.resolvers.is_empty() {
            return Err(anyhow::anyhow!("没有可用的上游 DNS"));
        }
        let guard = self.guard.unwrap_or_else(super::outbound_guard);
        if self.resolvers.len() == 1 {
            return query_upstream(
                &self.doh,
                &self.resolvers[0],
                &packet,
                guard,
                &self.bootstrap,
                self.timeout,
            )
            .await;
        }
        let packet = std::sync::Arc::new(packet);
        let bootstrap = std::sync::Arc::new(self.bootstrap.clone());
        let timeout = self.timeout;
        let mut in_flight = tokio::task::JoinSet::new();
        let mut next_idx = 0usize;
        let mut last = None;
        let spawn_next = |set: &mut tokio::task::JoinSet<Result<Vec<IpAddr>>>, idx: &mut usize| {
            let resolver = self.resolvers[*idx].clone();
            let packet = std::sync::Arc::clone(&packet);
            let bootstrap = std::sync::Arc::clone(&bootstrap);
            *idx += 1;
            let doh = Arc::clone(&self.doh);
            set.spawn(async move {
                query_upstream(&doh, &resolver, &packet, guard, &bootstrap, timeout).await
            });
        };

        spawn_next(&mut in_flight, &mut next_idx);
        let hedge_sleep = tokio::time::sleep(UPSTREAM_HEDGE_DELAY);
        tokio::pin!(hedge_sleep);

        loop {
            tokio::select! {
                joined = in_flight.join_next(), if !in_flight.is_empty() => {
                    match joined {
                        // Dropping `JoinSet` aborts any remaining hedged upstream queries.
                        Some(Ok(Ok(addrs))) => return Ok(addrs),
                        Some(Ok(Err(err))) => {
                            last = Some(err);
                            if next_idx < self.resolvers.len() {
                                spawn_next(&mut in_flight, &mut next_idx);
                                hedge_sleep
                                    .as_mut()
                                    .reset(tokio::time::Instant::now() + UPSTREAM_HEDGE_DELAY);
                            }
                        }
                        Some(Err(_)) => {
                            last = Some(anyhow::anyhow!("上游 DNS 任务异常"));
                            if next_idx < self.resolvers.len() {
                                spawn_next(&mut in_flight, &mut next_idx);
                                hedge_sleep
                                    .as_mut()
                                    .reset(tokio::time::Instant::now() + UPSTREAM_HEDGE_DELAY);
                            }
                        }
                        None => {}
                    }
                }
                () = &mut hedge_sleep, if next_idx < self.resolvers.len() => {
                    spawn_next(&mut in_flight, &mut next_idx);
                    hedge_sleep
                        .as_mut()
                        .reset(tokio::time::Instant::now() + UPSTREAM_HEDGE_DELAY);
                }
                else => break,
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("没有可用的上游 DNS")))
    }

    async fn exchange(&self, resolver: &DnsUpstream, packet: &[u8]) -> Result<Vec<u8>> {
        let guard = self.guard.unwrap_or_else(super::outbound_guard);
        let work =
            transport::direct_kept(Some(&self.doh), resolver, packet, guard, &self.bootstrap);
        tokio::time::timeout(self.timeout, work)
            .await
            .context("上游 DNS 超时")?
    }
}

async fn query_upstream(
    doh: &transport::DohPool,
    resolver: &DnsUpstream,
    packet: &[u8],
    guard: OutboundGuard,
    bootstrap: &[SocketAddr],
    timeout: Duration,
) -> Result<Vec<IpAddr>> {
    let work = transport::direct_kept(Some(doh), resolver, packet, guard, bootstrap);
    let resp = tokio::time::timeout(timeout, work)
        .await
        .context("上游 DNS 超时")??;
    match wire::parse_response_addrs(&resp) {
        Ok(parsed) if parsed.rcode == wire::RCODE_OK => Ok(parsed.addrs),
        Ok(parsed) => Err(anyhow::anyhow!("上游返回错误码 {}", parsed.rcode)),
        Err(e) => Err(anyhow::anyhow!("上游响应无效: {e:?}")),
    }
}

pub(super) fn next_id() -> u16 {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 2];
    if SystemRandom::new().fill(&mut bytes).is_ok() {
        let id = u16::from_be_bytes(bytes);
        return if id == 0 { 1 } else { id };
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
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
        assert!(!public_name("printer"));
        assert!(!public_name("nas.local"));
        assert!(!public_name("printer.LOCAL"));
        assert!(!public_name("printer.LOCAL."));
        assert!(!public_name("5.0.18.198.in-addr.ARPA."));
        assert!(!public_name(".com"));
        assert!(!public_name("1.2.3.4"));
        assert!(!public_name("5.0.18.198.in-addr.arpa"));
        assert!(public_name("example.org"));
        assert!(public_name("example.org."));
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

    #[test]
    fn skip_fake_ip_matches_stun_turn_ntp_and_captive_domains() {
        for name in [
            "stun.l.google.com",
            "STUN.L.GOOGLE.COM.",
            "turn.example.com",
            "global.stun.twilio.com",
            "a.b.turn.example.org.",
            "time.windows.com",
            "TIME.APPLE.COM.",
            "pool.ntp.org",
            "0.pool.ntp.org",
            "ntp.ubuntu.com",
            "ntp.example.org.",
            "msftconnecttest.com",
            "www.msftconnecttest.com",
            "ipv6.msftconnecttest.com.",
            "captive.apple.com",
        ] {
            assert!(public_name(name), "{name} should stay a public name");
            assert!(skip_fake_ip(name), "{name} should bypass FakeIP");
        }
        for name in [
            "example.com",
            "example.org.",
            "mystun.example.com",
            "return.example.com",
            "stunt.example.com",
            "notntp.example.com",
            "fakepool.ntp.org",
            "notmsftconnecttest.com",
            "example.stun",
            "stun",
            "",
        ] {
            assert!(!skip_fake_ip(name), "{name} should not bypass FakeIP");
        }

        let fake = service(DnsServerMode::FakeIp, false);
        for name in ["stun.l.google.com", "0.pool.ntp.org", "captive.apple.com"] {
            let q = wire::build_query(20, name, wire::TYPE_A).unwrap();
            assert!(
                matches!(fake.handle_local(&q), LocalDecision::Forward(_)),
                "{name} must forward in FakeIP mode"
            );
        }
    }
}
