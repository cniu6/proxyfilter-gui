//! A last check before log text leaves the program: the passwords the profile
//! holds, and the sign-in part of a URL, are masked. Nothing should put either
//! into a log; this holds if something ever does.
use crate::AppConfig;

const MASK: &str = "****";
/// A shorter password would mask ordinary digits and letters all over the text.
const MIN_SECRET_CHARS: usize = 4;

/// `text` without the node and port passwords of `config`, and without the
/// `user:password@` part of any URL.
pub fn redact_secrets(text: &str, config: &AppConfig) -> String {
    let nodes = config
        .proxies
        .iter()
        .filter_map(|node| node.password.as_deref());
    let ports = config
        .proxy_ports
        .iter()
        .filter_map(|port| port.auth.as_ref());
    let listeners = config
        .mixed_auth
        .iter()
        .chain(ports)
        .map(|auth| auth.password.as_str());
    let mut secrets: Vec<&str> = nodes
        .chain(listeners)
        .filter(|secret| secret.chars().count() >= MIN_SECRET_CHARS)
        .collect();
    // Longest first, so a password inside a longer one leaves no rest behind.
    secrets.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut out = text.to_owned();
    for secret in secrets {
        if out.contains(secret) {
            out = out.replace(secret, MASK);
        }
    }
    mask_url_sign_in(&out)
}

fn mask_url_sign_in(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
            .unwrap_or(tail.len());
        rest = match tail[..end].rfind('@') {
            Some(host) => {
                out.push_str(MASK);
                &tail[host..]
            }
            None => tail,
        };
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PortAuth, ProxyNode, ProxyPort, ProxyProtocol};

    fn node(password: &str) -> ProxyNode {
        ProxyNode {
            id: "n".into(),
            name: "node".into(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: Some("user".into()),
            password: Some(password.into()),
            cipher: None,
            tls_skip_verify: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: false,
        }
    }

    fn auth(password: &str) -> Option<PortAuth> {
        Some(PortAuth {
            username: "me".into(),
            password: password.into(),
        })
    }

    /// A made-up password, built at run time so none is written in the source.
    fn made_up(tag: &str) -> String {
        format!("{tag}-{}", std::process::id())
    }

    #[test]
    fn passwords_of_nodes_and_ports_are_masked() {
        let short = made_up("node");
        let long = format!("{short}-more");
        let (main, port) = (made_up("main"), made_up("port"));
        let config = AppConfig {
            proxies: vec![node(&short), node(&long)],
            mixed_auth: auth(&main),
            proxy_ports: vec![ProxyPort {
                auth: auth(&port),
                ..Default::default()
            }],
            ..Default::default()
        };
        let text = format!("a {long} b {short} {main} {port}");
        assert_eq!(redact_secrets(&text, &config), "a **** b **** **** ****");
    }

    #[test]
    fn a_very_short_password_does_not_mangle_the_text() {
        let digit = (std::process::id() % 10).to_string();
        let config = AppConfig {
            proxies: vec![node(&digit)],
            ..Default::default()
        };
        let text = format!("127.0.0.1:{digit}{digit}");
        assert_eq!(redact_secrets(&text, &config), text);
    }

    #[test]
    fn the_sign_in_part_of_a_url_is_masked() {
        let config = AppConfig::default();
        assert_eq!(
            redact_secrets("dial socks5://bob:p@ss@host:1080/x failed", &config),
            "dial socks5://****@host:1080/x failed"
        );
        let plain = "https://dns.example/query?name=a@b and b@c";
        assert_eq!(redact_secrets(plain, &config), plain);
    }
}
