//! The PPTP client side (RFC 2637): a control connection over TCP and, beside
//! it, PPP frames in GRE. PPTP protects nothing itself; PPP encrypts (MPPE).

use anyhow::{bail, ensure, Context as _, Result};
use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

/// IP protocol number of GRE.
pub(crate) const GRE: i32 = 47;

const COOKIE: u32 = 0x1a2b_3c4d;
const VERSION: u16 = 0x0100;
const CONTROL: u16 = 1;

pub(super) const START_REQUEST: u16 = 1;
pub(super) const START_REPLY: u16 = 2;
pub(super) const STOP_REQUEST: u16 = 3;
pub(super) const STOP_REPLY: u16 = 4;
pub(super) const ECHO_REQUEST: u16 = 5;
pub(super) const ECHO_REPLY: u16 = 6;
pub(super) const CALL_REQUEST: u16 = 7;
pub(super) const CALL_REPLY: u16 = 8;
pub(super) const CALL_CLEAR: u16 = 12;
pub(super) const CALL_ENDED: u16 = 13;

const ECHO_EVERY: Duration = Duration::from_secs(60);
const GOODBYE: Duration = Duration::from_secs(1);
/// No control message is longer than an incoming call's.
const LONGEST: usize = 220;

/// A control message of `kind` with `body` after the common header.
pub(super) fn message(kind: u16, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 12);
    out.extend_from_slice(&(body.len() as u16 + 12).to_be_bytes());
    out.extend_from_slice(&CONTROL.to_be_bytes());
    out.extend_from_slice(&COOKIE.to_be_bytes());
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(body);
    out
}

/// The first whole control message of `buffer`, taken out of it.
pub(super) fn next_message(buffer: &mut Vec<u8>) -> io::Result<Option<(u16, Vec<u8>)>> {
    if buffer.len() < 12 {
        return Ok(None);
    }
    let len = usize::from(u16::from_be_bytes([buffer[0], buffer[1]]));
    if !(12..=LONGEST).contains(&len) || buffer[4..8] != COOKIE.to_be_bytes() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PPTP 控制消息无法识别",
        ));
    }
    if buffer.len() < len {
        return Ok(None);
    }
    let kind = u16::from_be_bytes([buffer[8], buffer[9]]);
    let body = buffer[12..len].to_vec();
    buffer.drain(..len);
    Ok(Some((kind, body)))
}

fn word(body: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*body.get(at)?, *body.get(at + 1)?]))
}

/// A GRE packet of PPTP: a PPP frame, an acknowledgement, or both.
pub(super) fn encapsulate(
    call: u16,
    sequence: Option<u32>,
    acknowledge: Option<u32>,
    frame: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(frame.len() + 16);
    out.push(0x20 | if sequence.is_some() { 0x10 } else { 0 });
    out.push(0x01 | if acknowledge.is_some() { 0x80 } else { 0 });
    out.extend_from_slice(&0x880bu16.to_be_bytes());
    out.extend_from_slice(&(frame.len() as u16).to_be_bytes());
    out.extend_from_slice(&call.to_be_bytes());
    for number in [sequence, acknowledge].into_iter().flatten() {
        out.extend_from_slice(&number.to_be_bytes());
    }
    out.extend_from_slice(frame);
    out
}

/// The call, sequence number and PPP frame of a GRE packet.
pub(super) fn decapsulate(packet: &[u8]) -> Option<(u16, Option<u32>, &[u8])> {
    let header = packet.get(..8)?;
    if header[0] & 0x20 == 0 || header[1] & 0x7f != 0x01 || header[2..4] != [0x88, 0x0b] {
        return None;
    }
    let len = usize::from(u16::from_be_bytes([header[4], header[5]]));
    let call = u16::from_be_bytes([header[6], header[7]]);
    let mut at = 8;
    let mut sequence = None;
    if header[0] & 0x10 != 0 {
        sequence = Some(u32::from_be_bytes(packet.get(at..at + 4)?.try_into().ok()?));
        at += 4;
    }
    if header[1] & 0x80 != 0 {
        at += 4;
    }
    if at.checked_add(len)? != packet.len() {
        return None;
    }
    Some((call, sequence, packet.get(at..at + len)?))
}

/// One call to a PPTP server.
pub(crate) struct Pptp {
    control: TcpStream,
    /// Control bytes read and not yet a whole message.
    buffer: Vec<u8>,
    gre: UdpSocket,
    server: SocketAddr,
    /// A raw socket hands over the IPv4 header with the packet.
    ip_header: bool,
    /// Our call number, which the server's GRE packets carry.
    local_call: u16,
    /// The server's, which ours carry.
    peer_call: u16,
    sequence: u32,
    received: Option<u32>,
    acknowledge: bool,
    echoed: Instant,
}

enum Taken {
    Frame(usize),
    Nothing,
}

async fn read_message(control: &mut TcpStream, buffer: &mut Vec<u8>) -> Result<(u16, Vec<u8>)> {
    loop {
        if let Some(message) = next_message(buffer)? {
            return Ok(message);
        }
        let mut chunk = [0; 512];
        let n = control.read(&mut chunk).await?;
        ensure!(n > 0, "PPTP 服务器关闭了控制连接");
        buffer.extend_from_slice(&chunk[..n]);
    }
}

/// Wait for the reply of `kind`, answering echoes meanwhile.
async fn reply_of(control: &mut TcpStream, buffer: &mut Vec<u8>, kind: u16) -> Result<Vec<u8>> {
    loop {
        let (got, body) = read_message(control, buffer).await?;
        match got {
            ECHO_REQUEST => control.write_all(&echo_reply(&body)).await?,
            STOP_REQUEST => bail!("PPTP 服务器拒绝了连接"),
            _ if got == kind => return Ok(body),
            _ => {}
        }
    }
}

fn echo_reply(request: &[u8]) -> Vec<u8> {
    let mut body = request.get(..4).unwrap_or(&[0; 4]).to_vec();
    body.extend_from_slice(&[1, 0, 0, 0]);
    message(ECHO_REPLY, &body)
}

fn random_call() -> u16 {
    let mut bytes = [0; 2];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    u16::from_be_bytes(bytes).max(1)
}

impl Pptp {
    /// Open the control connection and place a call. `gre` is a raw GRE socket,
    /// whose packets come with their IPv4 header when `ip_header` is set.
    pub(crate) async fn call(
        mut control: TcpStream,
        gre: UdpSocket,
        server: SocketAddr,
        ip_header: bool,
    ) -> Result<Self> {
        let mut buffer = Vec::new();
        let mut body = Vec::with_capacity(144);
        body.extend_from_slice(&VERSION.to_be_bytes());
        body.extend_from_slice(&[0; 2]);
        body.extend_from_slice(&3u32.to_be_bytes()); // either framing
        body.extend_from_slice(&3u32.to_be_bytes()); // either bearer
        body.extend_from_slice(&[0; 4]); // channels, firmware
        let mut name = [0; 128];
        name[..11].copy_from_slice(b"proxyfilter");
        name[64..75].copy_from_slice(b"proxyfilter");
        body.extend_from_slice(&name);
        control
            .write_all(&message(START_REQUEST, &body))
            .await
            .context("无法向 PPTP 服务器发送请求")?;
        let reply = reply_of(&mut control, &mut buffer, START_REPLY).await?;
        ensure!(
            reply.get(2) == Some(&1),
            "PPTP 服务器拒绝建立控制连接（结果码 {}）",
            reply.get(2).copied().unwrap_or(0)
        );

        let local_call = random_call();
        let mut body = Vec::with_capacity(156);
        body.extend_from_slice(&local_call.to_be_bytes());
        body.extend_from_slice(&1u16.to_be_bytes()); // serial number
        body.extend_from_slice(&300u32.to_be_bytes());
        body.extend_from_slice(&100_000_000u32.to_be_bytes());
        body.extend_from_slice(&3u32.to_be_bytes());
        body.extend_from_slice(&3u32.to_be_bytes());
        body.extend_from_slice(&64u16.to_be_bytes()); // receive window
        body.extend_from_slice(&[0; 2 + 2 + 2 + 64 + 64]);
        control.write_all(&message(CALL_REQUEST, &body)).await?;
        let reply = reply_of(&mut control, &mut buffer, CALL_REPLY).await?;
        let peer_call = word(&reply, 0).context("PPTP 呼叫应答不完整")?;
        ensure!(
            word(&reply, 2) == Some(local_call) && reply.get(4) == Some(&1),
            "PPTP 服务器拒绝了呼叫（结果码 {}）",
            reply.get(4).copied().unwrap_or(0)
        );
        Ok(Self {
            control,
            buffer,
            gre,
            server,
            ip_header,
            local_call,
            peer_call,
            sequence: 0,
            received: None,
            acknowledge: false,
            echoed: Instant::now(),
        })
    }

    pub(crate) async fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        let acknowledge = std::mem::take(&mut self.acknowledge)
            .then_some(self.received)
            .flatten();
        let packet = encapsulate(self.peer_call, Some(self.sequence), acknowledge, frame);
        self.sequence = self.sequence.wrapping_add(1);
        self.gre.send_to(&packet, self.server).await.map(drop)
    }

    /// Acknowledge what no frame of ours carried back, and keep the control
    /// connection alive.
    pub(crate) async fn keepalive(&mut self) {
        if std::mem::take(&mut self.acknowledge) {
            let packet = encapsulate(self.peer_call, None, self.received, &[]);
            let _ = self.gre.send_to(&packet, self.server).await;
        }
        if self.echoed.elapsed() >= ECHO_EVERY {
            self.echoed = Instant::now();
            let echo = message(ECHO_REQUEST, &self.sequence.to_be_bytes());
            let _ = self.control.try_write(&echo);
        }
    }

    /// Clear the call and stop the control connection.
    pub(crate) async fn close(&mut self) {
        let mut clear = self.local_call.to_be_bytes().to_vec();
        clear.extend_from_slice(&[0; 2]);
        let mut goodbye = message(CALL_CLEAR, &clear);
        goodbye.extend(message(STOP_REQUEST, &[1, 0, 0, 0]));
        let _ = tokio::time::timeout(GOODBYE, self.control.write_all(&goodbye)).await;
    }

    /// The PPP frame in `buf[..n]` from `from`, left at its start.
    fn take(&mut self, buf: &mut [u8], n: usize, from: SocketAddr) -> Taken {
        if from.ip().to_canonical() != self.server.ip().to_canonical() {
            return Taken::Nothing;
        }
        let mut start = 0;
        if self.ip_header {
            if n < 20 {
                return Taken::Nothing;
            }
            start = usize::from(buf[0] & 0x0f) * 4;
            if buf[0] >> 4 != 4 || start < 20 || buf[9] != GRE as u8 {
                return Taken::Nothing;
            }
        }
        let Some(packet) = buf.get(start..n) else {
            return Taken::Nothing;
        };
        let Some((call, sequence, frame)) = decapsulate(packet) else {
            return Taken::Nothing;
        };
        if call != self.local_call || frame.is_empty() {
            return Taken::Nothing;
        }
        if let Some(sequence) = sequence {
            // Late and repeated packets are dropped: PPP expects its order.
            if let Some(last) = self.received {
                if sequence.wrapping_sub(last).wrapping_sub(1) > u32::MAX / 2 {
                    return Taken::Nothing;
                }
            }
            self.received = Some(sequence);
            self.acknowledge = true;
        }
        let (at, len) = (n - frame.len(), frame.len());
        buf.copy_within(at..at + len, 0);
        Taken::Frame(len)
    }

    /// Answer what arrived on the control connection.
    fn control_messages(&mut self) -> io::Result<()> {
        while let Some((kind, body)) = next_message(&mut self.buffer)? {
            match kind {
                ECHO_REQUEST => {
                    let _ = self.control.try_write(&echo_reply(&body));
                }
                STOP_REQUEST => {
                    let _ = self.control.try_write(&message(STOP_REPLY, &[1, 0, 0, 0]));
                    return Err(ended());
                }
                CALL_ENDED if word(&body, 0) == Some(self.peer_call) => return Err(ended()),
                _ => {}
            }
        }
        Ok(())
    }

    pub(crate) async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Whatever arrived together with the call's reply.
        self.control_messages()?;
        loop {
            tokio::select! {
                received = self.gre.recv_from(buf) => {
                    let (n, from) = received?;
                    if let Taken::Frame(n) = self.take(buf, n, from) {
                        return Ok(n);
                    }
                    // An acknowledgement of theirs needs no answer; ours is
                    // sent with the next turn.
                    if self.acknowledge {
                        self.keepalive().await;
                    }
                }
                ready = self.control.readable() => {
                    ready?;
                    let mut chunk = [0; 512];
                    match self.control.try_read(&mut chunk) {
                        Ok(0) => return Err(ended()),
                        Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                        Err(_) => return Err(ended()),
                    }
                    self.control_messages()?;
                }
            }
        }
    }

    /// A frame already waiting, if any.
    pub(crate) fn try_recv(&mut self, buf: &mut [u8]) -> Option<io::Result<usize>> {
        loop {
            match self.gre.try_recv_from(buf) {
                Ok((n, from)) => {
                    if let Taken::Frame(n) = self.take(buf, n, from) {
                        return Some(Ok(n));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return None,
                Err(error) => return Some(Err(error)),
            }
        }
    }
}

fn ended() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "PPTP 服务器结束了连接")
}

#[cfg(test)]
#[path = "pptp_tests.rs"]
mod tests;
