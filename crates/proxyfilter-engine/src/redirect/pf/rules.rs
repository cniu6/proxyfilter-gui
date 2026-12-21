//! The pf anchor behind the macOS redirect engine.
//!
//! App TCP leaving through a real interface is routed onto `lo0`, where an
//! `rdr` rule sends it to our loopback listener. Processes running as root are
//! left alone: that is how our own upstream connections (we run as root to
//! open `/dev/pf`) avoid looping back to us. The rules live only in the
//! `com.apple/proxyfilter` anchor, which the stock `/etc/pf.conf` already
//! evaluates; the main ruleset is never edited.

#[cfg(target_os = "macos")]
use crate::redirect::cmd;
#[cfg(target_os = "macos")]
use anyhow::{bail, Context, Result};

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const ANCHOR: &str = "com.apple/proxyfilter";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const PFCTL: &str = "/sbin/pfctl";

/// Ports of the loopback listeners the rules point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ports {
    pub tcp4: u16,
    pub tcp6: Option<u16>,
}

/// Destinations never redirected: link-local, loopback and multicast. Local
/// interface addresses (`self`) are excluded directly in rules because macOS's
/// `pfctl` parser rejects `self` inside `table` definitions.
const SKIP4: &str = "0.0.0.0/8, 127.0.0.0/8, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255";
const SKIP6: &str = "::, ::1, fe80::/10, ff00::/8";

/// The anchor's whole ruleset, loaded atomically with `pfctl -a … -f -`.
pub(crate) fn script(ports: Ports) -> String {
    let mut out = format!(
        "table <pf_skip4> const {{ {SKIP4} }}\n\
         table <pf_skip6> const {{ {SKIP6} }}\n\
         no rdr on lo0 inet proto tcp from any to self\n\
         rdr pass on lo0 inet proto tcp from any to ! <pf_skip4> -> 127.0.0.1 port {}\n",
        ports.tcp4
    );
    if let Some(p) = ports.tcp6 {
        out += &format!(
            "no rdr on lo0 inet6 proto tcp from any to self\n\
             rdr pass on lo0 inet6 proto tcp from any to ! <pf_skip6> -> ::1 port {p}\n"
        );
    }
    out += "pass out on ! lo0 inet proto tcp from any to self keep state\n\
            pass out on ! lo0 route-to (lo0 127.0.0.1) inet proto tcp from any to ! <pf_skip4> user != 0 keep state\n";
    if ports.tcp6.is_some() {
        out += "pass out on ! lo0 inet6 proto tcp from any to self keep state\n\
                pass out on ! lo0 route-to (lo0 ::1) inet6 proto tcp from any to ! <pf_skip6> user != 0 keep state\n";
    }
    out
}

/// The `Token : N` line `pfctl -E` prints, so `stop` releases only our hold.
pub(crate) fn parse_token(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim().eq_ignore_ascii_case("token"))
            .then(|| value.trim().to_owned())
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Whether the main ruleset lists the stock `com.apple/*` anchors.
pub(crate) fn hooks_present(nat: &str, filter: &str) -> bool {
    nat.contains("rdr-anchor \"com.apple/*\"") && filter.contains("anchor \"com.apple/*\"")
}

/// Listener ports our anchor's `rdr` rules point at, with whether each is the
/// IPv6 one, from `pfctl -a … -s nat` output.
pub(crate) fn rdr_targets(nat: &str) -> Vec<(u16, bool)> {
    nat.lines()
        .filter(|line| line.trim_start().starts_with("rdr "))
        .filter_map(|line| {
            let (_, to) = line.rsplit_once("->")?;
            let mut words = to.split_whitespace();
            let host = words.next()?;
            (words.next()? == "port").then_some(())?;
            let port = words.next()?.parse().ok()?;
            Some((port, host.contains(':')))
        })
        .collect()
}

/// A killed run leaves the anchor routing every app's TCP to a port nobody
/// listens on, which cuts the machine off. Flush it when none of its
/// listeners is alive. The run's pf enable reference cannot be released
/// without its token; pf staying on with an empty anchor changes nothing.
#[cfg(target_os = "macos")]
pub(crate) fn reclaim(listening: impl Fn(u16, bool) -> bool) -> Result<bool> {
    let nat = cmd::run(PFCTL, &["-a", ANCHOR, "-s", "nat"])?;
    let targets = rdr_targets(&nat);
    if targets.is_empty() || targets.iter().any(|&(port, v6)| listening(port, v6)) {
        return Ok(false);
    }
    cmd::run(PFCTL, &["-a", ANCHOR, "-F", "all"]).context("无法清理残留 pf 锚点")?;
    Ok(true)
}

/// Load the anchor and take a pf enable reference. Returns the token.
#[cfg(target_os = "macos")]
pub(crate) fn install(ports: Ports) -> Result<String> {
    let nat = cmd::run(PFCTL, &["-s", "nat"])?;
    let filter = cmd::run(PFCTL, &["-s", "rules"])?;
    if !hooks_present(&nat, &filter) {
        bail!(
            "pf 主规则集里没有 com.apple 锚点，通常是 /etc/pf.conf 被改过或还没加载。\
             可以先运行 sudo pfctl -f /etc/pf.conf 恢复系统默认规则再试"
        );
    }
    cmd::run_with_input(PFCTL, &["-a", ANCHOR, "-f", "-"], &script(ports))
        .context("加载 pf 锚点失败")?;
    let enabled = match cmd::run(PFCTL, &["-E"]) {
        Ok(out) => out,
        Err(err) => {
            remove(None);
            return Err(err.context("无法启用 pf"));
        }
    };
    match parse_token(&enabled) {
        Some(token) => Ok(token),
        None => {
            remove(None);
            bail!("pfctl -E 已执行但未返回有效令牌，可能残留一条 pf 启用引用计数")
        }
    }
}

/// Flush our anchor, then release our enable reference. pf itself stays on
/// if anything else (the system or another app) still holds a reference.
#[cfg(target_os = "macos")]
pub(crate) fn remove(token: Option<&str>) {
    let _ = cmd::run(PFCTL, &["-a", ANCHOR, "-F", "all"]);
    if let Some(token) = token {
        let _ = cmd::run(PFCTL, &["-X", token]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_routes_non_root_tcp_to_the_listener_per_family() {
        let text = script(Ports {
            tcp4: 4001,
            tcp6: Some(4002),
        });
        assert!(text.contains("table <pf_skip4> const { 0.0.0.0/8,"));
        assert!(text.contains("table <pf_skip6> const { ::, ::1,"));
        assert!(!text.contains("const { self"));
        assert!(text.contains("no rdr on lo0 inet proto tcp from any to self"));
        assert!(text.contains(
            "rdr pass on lo0 inet proto tcp from any to ! <pf_skip4> -> 127.0.0.1 port 4001"
        ));
        assert!(text.contains("-> ::1 port 4002"));
        assert_eq!(text.matches("user != 0 keep state").count(), 2);
        assert!(
            !text.contains("quick"),
            "never cut the user's own rules short"
        );
        let v4 = script(Ports {
            tcp4: 1,
            tcp6: None,
        });
        assert!(!v4.contains("inet6"));
    }

    #[test]
    fn rdr_targets_are_read_back_from_pfctl_output() {
        let shown = "no rdr on lo0 inet proto tcp from any to (self) port = 0\n\
            rdr pass on lo0 inet proto tcp from any to ! <pf_skip4> -> 127.0.0.1 port 4001\n\
            rdr pass on lo0 inet6 proto tcp from any to ! <pf_skip6> -> ::1 port 4002\n";
        assert_eq!(rdr_targets(shown), vec![(4001, false), (4002, true)]);
        assert!(rdr_targets("").is_empty());
        let ours = script(Ports {
            tcp4: 7,
            tcp6: None,
        });
        assert_eq!(rdr_targets(&ours), vec![(7, false)]);
    }

    #[test]
    fn token_and_hooks_are_parsed_from_pfctl_output() {
        assert_eq!(
            parse_token("No ALTQ support in kernel\npf enabled\nToken : 1234567890\n").as_deref(),
            Some("1234567890")
        );
        assert_eq!(parse_token("pf enabled\n"), None);
        let nat = "nat-anchor \"com.apple/*\" all\nrdr-anchor \"com.apple/*\" all\n";
        let filter =
            "scrub-anchor \"com.apple/*\" all fragment reassemble\nanchor \"com.apple/*\" all\n";
        assert!(hooks_present(nat, filter));
        assert!(!hooks_present("", filter));
    }
}
