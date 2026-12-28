//! On-demand exit address check through the running local listener.
//!
//! The request goes into the Mixed port exactly like an app's would (HTTP
//! CONNECT), so the address shown is the one the current rules give that
//! traffic: direct, a node or a group. Only a plain `GET /` for an address
//! echo is sent; no credentials, cookies or local data. The connection shows
//! up in the connection log like any other, and the result names the rule and
//! route it took.
//!
//! One site that is slow or blocked on the chosen route must not fail the
//! check, so the next one is asked when the one before fails or stays quiet.

pub(crate) use super::shared::{ExitCheck, ExitRoute};
use super::{notices, UnifiedCore};
use crate::{i18n::engines as tr, problem::Problem};
use anyhow::{ensure, Result};
use parking_lot::RwLock;
use proxyfilter_core::PortAuth;
use proxyfilter_core::TelemetryStore;
use proxyfilter_engine::EngineStatus;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, timeout};

/// Plain-text address echoes reachable over port 80, so no TLS is needed.
pub(super) const ECHO_HOSTS: [&str; 3] = [
    "api.ipify.org",
    "ipv4.icanhazip.com",
    "checkip.amazonaws.com",
];
/// How long a site may stay quiet before the next one is asked as well.
const HEDGE: Duration = Duration::from_secs(3);
const TIMEOUT: Duration = Duration::from_secs(12);
/// Enough for the status line, headers and one address; anything longer is not an echo.
const MAX_REPLY: usize = 8 * 1024;

/// The last check and the listener it went through; a result for another
/// address is never shown.
#[derive(Default)]
pub(super) struct ExitIp(RwLock<Option<(SocketAddr, State)>>);

enum State {
    Running(AbortHandle),
    Done(ExitCheck),
}

impl UnifiedCore {
    /// Start one exit address check through the running listener.
    pub(crate) fn check_exit_ip(&self) -> Result<()> {
        ensure!(
            self.engine_status() == EngineStatus::Running && self.main_listener_running(),
            Problem::new(tr::exit_needs_listener, "PF4010")
        );
        let (local, login) = {
            let cfg = self.config.read();
            ensure!(
                cfg.mixed_protocol.accepts_http(),
                Problem::new(tr::needs_http, "PF4015")
            );
            (
                self.lifecycle.main_socket(&cfg)?,
                login_header(cfg.mixed_auth.as_ref()),
            )
        };
        let slot = Arc::clone(&self.lifecycle.exit_ip);
        let mut current = slot.0.write();
        if let Some((_, State::Running(task))) = current.take() {
            task.abort();
        }
        let weak = Arc::downgrade(&slot);
        let telemetry = Arc::clone(&self.telemetry);
        let task = self.runtime().spawn(async move {
            let result = run(local, login, &telemetry).await;
            if let Some(slot) = weak.upgrade() {
                let mut current = slot.0.write();
                if matches!(&*current, Some((_, State::Running(h))) if h.id() == tokio::task::id())
                {
                    if let ExitCheck::Failed { problem, .. } = &result {
                        notices::check_failed(telemetry.mem_logs(), *problem);
                    }
                    *current = Some((local, State::Done(result)));
                }
            }
        });
        *current = Some((local, State::Running(task.abort_handle())));
        Ok(())
    }

    /// The last check for the listener address that is saved now.
    pub(crate) fn exit_ip(&self) -> Option<ExitCheck> {
        let local = self.lifecycle.main_socket(&self.config.read()).ok()?;
        match &*self.lifecycle.exit_ip.0.read() {
            Some((addr, state)) if *addr == local => Some(match state {
                State::Running(_) => ExitCheck::Running,
                State::Done(check) => check.clone(),
            }),
            _ => None,
        }
    }
}

/// The header that passes the main port's password, when it has one.
fn login_header(auth: Option<&PortAuth>) -> String {
    let Some(auth) = auth else {
        return String::new();
    };
    let token = proxyfilter_engine::basic_token(&auth.username, &auth.password);
    format!("Proxy-Authorization: Basic {token}\r\n")
}

/// One whole check: ask the echo sites, then look up how the rules routed it.
async fn run(local: SocketAddr, login: String, telemetry: &TelemetryStore) -> ExitCheck {
    let started = Instant::now();
    // The client address of each attempt, by which the connection list knows it.
    let sent: Arc<[OnceLock<SocketAddr>; ECHO_HOSTS.len()]> = Arc::default();
    let attempts = {
        let sent = Arc::clone(&sent);
        hedged(ECHO_HOSTS.len(), HEDGE, move |index| {
            let (login, sent) = (login.clone(), Arc::clone(&sent));
            async move {
                let mut stream = TcpStream::connect(local)
                    .await
                    .map_err(|_| Problem::new(tr::exit_no_listener, "PF4011"))?;
                if let Ok(client) = stream.local_addr() {
                    let _ = sent[index].set(client);
                }
                connect_and_get(&mut stream, ECHO_HOSTS[index], &login).await
            }
        })
    };
    let outcome = timeout(TIMEOUT, attempts).await;
    let ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    // The site that answered, else the first one asked.
    let index = match &outcome {
        Ok(Ok((index, _))) => *index,
        _ => 0,
    };
    let route = sent[index]
        .get()
        .and_then(|client| route_of(telemetry, *client));
    match outcome {
        Ok(Ok((_, ip))) => ExitCheck::Found { ip, ms, route },
        Ok(Err(problem)) => ExitCheck::Failed { problem, route },
        Err(_) => ExitCheck::Failed {
            problem: Problem::new(tr::exit_timeout, "PF4013"),
            route,
        },
    }
}

/// Start attempt 0, then the next one whenever the last has failed or `wait`
/// has passed. The first success wins; if all fail, the first failure counts.
async fn hedged<T, F, Fut>(count: usize, wait: Duration, attempt: F) -> Result<(usize, T), Problem>
where
    T: Send + 'static,
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Result<T, Problem>> + Send + 'static,
{
    let mut running = JoinSet::new();
    let mut next = 0;
    let mut failure = None;
    loop {
        if running.is_empty() && next < count {
            let work = attempt(next);
            let index = next;
            running.spawn(async move { (index, work.await) });
            next += 1;
        }
        tokio::select! {
            done = running.join_next() => match done {
                Some(Ok((index, Ok(value)))) => return Ok((index, value)),
                Some(Ok((index, Err(problem)))) => {
                    if index == 0 || failure.is_none() {
                        failure = Some(problem);
                    }
                }
                Some(Err(_)) => {}
                None => break,
            },
            _ = sleep(wait), if next < count => {
                let work = attempt(next);
                let index = next;
                running.spawn(async move { (index, work.await) });
                next += 1;
            }
        }
    }
    Err(failure.unwrap_or_else(|| Problem::new(tr::exit_refused, "PF4012")))
}

/// The newest connection this client address opened, if the list records it.
fn route_of(telemetry: &TelemetryStore, client: SocketAddr) -> Option<ExitRoute> {
    let client = client.to_string();
    telemetry
        .snapshot(usize::MAX)
        .recent_connections
        .into_iter()
        .filter(|row| row.src_addr == client)
        .max_by_key(|row| row.id)
        .map(|row| ExitRoute {
            source: row.rule_source,
            rule: row.rule_name,
            action: row.action_label,
            failure: row.failure,
        })
}

/// CONNECT to the echo host, then one plain request inside the tunnel.
#[cfg(test)]
async fn exchange<S>(stream: &mut S) -> Result<IpAddr, Problem>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    connect_and_get(stream, ECHO_HOSTS[0], "").await
}

async fn connect_and_get<S>(stream: &mut S, host: &str, login: &str) -> Result<IpAddr, Problem>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let refused = || Problem::new(tr::exit_refused, "PF4012");
    let connect = format!("CONNECT {host}:80 HTTP/1.1\r\nHost: {host}:80\r\n{login}\r\n");
    stream
        .write_all(connect.as_bytes())
        .await
        .map_err(|_| refused())?;
    let head = read_head(stream).await.ok_or_else(refused)?;
    if status(&head) != Some(200) {
        return Err(refused());
    }
    let get = format!(
        "GET / HTTP/1.1\r\nHost: {host}\r\nAccept: text/plain\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(get.as_bytes())
        .await
        .map_err(|_| refused())?;
    let mut reply = Vec::new();
    let _ = stream.take(MAX_REPLY as u64).read_to_end(&mut reply).await;
    parse_reply(&reply).ok_or_else(|| Problem::new(tr::exit_bad_reply, "PF4014"))
}

/// Read up to the blank line that ends a response head, one byte at a time so
/// nothing that belongs to the tunnel is consumed.
async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_REPLY || stream.read(&mut byte).await.ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

fn status(head: &str) -> Option<u16> {
    head.lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

/// A `200` whose body holds one address. Chunk sizes and blank lines are skipped.
pub(super) fn parse_reply(reply: &[u8]) -> Option<IpAddr> {
    let text = std::str::from_utf8(reply).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    if status(head) != Some(200) {
        return None;
    }
    body.lines().find_map(|line| line.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::{exchange, hedged, parse_reply, Problem, ECHO_HOSTS};
    use std::net::IpAddr;
    use std::time::Duration;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    #[test]
    fn only_a_successful_reply_with_an_address_counts() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n203.0.113.7";
        assert_eq!(parse_reply(ok), Some("203.0.113.7".parse().unwrap()));
        let chunked =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nb\r\n2001:db8::1\r\n0\r\n\r\n";
        assert_eq!(parse_reply(chunked), Some("2001:db8::1".parse().unwrap()));
        assert_eq!(
            parse_reply(b"HTTP/1.1 403 Forbidden\r\n\r\n203.0.113.7"),
            None
        );
        assert_eq!(
            parse_reply(b"HTTP/1.1 200 OK\r\n\r\n<html>blocked</html>"),
            None
        );
        assert_eq!(parse_reply(b"203.0.113.7"), None);
    }

    #[tokio::test]
    async fn the_check_tunnels_one_plain_request_through_the_listener() {
        let (mut client, mut proxy) = duplex(4096);
        let server = tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            let n = proxy.read(&mut buf).await.unwrap();
            let connect = String::from_utf8_lossy(&buf[..n]).to_string();
            proxy
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            let n = proxy.read(&mut buf).await.unwrap();
            let get = String::from_utf8_lossy(&buf[..n]).to_string();
            proxy
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n198.51.100.9")
                .await
                .unwrap();
            drop(proxy);
            (connect, get)
        });
        let ip = exchange(&mut client).await.unwrap();
        assert_eq!(ip, "198.51.100.9".parse::<IpAddr>().unwrap());
        let (connect, get) = server.await.unwrap();
        let first = ECHO_HOSTS[0];
        assert!(connect.starts_with(&format!("CONNECT {first}:80 HTTP/1.1\r\n")));
        assert!(get.starts_with("GET / HTTP/1.1\r\n"));
        // Nothing beyond the request line and fixed headers leaves the machine.
        assert!(!get.to_ascii_lowercase().contains("cookie"));
        assert!(!get.to_ascii_lowercase().contains("authorization"));
    }

    #[tokio::test]
    async fn a_refused_tunnel_is_reported_without_sending_the_request() {
        let (mut client, mut proxy) = duplex(4096);
        let server = tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            let _ = proxy.read(&mut buf).await.unwrap();
            proxy
                .write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n")
                .await
                .unwrap();
            let mut rest = Vec::new();
            let _ = proxy.read_to_end(&mut rest).await;
            rest
        });
        let error = exchange(&mut client).await.unwrap_err();
        assert_eq!(error.code(), "PF4012");
        drop(client);
        assert!(server.await.unwrap().is_empty());
    }

    fn failed(code: &'static str) -> Problem {
        Problem::new(crate::i18n::engines::exit_refused, code)
    }

    #[tokio::test]
    async fn a_quiet_or_failing_site_does_not_stop_the_next_one() {
        // The first never answers, the second fails, the third replies.
        let won = hedged(3, Duration::from_millis(20), |index| async move {
            match index {
                0 => std::future::pending().await,
                1 => Err(failed("PF4012")),
                _ => Ok(index),
            }
        })
        .await;
        assert_eq!(won.map(|(index, _)| index).ok(), Some(2));

        let all = hedged(3, Duration::from_millis(20), |index| async move {
            Err::<(), _>(failed(if index == 0 { "PF4012" } else { "PF4014" }))
        })
        .await;
        assert_eq!(all.unwrap_err().code(), "PF4012");
    }
}
