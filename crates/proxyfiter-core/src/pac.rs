//! Manual PAC export for clients supporting the SOCKS5 PAC directive.
//! Does not serve a PAC URL, configure the OS, or change the routing rules.

use crate::issue::Issue;
use anyhow::{ensure, Context, Result};
use std::net::SocketAddr;

fn local_socket(addr: &str) -> Result<SocketAddr> {
    // Match the listener's literal localhost alias. Only format a parsed
    // SocketAddr into JavaScript so that user-supplied source cannot escape.
    let socket: SocketAddr = if let Some(port) = addr.strip_prefix("localhost:") {
        format!("127.0.0.1:{port}").parse()
    } else {
        addr.parse()
    }
    .context(Issue::PacAddress)?;
    ensure!(
        socket.ip().is_loopback() && socket.port() != 0 && !addr.contains('%'),
        Issue::PacLoopback
    );
    Ok(socket)
}

/// Format the numeric URL for a running manual PAC listener, including the
/// port and IPv6 brackets required by its Host check. Does not enable PAC.
pub fn local_pac_url(addr: &str) -> Result<String> {
    Ok(format!("http://{}/proxy.pac", local_socket(addr)?))
}

/// Render a static PAC pointing exclusively to the local Mixed listener.
/// The caller verifies that the listener is running. Does not open a socket
/// or resolve any configured hostname.
pub fn local_pac(addr: &str) -> Result<String> {
    let socket = local_socket(addr)?;
    Ok(format!(
        "function FindProxyForURL(url, host) {{\n  return \"SOCKS5 {socket}\";\n}}\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_canonical_mixed_socket_is_emitted() {
        for (addr, expected) in [
            ("localhost:17890", "127.0.0.1:17890"),
            ("127.0.0.1:1", "127.0.0.1:1"),
            ("127.0.0.2:65535", "127.0.0.2:65535"),
            ("[::1]:7890", "[::1]:7890"),
            ("[0:0:0:0:0:0:0:1]:53", "[::1]:53"),
        ] {
            assert_eq!(
                local_pac_url(addr).unwrap(),
                format!("http://{expected}/proxy.pac")
            );
            let text = local_pac(addr).unwrap();
            assert_eq!(
                text,
                format!(
                    "function FindProxyForURL(url, host) {{\n  return \"SOCKS5 {expected}\";\n}}\n"
                )
            );
            assert!(!text.contains("DIRECT"));
            assert!(!text.contains('@'));
        }
    }

    #[test]
    fn wildcard_remote_or_invalid_listeners_fail_closed() {
        for addr in [
            "",
            "127.0.0.1",
            "localhost:0",
            "127.0.0.1:0",
            "[::1]:0",
            "localhost:65536",
            "127.1:80",
            "[::]:443",
            "0.0.0.0:80",
            "[::ffff:192.0.2.1]:80",
            "[::1%3]:80",
            "[2001:db8::1]:80",
            "192.0.2.1:80",
            "node.test:80",
            "localhost.example:80",
        ] {
            assert!(local_pac(addr).is_err(), "accepted {addr}");
            assert!(local_pac_url(addr).is_err(), "accepted {addr}");
        }
    }

    #[test]
    fn credentials_and_script_fragments_are_never_echoed() {
        for addr in [
            "user:secret@127.0.0.1:8080",
            "localhost:80; DIRECT",
            "127.0.0.1:80\r\nDIRECT",
            "[::1]:80\"; alert(1); //",
            "localhost:80\0",
            "localhost:80\n",
        ] {
            assert!(local_pac_url(addr).is_err());
            let error = local_pac(addr).unwrap_err();
            assert!(!format!("{error:#}").contains(addr));
            assert!(!format!("{error:#}").contains("secret"));
        }
    }
}
