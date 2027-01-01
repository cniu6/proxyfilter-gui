//! TCP DNS (port 53) checks for engines that relay byte streams in chunks.
//!
//! A TCP DNS message is a two-byte length followed by the message. Nothing of
//! a message, not even its length prefix, is forwarded until the whole
//! question has passed the same checks Mixed applies.

use super::LoopGuard;
use proxyfilter_core::AdvancedProtectionConfig;

/// Collects one direction of a TCP port-53 stream into complete messages.
#[derive(Default)]
pub(crate) struct DnsFrames {
    pending: Vec<u8>,
}

impl DnsFrames {
    /// Add bytes from the app. Returns the bytes of every message that is now
    /// complete and allowed, or the reason the stream must be closed.
    pub fn push(
        &mut self,
        chunk: &[u8],
        guard: &LoopGuard,
        protection: &AdvancedProtectionConfig,
        proxied: bool,
    ) -> Result<Vec<u8>, &'static str> {
        self.pending.extend_from_slice(chunk);
        let mut ready = 0;
        loop {
            let rest = &self.pending[ready..];
            if rest.len() < 2 {
                break;
            }
            let end = 2 + usize::from(u16::from_be_bytes([rest[0], rest[1]]));
            if rest.len() < end {
                break;
            }
            if let Some(reason) = guard.check_dns_query(&rest[2..end], proxied, protection) {
                return Err(reason);
            }
            ready += end;
        }
        Ok(self.pending.drain(..ready).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(id: u8, qtype: u8) -> Vec<u8> {
        let q = [
            0, id, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 0, 0, qtype, 0, 1,
        ];
        [vec![0, q.len() as u8], q.to_vec()].concat()
    }

    #[test]
    fn only_whole_allowed_messages_pass() {
        let guard = LoopGuard::new();
        let protection = AdvancedProtectionConfig::default();
        let mut frames = DnsFrames::default();
        let msg = query(1, 1);
        // A split message is held back until complete, prefix included.
        assert_eq!(
            frames.push(&msg[..1], &guard, &protection, true),
            Ok(vec![])
        );
        assert_eq!(
            frames.push(&msg[1..5], &guard, &protection, true),
            Ok(vec![])
        );
        assert_eq!(
            frames.push(&msg[5..], &guard, &protection, true),
            Ok(msg.clone())
        );
        // Under the default protection config, proxied non-A/AAAA queries are allowed.
        let txt_proxied = query(2, 16);
        assert_eq!(
            frames.push(&txt_proxied, &guard, &protection, true),
            Ok(txt_proxied)
        );
        // When strict non-A/AAAA blocking is enabled, a proxied TXT question closes the stream.
        let strict = AdvancedProtectionConfig {
            block_non_a_aaaa_dns_over_proxy: true,
            ..Default::default()
        };
        assert_eq!(
            frames.push(&query(4, 16), &guard, &strict, true),
            Err("dns-type-blocked")
        );
        // Direct DNS may ask any type even with strict proxied blocking enabled.
        let mut direct = DnsFrames::default();
        let txt = query(3, 16);
        assert_eq!(direct.push(&txt, &guard, &strict, false), Ok(txt));
    }
}
