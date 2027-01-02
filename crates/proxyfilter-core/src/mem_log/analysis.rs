//! Pure log classification, duplicate-folding extraction, timeline bucketing,
//! and per-app aggregation shared by desktop and non-UI diagnostic views.
use super::{MemLogLevel, MemoryLogEntry, FOLDED_MID, FOLDED_PREFIX};
use std::collections::HashMap;

pub const TIMELINE_BUCKETS: usize = 24;
pub const MAX_TOP_APPS: usize = 6;

/// Parsed diagnostic metadata extracted from one [`MemoryLogEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogMeta {
    /// Normalized signature used to group repeated events.
    pub group_key: String,
    /// Compact display title for the group.
    pub signature: String,
    /// Effective app name (`dns-guard` resolves to the offending process).
    pub app: String,
    /// Route context tag (`direct`, `nic`, `proxy`, `block`, `group`) when present.
    pub route: Option<&'static str>,
    /// Suppressed duplicate count parsed from `push_sampled`'s suffix.
    pub folded: usize,
    /// Message body with any trailing sampling suffix stripped.
    pub clean_message: String,
}

/// Aggregated statistics for one normalized error or event signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorGroup {
    pub group_key: String,
    pub signature: String,
    pub level: MemLogLevel,
    pub folded: usize,
    pub effective_count: usize,
    pub first_ms: u64,
    pub last_ms: u64,
    pub top_apps: Vec<(String, usize)>,
    pub routes: Vec<(&'static str, usize)>,
    pub sample_clean_msg: String,
}

/// Per-process volume breakdown across severity levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStat {
    pub app: String,
    pub info: usize,
    pub warn: usize,
    pub error: usize,
    pub effective: usize,
}

/// One time slice in the stacked diagnostic activity timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeBucket {
    pub start_ms: u64,
    pub end_ms: u64,
    pub info: usize,
    pub warn: usize,
    pub error: usize,
    pub folded: usize,
}

impl TimeBucket {
    pub fn total(self) -> usize {
        self.info
            .saturating_add(self.warn)
            .saturating_add(self.error)
    }
}

/// Summarized diagnostic view of a slice of log entries.
#[derive(Debug, Clone, Default)]
pub struct LogSummary {
    pub total_entries: usize,
    pub total_effective: usize,
    pub folded_total: usize,
    pub info_effective: usize,
    pub warn_effective: usize,
    pub error_effective: usize,
    pub groups: Vec<ErrorGroup>,
    pub top_apps: Vec<AppStat>,
    pub buckets: Vec<TimeBucket>,
    pub min_ms: u64,
    pub max_ms: u64,
}

/// Filter predicates layered on top of `MemoryLogRing`'s text & category filter.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExtraFilters<'a> {
    pub level: Option<MemLogLevel>,
    pub group_key: Option<&'a str>,
    pub app: Option<&'a str>,
}

impl<'a> ExtraFilters<'a> {
    pub fn is_empty(self) -> bool {
        self.level.is_none() && self.group_key.is_none() && self.app.is_none()
    }

    pub fn matches(self, entry: &MemoryLogEntry) -> bool {
        if let Some(level) = self.level {
            if entry.level != level {
                return false;
            }
        }
        if self.group_key.is_none() && self.app.is_none() {
            return true;
        }
        let meta = inspect(entry);
        if let Some(group_key) = self.group_key {
            if meta.group_key != group_key {
                return false;
            }
        }
        if let Some(app) = self.app {
            if !meta.app.eq_ignore_ascii_case(app) {
                return false;
            }
        }
        true
    }
}

/// Strip the bilingual sampling suffix appended by `MemoryLogRing::push_sampled*`
/// and return `(clean_message, skipped_count)`.
pub fn strip_folded_suffix(msg: &str) -> (&str, usize) {
    let Some(pos) = msg.rfind(FOLDED_PREFIX) else {
        return (msg, 0);
    };
    let tail = &msg[pos..];
    let Some(end) = tail.find(FOLDED_MID) else {
        return (msg, 0);
    };
    let num_slice = &tail[FOLDED_PREFIX.len()..end];
    let Ok(count) = num_slice.trim().parse::<usize>() else {
        return (msg, 0);
    };
    (msg[..pos].trim_end(), count)
}

fn extract_route_tag(msg: &str) -> Option<&'static str> {
    for (needle, tag) in [
        (" [direct]", "direct"),
        (" [nic]", "nic"),
        (" [proxy]", "proxy"),
        (" [block]", "block"),
        (" [group]", "group"),
    ] {
        if msg.contains(needle) {
            return Some(tag);
        }
    }
    None
}

fn strip_route_tags(msg: &str) -> String {
    let mut out = msg.to_owned();
    for needle in [" [direct]", " [nic]", " [proxy]", " [block]", " [group]"] {
        out = out.replace(needle, "");
    }
    out
}

fn extract_dns_guard_app(msg: &str) -> Option<&str> {
    let rest = msg.split_once("query (")?.1;
    let app = rest.split_once(')')?.0.trim();
    (!app.is_empty()).then_some(app)
}

fn is_event_code(target: &str) -> bool {
    let bytes = target.as_bytes();
    bytes.len() == 6
        && bytes[0] == b'P'
        && bytes[1] == b'F'
        && bytes[2..].iter().all(u8::is_ascii_digit)
}

fn normalize_message(msg: &str) -> String {
    let no_route = strip_route_tags(msg);
    if let Some(rest) = no_route.strip_prefix("TCP dial failed -> ") {
        if let Some((_, detail)) = rest.split_once(": ") {
            return format!("TCP dial failed: {}", detail.trim());
        }
    } else if let Some((prefix, rest)) = no_route.split_once(" TCP dial failed -> ") {
        if let Some((_, detail)) = rest.split_once(": ") {
            return format!("{prefix} TCP dial failed: {}", detail.trim());
        }
    }
    if no_route.starts_with("UDP open failed -> ") {
        if let Some(paren) = no_route.rfind('(') {
            return format!("UDP open failed {}", no_route[paren..].trim());
        }
    } else if let Some((prefix, _)) = no_route.split_once(" UDP open failed -> ") {
        if let Some(paren) = no_route.rfind('(') {
            let label = prefix.replace(" EIM", "");
            return format!("{label} UDP open failed {}", no_route[paren..].trim());
        }
    }
    if let Some(rest) = no_route.strip_prefix("TUN EIM rebuilding direct WAN socket after ") {
        let reason = rest.split(" -> ").next().unwrap_or(rest).trim();
        return format!("TUN EIM rebuild WAN ({reason})");
    }
    if no_route.starts_with("TUN EIM proxied UDP received 0 replies") {
        return "TUN EIM proxied UDP: 0 replies".to_owned();
    }
    if no_route.starts_with("Windows TUN physical egress switched to ") {
        return "Windows TUN physical egress switched".to_owned();
    }
    if let Some(rest) = no_route.strip_prefix("TUN TCP blocked -> ") {
        if let Some(bracket) = rest.rfind('[') {
            return format!("TUN TCP blocked {}", rest[bracket..].trim());
        }
        return "TUN TCP blocked".to_owned();
    }
    if no_route.starts_with("Blocked ") && no_route.contains("DNS query (") {
        if let Some((_, reason)) = no_route.rsplit_once(": ") {
            let reason = reason.trim().trim_matches('"');
            return format!("dns-guard: {reason}");
        }
    }
    mask_endpoints(&no_route)
}

/// Replace IPv4/IPv6 literal endpoints so failures to many hosts merge cleanly.
fn mask_endpoints(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            if let Some(close) = chars[i + 1..].iter().position(|&c| c == ']') {
                let end = i + 1 + close;
                let inner: String = chars[i + 1..end].iter().collect();
                if inner.contains(':') && inner.parse::<std::net::Ipv6Addr>().is_ok() {
                    let mut next = end + 1;
                    if chars.get(next) == Some(&':') {
                        next += 1;
                        while chars.get(next).is_some_and(char::is_ascii_digit) {
                            next += 1;
                        }
                        out.push_str("<IP:PORT>");
                    } else {
                        out.push_str("<IP>");
                    }
                    i = next;
                    continue;
                }
            }
        }
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            if token.split('.').count() == 4 && token.parse::<std::net::Ipv4Addr>().is_ok() {
                if chars.get(i) == Some(&':') && chars.get(i + 1).is_some_and(char::is_ascii_digit)
                {
                    i += 1;
                    while chars.get(i).is_some_and(char::is_ascii_digit) {
                        i += 1;
                    }
                    out.push_str("<IP:PORT>");
                } else {
                    out.push_str("<IP>");
                }
                continue;
            }
            out.push_str(&token);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

/// Extract normalized grouping metadata from a single log entry.
pub fn inspect(entry: &MemoryLogEntry) -> LogMeta {
    let (clean, folded) = strip_folded_suffix(&entry.message);
    let route = extract_route_tag(clean);
    let app = if entry.target == "dns-guard" {
        extract_dns_guard_app(clean)
            .unwrap_or("dns-guard")
            .to_owned()
    } else if entry.target.is_empty() {
        "-".to_owned()
    } else {
        entry.target.clone()
    };
    let signature = if is_event_code(&entry.target) {
        format!("{}: {}", entry.target, truncate_chars(clean, 80))
    } else {
        truncate_chars(&normalize_message(clean), 96)
    };
    let level_tag = match entry.level {
        MemLogLevel::Info => "I",
        MemLogLevel::Warn => "W",
        MemLogLevel::Error => "E",
    };
    let group_key = format!("{level_tag}:{signature}");
    LogMeta {
        group_key,
        signature,
        app,
        route,
        folded,
        clean_message: clean.to_owned(),
    }
}

struct GroupAcc {
    signature: String,
    level: MemLogLevel,
    count: usize,
    folded: usize,
    first_ms: u64,
    last_ms: u64,
    apps: HashMap<String, usize>,
    routes: HashMap<&'static str, usize>,
    sample_clean_msg: String,
}

/// Aggregate newest-first `entries` into error groups, top apps, and timeline buckets.
pub fn summarize(entries: &[MemoryLogEntry]) -> LogSummary {
    if entries.is_empty() {
        return LogSummary::default();
    }
    let mut summary = LogSummary {
        total_entries: entries.len(),
        min_ms: u64::MAX,
        max_ms: 0,
        ..LogSummary::default()
    };
    let mut groups: HashMap<String, GroupAcc> = HashMap::new();
    let mut apps: HashMap<String, AppStat> = HashMap::new();

    for entry in entries {
        let meta = inspect(entry);
        let weight = 1usize.saturating_add(meta.folded);
        summary.total_effective = summary.total_effective.saturating_add(weight);
        summary.folded_total = summary.folded_total.saturating_add(meta.folded);
        summary.min_ms = summary.min_ms.min(entry.timestamp_ms);
        summary.max_ms = summary.max_ms.max(entry.timestamp_ms);
        match entry.level {
            MemLogLevel::Info => {
                summary.info_effective = summary.info_effective.saturating_add(weight)
            }
            MemLogLevel::Warn => {
                summary.warn_effective = summary.warn_effective.saturating_add(weight)
            }
            MemLogLevel::Error => {
                summary.error_effective = summary.error_effective.saturating_add(weight)
            }
        }

        let app_stat = apps.entry(meta.app.clone()).or_insert_with(|| AppStat {
            app: meta.app.clone(),
            info: 0,
            warn: 0,
            error: 0,
            effective: 0,
        });
        app_stat.effective = app_stat.effective.saturating_add(weight);
        match entry.level {
            MemLogLevel::Info => app_stat.info = app_stat.info.saturating_add(weight),
            MemLogLevel::Warn => app_stat.warn = app_stat.warn.saturating_add(weight),
            MemLogLevel::Error => app_stat.error = app_stat.error.saturating_add(weight),
        }

        let acc = groups
            .entry(meta.group_key.clone())
            .or_insert_with(|| GroupAcc {
                signature: meta.signature,
                level: entry.level,
                count: 0,
                folded: 0,
                first_ms: entry.timestamp_ms,
                last_ms: entry.timestamp_ms,
                apps: HashMap::new(),
                routes: HashMap::new(),
                sample_clean_msg: meta.clean_message,
            });
        acc.count = acc.count.saturating_add(1);
        acc.folded = acc.folded.saturating_add(meta.folded);
        acc.first_ms = acc.first_ms.min(entry.timestamp_ms);
        acc.last_ms = acc.last_ms.max(entry.timestamp_ms);
        *acc.apps.entry(meta.app).or_insert(0) += weight;
        if let Some(route) = meta.route {
            *acc.routes.entry(route).or_insert(0) += weight;
        }
    }

    let mut group_list: Vec<ErrorGroup> = groups
        .into_iter()
        .map(|(group_key, acc)| {
            let mut top_apps: Vec<(String, usize)> = acc.apps.into_iter().collect();
            top_apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            top_apps.truncate(4);
            let mut routes: Vec<(&'static str, usize)> = acc.routes.into_iter().collect();
            routes.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            ErrorGroup {
                group_key,
                signature: acc.signature,
                level: acc.level,
                folded: acc.folded,
                effective_count: acc.count.saturating_add(acc.folded),
                first_ms: acc.first_ms,
                last_ms: acc.last_ms,
                top_apps,
                routes,
                sample_clean_msg: acc.sample_clean_msg,
            }
        })
        .collect();
    group_list.sort_by(|a, b| {
        b.effective_count
            .cmp(&a.effective_count)
            .then_with(|| b.last_ms.cmp(&a.last_ms))
    });
    summary.groups = group_list;

    let mut top_apps: Vec<AppStat> = apps.into_values().collect();
    top_apps.sort_by(|a, b| {
        b.effective
            .cmp(&a.effective)
            .then_with(|| a.app.cmp(&b.app))
    });
    top_apps.truncate(MAX_TOP_APPS);
    summary.top_apps = top_apps;

    let span = summary.max_ms.saturating_sub(summary.min_ms).max(1);
    let mut buckets: Vec<TimeBucket> = (0..TIMELINE_BUCKETS)
        .map(|i| {
            let start_ms = summary.min_ms + span.saturating_mul(i as u64) / TIMELINE_BUCKETS as u64;
            let end_ms =
                summary.min_ms + span.saturating_mul((i + 1) as u64) / TIMELINE_BUCKETS as u64;
            TimeBucket {
                start_ms,
                end_ms,
                info: 0,
                warn: 0,
                error: 0,
                folded: 0,
            }
        })
        .collect();
    for entry in entries {
        let (_, folded) = strip_folded_suffix(&entry.message);
        let rel = entry.timestamp_ms.saturating_sub(summary.min_ms);
        let idx = ((rel.saturating_mul(TIMELINE_BUCKETS as u64)) / span)
            .min((TIMELINE_BUCKETS - 1) as u64) as usize;
        let bucket = &mut buckets[idx];
        bucket.folded = bucket.folded.saturating_add(folded);
        match entry.level {
            MemLogLevel::Info => bucket.info = bucket.info.saturating_add(1),
            MemLogLevel::Warn => bucket.warn = bucket.warn.saturating_add(1),
            MemLogLevel::Error => bucket.error = bucket.error.saturating_add(1),
        }
    }
    summary.buckets = buckets;
    summary
}

#[cfg(test)]
mod tests {
    use super::super::MemLogCategory;
    use super::*;

    fn entry(seq: u64, ts: u64, level: MemLogLevel, target: &str, message: &str) -> MemoryLogEntry {
        MemoryLogEntry {
            seq,
            timestamp_ms: ts,
            level,
            category: MemLogCategory::Error,
            target: target.into(),
            message: message.into(),
        }
    }

    #[test]
    fn groups_normalize_endpoints_route_tags_and_folded_counts() {
        let e1 = entry(
            1,
            1_000,
            MemLogLevel::Error,
            "chrome.exe",
            "TUN TCP dial failed -> 142.251.152.119:443 [direct]: deadline has elapsed",
        );
        let e2 = entry(
            2,
            2_000,
            MemLogLevel::Error,
            "xray.exe",
            "TUN TCP dial failed -> 30.30.32.53:7893 [nic]: deadline has elapsed（此前另有 9 条同类未记录 / 9 similar entries left out）",
        );
        let e3 = entry(
            3,
            3_000,
            MemLogLevel::Warn,
            "dns-guard",
            "Blocked UDP DNS query (baocode.exe) -> 1.1.1.1:53: \"dns-question-loop\"（此前另有 40 条同类未记录 / 40 similar entries left out）",
        );
        let e4 = entry(
            4,
            4_000,
            MemLogLevel::Warn,
            "dns-guard",
            "Blocked UDP DNS query (Antigravity.exe) -> 8.8.8.8:53: dns-question-loop",
        );
        let sum = summarize(&[e4, e3, e2, e1]);
        assert_eq!(sum.total_entries, 4);
        assert_eq!(sum.folded_total, 49);
        assert_eq!(sum.total_effective, 53);
        assert_eq!(sum.error_effective, 11);
        assert_eq!(sum.warn_effective, 42);
        assert_eq!(sum.groups.len(), 2);
        assert_eq!(sum.groups[0].signature, "dns-guard: dns-question-loop");
        assert_eq!(sum.groups[0].effective_count, 42);
        assert_eq!(sum.groups[0].top_apps[0].0, "baocode.exe");
        assert_eq!(
            sum.groups[1].signature,
            "TUN TCP dial failed: deadline has elapsed"
        );
        assert_eq!(sum.groups[1].routes, vec![("nic", 10), ("direct", 1)]);
        assert_eq!(sum.top_apps[0].app, "baocode.exe");
        assert_eq!(sum.buckets.len(), TIMELINE_BUCKETS);
    }

    #[test]
    fn masks_ipv4_and_ipv6_endpoints_without_touching_event_codes() {
        assert_eq!(
            mask_endpoints("err -> [2001:db8::1]:443 and 10.0.0.1:80 or 192.168.1.5"),
            "err -> <IP:PORT> and <IP:PORT> or <IP>"
        );
        let code = entry(5, 5_000, MemLogLevel::Warn, "PF1208", "TCP 连接失败");
        assert_eq!(inspect(&code).signature, "PF1208: TCP 连接失败");
        let nft = entry(
            6,
            6_000,
            MemLogLevel::Error,
            "curl",
            "NFT TCP dial failed -> 1.1.1.1:443 [proxy]: connection refused",
        );
        let meta = inspect(&nft);
        assert_eq!(meta.route, Some("proxy"));
        assert_eq!(meta.signature, "NFT TCP dial failed: connection refused");
        let mixed = entry(
            7,
            7_000,
            MemLogLevel::Error,
            "chrome.exe",
            "TCP dial failed -> example.com:443 [nic]: deadline has elapsed",
        );
        let mixed_meta = inspect(&mixed);
        assert_eq!(mixed_meta.route, Some("nic"));
        assert_eq!(
            mixed_meta.signature,
            "TCP dial failed: deadline has elapsed"
        );
    }
}
