//! One policy decision and one accounting guard per accepted TCP tunnel.

use super::dial::Dial;
use super::protocol::{Command, Reply};
use super::{
    next_connection_id, Blocked, ClientProcess, Endpoint, Request, Session, UPSTREAM_HANDSHAKE,
};
use crate::{sniff, LoopGuard};
use anyhow::{Context, Result};
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    AdvancedProtectionConfig, ConnectionRecord, ConnectionState, FlowQuery, MatchOutcome,
    MemLogCategory, MemLogLevel, RuleAction, RuleSource, TransportProtocol,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{
    split, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::net::TcpStream;
use tokio::time::timeout;

impl Session {
    /// Whether a host name read from the client's first bytes could change
    /// what happens to a tunnel requested by address.
    fn wants_host(&self, command: Command, process: &ClientProcess, ip: IpAddr, port: u16) -> bool {
        matches!(
            command,
            Command::SocksConnect
                | Command::Socks4Connect
                | Command::HttpConnect
                | Command::HttpPlain
        ) && self.port.as_ref().is_none_or(|p| p.config.follow_rules)
            && sniff::policy_wants_host(
                &self.dns,
                &self.loop_guard,
                &self.rules,
                (process.pid, &process.name, &process.path),
                SocketAddr::new(ip, port),
                TransportProtocol::Tcp,
            )
    }

    pub(super) async fn relay(
        self,
        mut client: BufReader<TcpStream>,
        process: ClientProcess,
        request: Request,
    ) -> Result<()> {
        let Request {
            command,
            mut target,
            initial_payload,
        } = request;
        // A FakeIP destination is restored to its domain before any rule runs;
        // one that is no longer mapped is refused instead of dialed.
        if let Ok(ip) = target.host.parse::<IpAddr>() {
            match crate::dns::restore(crate::dns::current().as_deref(), ip) {
                crate::dns::FakeLookup::Domain(domain) => target.host = domain,
                crate::dns::FakeLookup::Unmapped => {
                    self.telemetry.mem_logs().push(
                        MemLogLevel::Warn,
                        MemLogCategory::Bypass,
                        "fakeip",
                        format!(
                            "Refused unmapped FakeIP destination {}:{}",
                            target.host, target.port
                        ),
                    );
                    return Err(super::Blocked("unmapped FakeIP destination").into());
                }
                crate::dns::FakeLookup::NotFake => {}
            }
        }
        const MAX_SNIFF_BYTES: usize = 16 * 1024;
        const SNIFF_MORE_WAIT: Duration = Duration::from_secs(2);
        let dst_ip = target.host.parse::<IpAddr>().ok();
        // A client that only hands over an address names the site in its first
        // bytes. Plain HTTP already carries the request head in `initial_payload`;
        // tunnelled commands send them once the tunnel is confirmed, so confirm
        // first when a domain rule may still decide (a refusal is then a reset).
        let mut confirmed = false;
        let mut announced = None;
        let mut sniffed_bytes = Vec::new();
        if dst_ip.is_some_and(|ip| self.wants_host(command, &process, ip, target.port)) {
            if command == Command::HttpPlain {
                announced = sniff::tcp_host(&initial_payload).host();
            } else if client.buffer().is_empty() {
                let unspecified = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0);
                command
                    .reply(client.get_mut(), Reply::Connected(unspecified))
                    .await?;
                confirmed = true;
                announced = sniff::peek_host(client.get_ref(), target.port).await;
            } else {
                match sniff::tcp_host(client.buffer()) {
                    sniff::Found::Host(host) => announced = Some(host),
                    sniff::Found::Nothing => {}
                    sniff::Found::More => {
                        let unspecified = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0);
                        command
                            .reply(client.get_mut(), Reply::Connected(unspecified))
                            .await?;
                        confirmed = true;
                        sniffed_bytes.extend_from_slice(client.buffer());
                        let buffered = client.buffer().len();
                        client.consume(buffered);
                        let deadline = tokio::time::Instant::now() + SNIFF_MORE_WAIT;
                        let mut tmp = [0u8; 4096];
                        while sniffed_bytes.len() < MAX_SNIFF_BYTES {
                            let cap = tmp.len().min(MAX_SNIFF_BYTES - sniffed_bytes.len());
                            let Ok(Ok(n)) = tokio::time::timeout_at(
                                deadline,
                                client.get_mut().read(&mut tmp[..cap]),
                            )
                            .await
                            else {
                                break;
                            };
                            if n == 0 {
                                break;
                            }
                            sniffed_bytes.extend_from_slice(&tmp[..n]);
                            match sniff::tcp_host(&sniffed_bytes) {
                                sniff::Found::More => {}
                                done => {
                                    announced = done.host();
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        let query = FlowQuery {
            process_name: &process.name,
            process_path: &process.path,
            dst_domain: dst_ip
                .is_none()
                .then_some(target.host.as_str())
                .or(announced.as_deref()),
            dst_ip,
            dst_port: target.port,
            protocol: TransportProtocol::Tcp,
        };
        // A `geoip:` rule needs the address behind a name.
        // A port with its own fixed route does not ask the rules.
        if self.port.as_ref().is_none_or(|p| p.config.follow_rules) {
            crate::dns::learn_for(&self.rules, &query).await;
        }
        let bypass = self
            .loop_guard
            .auto_bypass_kind(
                &self.dns,
                &self.rules,
                process.pid,
                &process.name,
                &process.path,
                target.port,
            )
            .filter(|_| {
                self.port
                    .as_ref()
                    .is_none_or(|p| p.config.follow_rules && p.config.outbound_nic_id.is_none())
            })
            .and_then(|kind| {
                let preview =
                    super::port::evaluate(self.port.as_deref(), &self.rules, &query, false);
                crate::LoopGuard::bypass_applies(kind, &self.rules, &preview)
                    .then_some(kind.reason())
            });
        let outcome = if let Some(reason) = bypass {
            let (rule_name, tag) = reason.labels();
            self.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Bypass,
                &process.name,
                format!(
                    "TCP bypass ({tag}) -> {}:{} -> Direct",
                    target.host, target.port
                ),
            );
            MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: rule_name.into(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            }
        } else {
            super::port::evaluate(self.port.as_deref(), &self.rules, &query, true)
        };
        // Only a name that decided replaces the address, and only for a proxy.
        let by_name = matches!(outcome.action, RuleAction::Proxy(_)) && announced.is_some() && {
            let unnamed = FlowQuery {
                dst_domain: None,
                ..query.clone()
            };
            let plain = super::port::evaluate(self.port.as_deref(), &self.rules, &unnamed, false);
            plain.rule_id != outcome.rule_id
        };
        let proc_log_name = if process.name.is_empty() {
            "mixed-client"
        } else {
            &process.name
        };
        if !matches!(outcome.rule_source, RuleSource::LoopGuard) {
            self.telemetry.mem_logs().push(
                if matches!(outcome.action, RuleAction::Block) {
                    MemLogLevel::Warn
                } else {
                    MemLogLevel::Info
                },
                MemLogCategory::Connection,
                proc_log_name,
                format!(
                    "TCP {}:{} [{}] -> {}",
                    target.host,
                    target.port,
                    outcome.rule_name,
                    outcome.action.summary()
                ),
            );
        }
        let node = match &outcome.action {
            RuleAction::Proxy(id) => self.rules.lookup_route(id),
            _ => None,
        };
        let nic = match &outcome.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => outcome
                .via_nic
                .clone()
                .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
        };
        let elapsed = self.started.elapsed().as_millis() as u64;
        let record = ConnectionRecord {
            id: next_connection_id(),
            timestamp_ms: (SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64)
                .saturating_sub(elapsed),
            pid: process.pid,
            process_name: if process.name.is_empty() {
                "mixed-client".into()
            } else {
                process.name.clone()
            },
            process_path: process.path.clone(),
            protocol: TransportProtocol::Tcp,
            is_ipv6: dst_ip.is_some_and(|ip| ip.is_ipv6()),
            src_addr: self.peer.to_string(),
            dst_host: announced.clone().unwrap_or_else(|| target.host.clone()),
            dst_ip,
            dst_port: target.port,
            rule_name: outcome.rule_name,
            rule_source: outcome.rule_source,
            action_label: outcome.action.summary(),
            engine_used: self.mode,
            nic_name: nic.unwrap_or_else(|| "System".into()),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: elapsed,
            state: ConnectionState::Active,
            failure: None,
        };
        let flow = self
            .telemetry
            .begin_flow(
                record,
                outcome.eval_ns,
                &outcome.action,
                self.protection.handle_direct_connections,
            )
            .on_port(self.port.as_ref().map(|p| &p.meter));
        let named = announced
            .as_deref()
            .filter(|_| by_name)
            .map(|host| Endpoint::new(host, target.port))
            .transpose()?;
        let dial = Dial {
            target: named.as_ref().unwrap_or(&target),
            query: &query,
            action: &outcome.action,
            via_nic: outcome.via_nic.as_deref(),
            nic_missing_policy: outcome.nic_missing_policy,
            rules: &self.rules,
            port: self.port.as_deref(),
            listener: self.listener,
            client: self.peer.ip(),
            guard: &self.loop_guard,
            protection: &self.protection,
            dns: &self.dns,
        };
        let proxied_route = matches!(outcome.action, RuleAction::Proxy(_));
        let start = Instant::now();
        let result = timeout(UPSTREAM_HANDSHAKE, dial.connect(node.as_ref()))
            .await
            .unwrap_or_else(|err| Err(err.into()));
        // Long-lived tunnels must not retain retired rule tables.
        drop(self.rules);
        let mut upstream = match result {
            Ok(stream) => stream,
            Err(error) => {
                let proc_name = if process.name.is_empty() {
                    "mixed-client"
                } else {
                    &process.name
                };
                let reply = if error.is::<Blocked>() {
                    flow.block();
                    self.telemetry.mem_logs().push(
                        MemLogLevel::Warn,
                        MemLogCategory::Bypass,
                        proc_name,
                        format!("TCP blocked -> {}:{}: {error}", target.host, target.port),
                    );
                    Reply::Denied
                } else {
                    flow.fail_with(crate::failure::classify(&error, proxied_route));
                    self.telemetry.mem_logs().push(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        proc_name,
                        format!(
                            "TCP dial failed -> {}:{}: {error}",
                            target.host, target.port
                        ),
                    );
                    if error.is::<tokio::time::error::Elapsed>() {
                        Reply::Timeout
                    } else {
                        Reply::Unavailable
                    }
                };
                if confirmed {
                    crate::transparent::reset(client.get_ref());
                } else {
                    command.reply(client.get_mut(), reply).await?;
                }
                return Err(error);
            }
        };
        flow.set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
        if !confirmed {
            let bound = upstream.local_addr();
            command
                .reply(client.get_mut(), Reply::Connected(bound))
                .await?;
        }
        // Unwrap the 8 KiB handshake BufReader so steady-state relaying copies
        // directly from the kernel socket into the adaptive pump buffer.
        let mut early_tunnel_bytes = sniffed_bytes;
        early_tunnel_bytes.extend_from_slice(client.buffer());
        let client = client.into_inner();
        crate::udp_socket::configure_tcp_keepalive(&client);
        let mut name = sniff::NameProbe::new(&flow);
        name.stream(&flow, &initial_payload);
        name.stream(&flow, &early_tunnel_bytes);
        let check_dns = target.port == 53
            && (self.protection.loop_detection.infinite_dns_loop_detection
                || (node.is_some() && self.protection.block_non_a_aaaa_dns_over_proxy));
        if !check_dns && !initial_payload.is_empty() {
            if let Err(err) = write_early_payload(&mut upstream, &initial_payload, &flow).await {
                let proc_name = if process.name.is_empty() {
                    "mixed-client"
                } else {
                    &process.name
                };
                flow.fail_with(crate::failure::classify(&err, proxied_route));
                self.telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    proc_name,
                    format!(
                        "TCP early write failed -> {}:{}: {err}",
                        target.host, target.port
                    ),
                );
                return Err(err);
            }
        }
        if !check_dns && !early_tunnel_bytes.is_empty() {
            if let Err(err) = write_early_payload(&mut upstream, &early_tunnel_bytes, &flow).await {
                let proc_name = if process.name.is_empty() {
                    "mixed-client"
                } else {
                    &process.name
                };
                flow.fail_with(crate::failure::classify(&err, proxied_route));
                self.telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    proc_name,
                    format!(
                        "TCP early write failed -> {}:{}: {err}",
                        target.host, target.port
                    ),
                );
                return Err(err);
            }
        }
        // Plain sockets can move bulk data without copying it through here.
        #[cfg(target_os = "linux")]
        if let Some(upstream) = upstream.tcp_ref().filter(|_| !check_dns) {
            let transfer = tokio::select! {
                biased;
                _ = flow.aborted() => {
                    flow.close();
                    return Ok(());
                }
                res = crate::transparent::zero_copy::relay(&client, upstream, &flow, name) => {
                    res.map_err(anyhow::Error::from)
                }
            };
            return finish(
                &self.telemetry,
                flow,
                &process,
                &target,
                proxied_route,
                transfer.map(drop),
            );
        }
        let (client_in, client_out) = split(client);
        let (upstream_in, upstream_out) = split(upstream);
        let dns_arg = check_dns.then_some((&*self.loop_guard, &*self.protection, node.is_some()));
        let transfer = tokio::select! {
            biased;
            _ = flow.aborted() => {
                flow.close();
                return Ok(());
            }
            res = async {
                let up_activity = AtomicU64::new(0);
                let down_activity = AtomicU64::new(0);
                if check_dns && (!initial_payload.is_empty() || !early_tunnel_bytes.is_empty()) {
                    let mut pre = initial_payload;
                    pre.extend_from_slice(&early_tunnel_bytes);
                    let chained = std::io::Cursor::new(pre).chain(client_in);
                    // Port 53 carries DNS messages, not a host name.
                    relay_with_idle_drain_timeout(
                        pump(
                            chained,
                            upstream_out,
                            &flow,
                            true,
                            dns_arg,
                            sniff::NameProbe::off(),
                            Some(&up_activity),
                        ),
                        pump(
                            upstream_in,
                            client_out,
                            &flow,
                            false,
                            None,
                            sniff::NameProbe::off(),
                            Some(&down_activity),
                        ),
                        &up_activity,
                        &down_activity,
                    )
                    .await
                } else {
                    relay_with_idle_drain_timeout(
                        pump(
                            client_in,
                            upstream_out,
                            &flow,
                            true,
                            dns_arg,
                            name,
                            Some(&up_activity),
                        ),
                        pump(
                            upstream_in,
                            client_out,
                            &flow,
                            false,
                            None,
                            sniff::NameProbe::off(),
                            Some(&down_activity),
                        ),
                        &up_activity,
                        &down_activity,
                    )
                    .await
                }
            } => res,
        };
        finish(
            &self.telemetry,
            flow,
            &process,
            &target,
            proxied_route,
            transfer,
        )
    }
}

/// Record how a tunnel ended.
fn finish(
    telemetry: &proxyfilter_core::TelemetryStore,
    flow: FlowGuard,
    process: &ClientProcess,
    target: &Endpoint,
    proxied_route: bool,
    transfer: Result<()>,
) -> Result<()> {
    match transfer {
        Ok(()) => {
            flow.close();
            Ok(())
        }
        Err(err) => {
            let proc_name = if process.name.is_empty() {
                "mixed-client"
            } else {
                &process.name
            };
            if err.is::<Blocked>() {
                flow.block();
                telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    proc_name,
                    format!(
                        "TCP stream blocked -> {}:{}: {err}",
                        target.host, target.port
                    ),
                );
            } else {
                flow.end_relay(crate::failure::classify(&err, proxied_route));
                telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    proc_name,
                    format!(
                        "TCP relay closed with error -> {}:{}: {err}",
                        target.host, target.port
                    ),
                );
            }
            Err(err)
        }
    }
}

/// Maximum idle time (with zero bytes relayed) to wait for the opposite
/// direction after one side half-closes. Active downloads keep resetting the
/// window so long transfers after a client half-close are never cut off.
const HALF_CLOSE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

async fn relay_with_idle_drain_timeout(
    upload: impl std::future::Future<Output = Result<()>>,
    download: impl std::future::Future<Output = Result<()>>,
    up_activity: &AtomicU64,
    down_activity: &AtomicU64,
) -> Result<()> {
    relay_with_idle_timeout(
        upload,
        download,
        up_activity,
        down_activity,
        HALF_CLOSE_IDLE_TIMEOUT,
    )
    .await
}

async fn drain_while_active(
    other: impl std::future::Future<Output = Result<()>>,
    activity: &AtomicU64,
    idle_timeout: Duration,
) -> Result<()> {
    tokio::pin!(other);
    let mut last = activity.load(Ordering::Relaxed);
    loop {
        match timeout(idle_timeout, &mut other).await {
            Ok(res) => return res,
            Err(_) => {
                let now = activity.load(Ordering::Relaxed);
                if now == last {
                    return Ok(());
                }
                last = now;
            }
        }
    }
}

async fn relay_with_idle_timeout(
    upload: impl std::future::Future<Output = Result<()>>,
    download: impl std::future::Future<Output = Result<()>>,
    up_activity: &AtomicU64,
    down_activity: &AtomicU64,
    idle_timeout: Duration,
) -> Result<()> {
    tokio::pin!(upload);
    tokio::pin!(download);
    tokio::select! {
        res = &mut upload => {
            res?;
            drain_while_active(download, down_activity, idle_timeout).await
        }
        res = &mut download => {
            res?;
            drain_while_active(upload, up_activity, idle_timeout).await
        }
    }
}

async fn write_early_payload(
    upstream: &mut (impl AsyncWrite + Unpin),
    payload: &[u8],
    flow: &FlowGuard,
) -> Result<()> {
    let mut pending = payload;
    while !pending.is_empty() {
        let n = upstream.write(pending).await?;
        if n == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into());
        }
        flow.add_bytes(n as u64, 0);
        pending = &pending[n..];
    }
    upstream.flush().await?;
    Ok(())
}

const MIN_PUMP_BUF: usize = 16 * 1024;
const MAX_PUMP_BUF: usize = 128 * 1024;

async fn pump(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    flow: &FlowGuard,
    upload: bool,
    dns: Option<(&LoopGuard, &AdvancedProtectionConfig, bool)>,
    mut name: sniff::NameProbe,
    activity: Option<&AtomicU64>,
) -> Result<()> {
    let mut buf = vec![0; MIN_PUMP_BUF];
    loop {
        let n = if let Some((guard, protection, proxied)) = dns {
            if input.read(&mut buf[..1]).await? == 0 {
                break;
            }
            // Do not forward even a prefix until the entire question is validated.
            let frame = timeout(Duration::from_secs(10), async {
                buf[1] = input.read_u8().await?;
                let end = 2 + u16::from_be_bytes([buf[0], buf[1]]) as usize;
                if buf.len() < end {
                    buf.resize(end, 0);
                }
                input.read_exact(&mut buf[2..end]).await?;
                Ok::<_, std::io::Error>(end)
            })
            .await
            .context("incomplete TCP DNS frame")??;
            Blocked::check(guard.check_dns_query(&buf[2..frame], proxied, protection))?;
            frame
        } else {
            input.read(&mut buf).await?
        };
        if n == 0 {
            break;
        }
        name.stream(flow, &buf[..n]);
        let was_full = dns.is_none() && n == buf.len();
        let mut pending = &buf[..n];
        let mut chunk_written = 0u64;
        while !pending.is_empty() {
            match output.write(pending).await {
                Ok(0) => {
                    if chunk_written > 0 {
                        if upload {
                            flow.add_bytes(chunk_written, 0);
                        } else {
                            flow.add_bytes(0, chunk_written);
                        }
                    }
                    return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into());
                }
                Ok(sent) => {
                    chunk_written += sent as u64;
                    pending = &pending[sent..];
                }
                Err(err) => {
                    if chunk_written > 0 {
                        if upload {
                            flow.add_bytes(chunk_written, 0);
                        } else {
                            flow.add_bytes(0, chunk_written);
                        }
                    }
                    return Err(err.into());
                }
            }
        }
        if upload {
            flow.add_bytes(chunk_written, 0);
        } else {
            flow.add_bytes(0, chunk_written);
        }
        if let Some(counter) = activity {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        // Flush buffered transports (Shadowsocks AEAD / TLS) after each relayed
        // chunk so request-response protocols never deadlock waiting for a reply.
        output.flush().await?;
        // Zero-delay adaptive upsizing: idle/chatty streams stay at 16 KiB,
        // while saturated streams immediately double up to 128 KiB.
        if was_full && buf.len() < MAX_PUMP_BUF {
            buf.resize((buf.len() * 2).min(MAX_PUMP_BUF), 0);
        }
    }
    // Preserve TCP half-close semantics so the other direction can drain;
    // ignore peer-already-closed errors so `try_join!` never cuts off tail bytes.
    if let Err(err) = output.shutdown().await {
        if !crate::transparent::is_peer_closed_error(err.kind()) {
            return Err(err.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct ShutdownErrWriter {
        written: Vec<u8>,
        err_kind: io::ErrorKind,
    }

    impl AsyncWrite for ShutdownErrWriter {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.written.extend_from_slice(buf);
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::from(self.err_kind)))
        }
    }

    #[tokio::test]
    async fn pump_ignores_peer_closed_shutdown_so_opposite_direction_drains() {
        let store = std::sync::Arc::new(proxyfilter_core::TelemetryStore::new());
        let record = ConnectionRecord {
            id: 1,
            timestamp_ms: 0,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            protocol: TransportProtocol::Tcp,
            is_ipv6: false,
            src_addr: "127.0.0.1:1".into(),
            dst_host: "127.0.0.1".into(),
            dst_ip: None,
            dst_port: 80,
            rule_name: "test".into(),
            rule_source: RuleSource::User,
            action_label: "Direct".into(),
            engine_used: proxyfilter_core::EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        };
        let flow = store.begin_flow(record, 0, &RuleAction::Direct, true);

        for kind in [
            io::ErrorKind::NotConnected,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
        ] {
            let writer = ShutdownErrWriter {
                written: Vec::new(),
                err_kind: kind,
            };
            let up = pump(
                std::io::Cursor::new(b"req".as_slice()),
                writer,
                &flow,
                true,
                None,
                sniff::NameProbe::off(),
                None,
            );
            let down = async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let mut out = Vec::new();
                pump(
                    std::io::Cursor::new(b"tail-payload".as_slice()),
                    &mut out,
                    &flow,
                    false,
                    None,
                    sniff::NameProbe::off(),
                    None,
                )
                .await?;
                Ok::<_, anyhow::Error>(out)
            };
            let ((), drained) = tokio::try_join!(up, down).unwrap();
            assert_eq!(drained, b"tail-payload", "kind={kind:?}");
        }
    }

    #[tokio::test]
    async fn write_early_payload_and_pump_flush_buffered_writer_immediately() {
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct BufferedState {
            staged: Vec<u8>,
            flushed: Vec<u8>,
            flush_count: usize,
        }

        struct BufferedFlushWriter(Arc<Mutex<BufferedState>>);

        impl AsyncWrite for BufferedFlushWriter {
            fn poll_write(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<io::Result<usize>> {
                self.0.lock().unwrap().staged.extend_from_slice(buf);
                Poll::Ready(Ok(buf.len()))
            }

            fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                let mut state = self.0.lock().unwrap();
                let staged = std::mem::take(&mut state.staged);
                state.flushed.extend_from_slice(&staged);
                state.flush_count += 1;
                Poll::Ready(Ok(()))
            }

            fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }
        }

        let store = Arc::new(proxyfilter_core::TelemetryStore::new());
        let record = ConnectionRecord {
            id: 2,
            timestamp_ms: 0,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            protocol: TransportProtocol::Tcp,
            is_ipv6: false,
            src_addr: "127.0.0.1:2".into(),
            dst_host: "127.0.0.1".into(),
            dst_ip: None,
            dst_port: 80,
            rule_name: "test".into(),
            rule_source: RuleSource::User,
            action_label: "Direct".into(),
            engine_used: proxyfilter_core::EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        };
        let flow = store.begin_flow(record, 0, &RuleAction::Direct, true);

        let state = Arc::new(Mutex::new(BufferedState::default()));
        let mut early_writer = BufferedFlushWriter(Arc::clone(&state));
        write_early_payload(&mut early_writer, b"early-head", &flow)
            .await
            .unwrap();
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.flushed, b"early-head");
            assert!(guard.staged.is_empty());
            assert_eq!(guard.flush_count, 1);
        }

        let (mut tx, rx) = tokio::io::duplex(256);
        let pump_state = Arc::new(Mutex::new(BufferedState::default()));
        let pump_writer = BufferedFlushWriter(Arc::clone(&pump_state));
        let task = tokio::spawn(async move {
            pump(
                rx,
                pump_writer,
                &flow,
                true,
                None,
                sniff::NameProbe::off(),
                None,
            )
            .await
        });
        tx.write_all(b"req-chunk").await.unwrap();
        // Even while the client keeps the stream open (no EOF), `pump` must flush
        // the chunk so the upstream receives it and can answer.
        let mut waited = 0;
        loop {
            let flushed = pump_state.lock().unwrap().flushed.as_slice() == b"req-chunk";
            if flushed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
            waited += 1;
            assert!(waited < 100, "pump did not flush chunk before EOF");
        }
        assert!(pump_state.lock().unwrap().staged.is_empty());
        drop(tx);
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn relay_with_idle_timeout_bounds_stalled_half_close_and_keeps_active_downloads_alive() {
        let up_act = AtomicU64::new(0);
        let down_act = AtomicU64::new(0);
        timeout(
            Duration::from_secs(2),
            relay_with_idle_timeout(
                async { Ok(()) },
                std::future::pending::<Result<()>>(),
                &up_act,
                &down_act,
                Duration::from_millis(40),
            ),
        )
        .await
        .expect("stalled opposite half must finish after idle timeout")
        .unwrap();

        // Active download that keeps transferring past the per-window idle timeout must finish.
        let up_act2 = AtomicU64::new(0);
        let down_act2 = AtomicU64::new(0);
        let completed = AtomicU64::new(0);
        relay_with_idle_timeout(
            async { Ok(()) },
            async {
                for _ in 0..5 {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    down_act2.fetch_add(1, Ordering::Relaxed);
                }
                completed.store(1, Ordering::Relaxed);
                Ok(())
            },
            &up_act2,
            &down_act2,
            Duration::from_millis(60),
        )
        .await
        .unwrap();
        assert_eq!(completed.load(Ordering::Relaxed), 1);

        let err = relay_with_idle_timeout(
            async { Ok(()) },
            async {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Err(anyhow::anyhow!("tail-error"))
            },
            &up_act,
            &down_act,
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("tail-error"));
    }

    #[tokio::test]
    async fn http_plain_socks4_and_pipelined_http_connect_sniff_domain_rules() {
        use proxyfilter_core::RoutingRule;
        use std::sync::Arc;
        use tokio::net::TcpListener;
        use tokio::sync::watch;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mixed_addr = listener.local_addr().unwrap();
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let block_rule = RoutingRule {
            id: "block-domain".into(),
            name: "block-domain".into(),
            enabled: true,
            domains: vec!["*.blocked.test".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        ctx.rules
            .hot_reload(vec![block_rule], vec![], RuleAction::Direct);
        let (_stop, rx) = watch::channel(false);
        tokio::spawn(super::super::serve_listener(listener, Arc::clone(&ctx), rx));

        // 1. Plain HTTP proxy with IP URI + domain Host header must sniff Host.
        let mut plain = TcpStream::connect(mixed_addr).await.unwrap();
        plain
            .write_all(b"GET http://198.51.100.7:80/ HTTP/1.1\r\nHost: plain.blocked.test\r\n\r\n")
            .await
            .unwrap();
        let mut resp = Vec::new();
        timeout(Duration::from_secs(3), plain.read_to_end(&mut resp))
            .await
            .unwrap()
            .unwrap();
        assert!(
            resp.starts_with(b"HTTP/1.1 403"),
            "expected 403 for blocked HttpPlain Host, got {:?}",
            String::from_utf8_lossy(&resp)
        );

        // 2. SOCKS4 IPv4 CONNECT must participate in domain sniffing.
        let mut s4 = TcpStream::connect(mixed_addr).await.unwrap();
        s4.write_all(&[4, 1, 0, 80, 198, 51, 100, 7, 0])
            .await
            .unwrap();
        let mut s4_reply = [0u8; 8];
        timeout(Duration::from_secs(3), s4.read_exact(&mut s4_reply))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&s4_reply[..2], &[0, 90]);
        s4.write_all(b"GET / HTTP/1.1\r\nHost: s4.blocked.test\r\n\r\n")
            .await
            .unwrap();
        let mut sink = [0u8; 16];
        let _ = timeout(Duration::from_secs(3), s4.read(&mut sink)).await;
        let mut waited = 0;
        while !ctx
            .telemetry
            .snapshot(16)
            .recent_connections
            .iter()
            .any(|c| c.dst_host == "s4.blocked.test" && c.state == ConnectionState::Blocked)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
            waited += 1;
            assert!(waited < 200, "SOCKS4 sniffed block was not recorded");
        }

        // 3. Pipelined HTTP CONNECT with partial HTTP request (`Found::More`) must
        //    still reply 200, read the rest, and enforce the domain rule.
        let mut pipe_block = TcpStream::connect(mixed_addr).await.unwrap();
        pipe_block
            .write_all(
                b"CONNECT 198.51.100.7:80 HTTP/1.1\r\nHost: 198.51.100.7:80\r\n\r\n\
                  GET / HTTP/1.1\r\n",
            )
            .await
            .unwrap();
        let mut ok_head = [0u8; 39];
        timeout(Duration::from_secs(3), pipe_block.read_exact(&mut ok_head))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&ok_head, b"HTTP/1.1 200 Connection Established\r\n\r\n");
        pipe_block
            .write_all(b"Host: pipe.blocked.test\r\n\r\n")
            .await
            .unwrap();
        let _ = timeout(Duration::from_secs(3), pipe_block.read(&mut sink)).await;
        let mut waited = 0;
        while !ctx
            .telemetry
            .snapshot(16)
            .recent_connections
            .iter()
            .any(|c| c.dst_host == "pipe.blocked.test" && c.state == ConnectionState::Blocked)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
            waited += 1;
            assert!(
                waited < 200,
                "pipelined HTTP CONNECT sniffed block was not recorded"
            );
        }

        // 4. Pipelined HTTP CONNECT (`Found::More`) to an allowed host must preserve
        //    both the initially buffered prefix and follow-up bytes in order.
        let expected = b"GET / HTTP/1.1\r\nHost: ok.allowed.test\r\n\r\n";
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_port = echo.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo.accept().await {
                let mut buf = vec![0u8; expected.len()];
                if s.read_exact(&mut buf).await.is_ok() {
                    let _ = s.write_all(&buf).await;
                }
            }
        });
        let mut pipe_ok = TcpStream::connect(mixed_addr).await.unwrap();
        pipe_ok
            .write_all(
                format!(
                    "CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\n\
                     Host: 127.0.0.1:{echo_port}\r\n\r\n\
                     GET / HTTP/1.1\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut ok_head2 = [0u8; 39];
        timeout(Duration::from_secs(3), pipe_ok.read_exact(&mut ok_head2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&ok_head2, b"HTTP/1.1 200 Connection Established\r\n\r\n");
        pipe_ok
            .write_all(b"Host: ok.allowed.test\r\n\r\n")
            .await
            .unwrap();
        let mut echoed = vec![0u8; expected.len()];
        timeout(Duration::from_secs(3), pipe_ok.read_exact(&mut echoed))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(echoed.as_slice(), expected.as_slice());
    }
}
