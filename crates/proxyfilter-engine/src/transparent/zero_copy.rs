//! Relay between two plain TCP sockets on Linux, moving bulk data with
//! `splice(2)` so it is not copied into this process and back.

use super::is_peer_closed_error;
use crate::sniff::NameProbe;
use proxyfilter_core::telemetry::FlowGuard;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::Interest;
use tokio::net::TcpStream;

/// A direction switches to a pipe once it has carried this much. Short
/// connections never cost the two extra file descriptors.
const SPLICE_AFTER: u64 = 1 << 20;
/// Pipe size asked for; the kernel may grant less.
const PIPE_BYTES: usize = 1 << 20;
/// Directions using a pipe at once, which bounds descriptors and pipe memory.
const MAX_PIPES: usize = 128;
static PIPES: AtomicUsize = AtomicUsize::new(0);

struct Pipe {
    read: OwnedFd,
    write: OwnedFd,
}

impl Pipe {
    fn new() -> Option<Self> {
        if PIPES.fetch_add(1, Ordering::Relaxed) >= MAX_PIPES {
            PIPES.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            PIPES.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        // SAFETY: both were just created and belong to nothing else.
        let pipe = unsafe {
            Self {
                read: OwnedFd::from_raw_fd(fds[0]),
                write: OwnedFd::from_raw_fd(fds[1]),
            }
        };
        // SAFETY: a size request on our own pipe; refusal leaves the default.
        unsafe { libc::fcntl(fds[1], libc::F_SETPIPE_SZ, PIPE_BYTES as libc::c_int) };
        Some(pipe)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        PIPES.fetch_sub(1, Ordering::Relaxed);
    }
}

fn splice(from: RawFd, to: RawFd, len: usize) -> io::Result<usize> {
    // SAFETY: both descriptors are open for the length of the call, and no
    // offsets are passed.
    let n = unsafe {
        libc::splice(
            from,
            std::ptr::null_mut(),
            to,
            std::ptr::null_mut(),
            len,
            libc::SPLICE_F_MOVE | libc::SPLICE_F_NONBLOCK,
        )
    };
    usize::try_from(n).map_err(|_| io::Error::last_os_error())
}

fn account(flow: &FlowGuard, upload: bool, n: usize) {
    let n = n as u64;
    if upload {
        flow.add_bytes(n, 0);
    } else {
        flow.add_bytes(0, n);
    }
}

async fn read(from: &TcpStream, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        from.readable().await?;
        match from.try_read(buf) {
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            done => return done,
        }
    }
}

async fn write_all(
    to: &TcpStream,
    mut data: &[u8],
    flow: &FlowGuard,
    upload: bool,
) -> io::Result<()> {
    while !data.is_empty() {
        to.writable().await?;
        match to.try_write(data) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                account(flow, upload, n);
                data = &data[n..];
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// One direction: copy, then splice once it proves to be a bulk transfer,
/// and half-close at the end.
async fn one_way(
    from: &TcpStream,
    to: &TcpStream,
    flow: &FlowGuard,
    upload: bool,
    mut name: NameProbe,
) -> io::Result<()> {
    let mut buf = vec![0u8; 32 * 1024];
    let mut copied = 0u64;
    let pipe = loop {
        let n = read(from, &mut buf).await?;
        if n == 0 {
            return finish(to);
        }
        name.stream(flow, &buf[..n]);
        write_all(to, &buf[..n], flow, upload).await?;
        if n * 4 >= buf.len() * 3 && buf.len() < 256 * 1024 {
            buf.resize((buf.len() * 2).min(256 * 1024), 0);
        }
        copied += n as u64;
        if copied >= SPLICE_AFTER {
            // Without a pipe to be had, keep copying and ask again later.
            copied = 0;
            if let Some(pipe) = Pipe::new() {
                break pipe;
            }
        }
    };
    drop(buf);
    loop {
        // The pipe is empty here, so "would block" can only mean the socket.
        let mut held = from
            .async_io(Interest::READABLE, || {
                splice(from.as_raw_fd(), pipe.write.as_raw_fd(), PIPE_BYTES)
            })
            .await?;
        if held == 0 {
            return finish(to);
        }
        while held > 0 {
            let w = to
                .async_io(Interest::WRITABLE, || {
                    splice(pipe.read.as_raw_fd(), to.as_raw_fd(), held)
                })
                .await?;
            if w == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            held -= w;
            account(flow, upload, w);
        }
    }
}

fn finish(to: &TcpStream) -> io::Result<()> {
    match socket2::SockRef::from(to).shutdown(std::net::Shutdown::Write) {
        Err(err) if !is_peer_closed_error(err.kind()) => Err(err),
        _ => Ok(()),
    }
}

/// Relay both directions until each has ended, accounting what is written.
pub(crate) async fn relay(
    client: &TcpStream,
    upstream: &TcpStream,
    flow: &FlowGuard,
    name: NameProbe,
) -> io::Result<()> {
    tokio::try_join!(
        one_way(client, upstream, flow, true, name),
        one_way(upstream, client, flow, false, NameProbe::off()),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{
        ConnectionRecord, ConnectionState, EngineMode, RuleAction, RuleSource, TelemetryStore,
        TransportProtocol,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (a, b) = tokio::join!(
            TcpStream::connect(listener.local_addr().unwrap()),
            listener.accept()
        );
        (a.unwrap(), b.unwrap().0)
    }

    fn record() -> ConnectionRecord {
        ConnectionRecord {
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
            engine_used: EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        }
    }

    #[tokio::test]
    async fn bytes_arrive_intact_and_each_side_closes_on_its_own() {
        let (mut app, client) = pair().await;
        let (upstream, mut server) = pair().await;
        let store = std::sync::Arc::new(TelemetryStore::new());
        let flow = store.begin_flow(record(), 0, &RuleAction::Direct, true);
        // Several times the threshold, so the pipe carries most of it.
        let sent: Vec<u8> = (0..5 * SPLICE_AFTER).map(|i| (i % 251) as u8).collect();
        let relaying = relay(&client, &upstream, &flow, NameProbe::off());
        let talking = async {
            let up = async {
                app.write_all(&sent).await.unwrap();
                app.shutdown().await.unwrap();
            };
            let mut got = Vec::new();
            let (_, read) = tokio::join!(up, server.read_to_end(&mut got));
            read.unwrap();
            assert_eq!(got, sent);
            // The other direction is still open after the first one ended.
            server.write_all(&sent).await.unwrap();
            drop(server);
            let mut back = Vec::new();
            app.read_to_end(&mut back).await.unwrap();
            assert_eq!(back, sent);
        };
        let (result, ()) = tokio::join!(relaying, talking);
        result.unwrap();
        flow.close();
        let seen = store.snapshot(8);
        assert_eq!(seen.total_up_bytes, sent.len() as u64);
        assert_eq!(seen.total_down_bytes, sent.len() as u64);
    }
}
