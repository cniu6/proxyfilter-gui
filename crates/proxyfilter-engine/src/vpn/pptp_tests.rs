//! Against a server written here, so that a whole sign-in and encrypted
//! traffic run on any machine. Its GRE packets travel in UDP on loopback; the
//! ignored test sends them as real GRE, which needs root.

use super::*;
use crate::udp_chain::tests::random_password;
use crate::vpn::carrier::Carrier;
use crate::vpn::mppe;
use crate::vpn::mschap;
use crate::vpn::session::{Queue, Session};
use smoltcp::iface::{Config, Interface, SocketSet};
use smoltcp::socket::{tcp, udp};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr};
use std::sync::Arc;
use tokio::net::TcpListener;

const SERVER_CALL: u16 = 0x4242;
const ECHO_PORT: u16 = 7;

#[derive(Clone, Copy, PartialEq)]
enum Encryption {
    Stateless,
    Stateful,
    Refused,
}

fn ppp(protocol: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0x03];
    out.extend_from_slice(&protocol.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn control(protocol: u16, code: u8, id: u8, data: &[u8]) -> Vec<u8> {
    let mut packet = vec![code, id];
    packet.extend_from_slice(&(data.len() as u16 + 4).to_be_bytes());
    packet.extend_from_slice(data);
    ppp(protocol, &packet)
}

/// The far end of the link: PPP, MPPE and an echo service on 10.9.0.1.
struct Server {
    user: String,
    password: String,
    encryption: Encryption,
    challenge: [u8; 16],
    response: Option<[u8; 24]>,
    asked_lcp: bool,
    sender: Option<mppe::Sender>,
    receiver: Option<mppe::Receiver>,
    out: Vec<Vec<u8>>,
    device: Queue,
    iface: Interface,
    sockets: SocketSet<'static>,
    started: std::time::Instant,
}

impl Server {
    fn new(user: &str, password: &str, encryption: Encryption) -> Self {
        let mut device = Queue::default();
        let mut iface = Interface::new(
            Config::new(HardwareAddress::Ip),
            &mut device,
            smoltcp::time::Instant::from_millis(0),
        );
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::v4(10, 9, 0, 1), 24));
        });
        let mut sockets = SocketSet::new(Vec::new());
        for _ in 0..4 {
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0; 64 * 1024]),
                tcp::SocketBuffer::new(vec![0; 64 * 1024]),
            );
            socket.listen(ECHO_PORT).expect("listen");
            sockets.add(socket);
        }
        let buffer =
            || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 32], vec![0; 64 * 1024]);
        let mut socket = udp::Socket::new(buffer(), buffer());
        socket.bind(ECHO_PORT).expect("bind");
        sockets.add(socket);
        Self {
            user: user.to_owned(),
            password: password.to_owned(),
            encryption,
            challenge: [7; 16],
            response: None,
            asked_lcp: false,
            sender: None,
            receiver: None,
            out: Vec::new(),
            device,
            iface,
            sockets,
            started: std::time::Instant::now(),
        }
    }

    fn take(&mut self, frame: &[u8]) {
        let frame = frame.strip_prefix(&[0xff, 0x03]).unwrap_or(frame);
        let protocol = u16::from_be_bytes([frame[0], frame[1]]);
        let rest = &frame[2..];
        if protocol == 0x00fd {
            let Some(receiver) = &mut self.receiver else {
                return;
            };
            if let mppe::Opened::Plain(plain) = receiver.open(rest) {
                assert_eq!(&plain[..2], &[0, 0x21]);
                self.device.rx.push_back(plain[2..].to_vec());
            }
            return;
        }
        assert_ne!(protocol, 0x0021, "a packet went unencrypted");
        let len = usize::from(u16::from_be_bytes([rest[2], rest[3]]));
        let (code, id, body) = (rest[0], rest[1], &rest[4..len]);
        match (protocol, code) {
            (0xc021, 1) => {
                self.out.push(control(0xc021, 2, id, body));
                if !std::mem::replace(&mut self.asked_lcp, true) {
                    self.out
                        .push(control(0xc021, 1, 1, &[3, 5, 0xc2, 0x23, 0x81]));
                }
            }
            (0xc021, 2) => {
                let mut challenge = vec![16];
                challenge.extend_from_slice(&self.challenge);
                self.out.push(control(0xc223, 1, 2, &challenge));
            }
            (0xc021, 5) => self.out.push(control(0xc021, 6, id, &[])),
            (0xc223, 2) => {
                let peer: [u8; 16] = body[1..17].try_into().expect("peer challenge");
                let answer: [u8; 24] = body[25..49].try_into().expect("answer");
                let expected =
                    mschap::nt_response(&self.challenge, &peer, &self.user, &self.password);
                if answer != expected {
                    self.out.push(control(0xc223, 4, id, b"E=691"));
                    return;
                }
                let proof = mschap::authenticator_response(
                    &self.challenge,
                    &peer,
                    &self.user,
                    &self.password,
                    &answer,
                );
                self.response = Some(answer);
                self.out.push(control(0xc223, 3, id, proof.as_bytes()));
                if self.encryption != Encryption::Refused {
                    let bits = if self.encryption == Encryption::Stateless {
                        mppe::STATELESS | mppe::KEY_128
                    } else {
                        mppe::KEY_128
                    };
                    let mut option = vec![18, 6];
                    option.extend_from_slice(&bits.to_be_bytes());
                    self.out.push(control(0x80fd, 1, 3, &option));
                }
            }
            (0x80fd, 1) => {
                if self.encryption == Encryption::Refused {
                    // Protocol-Reject of CCP.
                    let mut rejected = vec![0x80, 0xfd];
                    rejected.extend_from_slice(&rest[..len]);
                    self.out.push(control(0xc021, 8, 9, &rejected));
                    return;
                }
                let bits = u32::from_be_bytes(body[2..6].try_into().expect("bits"));
                if self.encryption == Encryption::Stateful && bits & mppe::STATELESS != 0 {
                    let mut option = vec![18, 6];
                    option.extend_from_slice(&mppe::KEY_128.to_be_bytes());
                    self.out.push(control(0x80fd, 3, id, &option));
                    return;
                }
                // The client's send key is what this end receives with.
                let (client_send, client_receive) =
                    mppe::start_keys(&self.password, &self.response.expect("signed in"));
                let stateless = bits & mppe::STATELESS != 0;
                self.sender = Some(mppe::Sender::new(client_receive, stateless));
                self.receiver = Some(mppe::Receiver::new(
                    client_send,
                    self.encryption == Encryption::Stateless,
                ));
                self.out.push(control(0x80fd, 2, id, body));
            }
            (0x8021, 1) => {
                if body.get(2..6) == Some(&[0, 0, 0, 0]) {
                    self.out.push(control(0x8021, 3, id, &[3, 6, 10, 9, 0, 2]));
                } else if body.len() > 6 {
                    // No resolvers to hand out.
                    self.out.push(control(0x8021, 4, id, &body[6..]));
                } else {
                    self.out.push(control(0x8021, 2, id, body));
                    self.out.push(control(0x8021, 1, 4, &[3, 6, 10, 9, 0, 1]));
                }
            }
            _ => {}
        }
    }

    /// Run the echo service and seal what it answers.
    fn turn(&mut self) {
        let now = smoltcp::time::Instant::from_micros(self.started.elapsed().as_micros() as i64);
        self.iface.poll(now, &mut self.device, &mut self.sockets);
        for (_, socket) in self.sockets.iter_mut() {
            match socket {
                smoltcp::socket::Socket::Tcp(tcp) => {
                    while tcp.can_recv() && tcp.can_send() {
                        let room = tcp.send_capacity() - tcp.send_queue();
                        let mut chunk = vec![0; room.min(4096)];
                        let n = tcp.recv_slice(&mut chunk).expect("recv");
                        tcp.send_slice(&chunk[..n]).expect("send");
                    }
                    if tcp.state() == tcp::State::CloseWait && tcp.send_queue() == 0 {
                        tcp.close();
                    }
                }
                smoltcp::socket::Socket::Udp(udp) => {
                    let mut chunk = [0; 2048];
                    while let Ok((n, from)) = udp.recv_slice(&mut chunk) {
                        udp.send_slice(&chunk[..n], from.endpoint).expect("send");
                    }
                }
            }
        }
        self.iface.poll(now, &mut self.device, &mut self.sockets);
        for packet in self.device.tx.drain(..) {
            if let Some(sender) = &mut self.sender {
                self.out.push(ppp(0x00fd, &sender.seal(0x0021, &packet)));
            }
        }
    }
}

/// Serve one call: the control connection on `listener`, GRE on `gre`.
async fn serve(listener: TcpListener, gre: UdpSocket, ip_header: bool, mut server: Server) {
    let (mut tcp, _) = listener.accept().await.expect("accept");
    let mut buffer = Vec::new();
    let mut client_call = 0;
    while client_call == 0 {
        let (kind, body) = read_message(&mut tcp, &mut buffer).await.expect("message");
        match kind {
            START_REQUEST => {
                let mut reply = vec![1, 0, 1, 0];
                reply.resize(144, 0);
                tcp.write_all(&message(START_REPLY, &reply)).await.unwrap();
            }
            CALL_REQUEST => {
                client_call = word(&body, 0).unwrap();
                let mut reply = SERVER_CALL.to_be_bytes().to_vec();
                reply.extend_from_slice(&client_call.to_be_bytes());
                reply.push(1);
                reply.resize(20, 0);
                tcp.write_all(&message(CALL_REPLY, &reply)).await.unwrap();
            }
            other => panic!("unexpected message {other}"),
        }
    }
    let mut buf = vec![0; 65_535];
    let mut sequence = 0u32;
    let mut peer = None;
    let mut scratch = [0; 512];
    loop {
        let mut acknowledge = None;
        tokio::select! {
            received = gre.recv_from(&mut buf) => {
                let (n, from) = received.unwrap();
                let start = if ip_header { usize::from(buf[0] & 0x0f) * 4 } else { 0 };
                if let Some((SERVER_CALL, number, frame)) = decapsulate(&buf[start..n]) {
                    peer = Some(from);
                    acknowledge = number;
                    if !frame.is_empty() {
                        server.take(frame);
                    }
                }
            }
            n = tcp.read(&mut scratch) => {
                if !matches!(n, Ok(n) if n > 0) {
                    return;
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(5)) => {}
        }
        server.turn();
        let Some(peer) = peer else { continue };
        if server.out.is_empty() && acknowledge.is_some() {
            let packet = encapsulate(client_call, None, acknowledge, &[]);
            gre.send_to(&packet, peer).await.unwrap();
        }
        for frame in server.out.drain(..) {
            let mut packet = encapsulate(client_call, Some(sequence), acknowledge.take(), &frame);
            // Bytes after the frame must not move where it is read from.
            packet.extend_from_slice(&[0; 3]);
            sequence += 1;
            gre.send_to(&packet, peer).await.unwrap();
        }
    }
}

async fn connect(password: &str, offered: &str, encryption: Encryption) -> Result<Arc<Session>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let server_gre = UdpSocket::bind("127.0.0.1:0").await?;
    let gre_address = server_gre.local_addr()?;
    let control = TcpStream::connect(listener.local_addr()?).await?;
    let server = Server::new("alice", password, encryption);
    tokio::spawn(serve(listener, server_gre, false, server));
    let gre = UdpSocket::bind("127.0.0.1:0").await?;
    let call = Pptp::call(control, gre, gre_address, false).await?;
    Session::connect(Carrier::Pptp(Box::new(call)), "alice", offered).await
}

/// TCP both ways and datagrams, through the encrypted link.
async fn carries(session: &Arc<Session>) {
    assert_eq!(session.lease().address.octets(), [10, 9, 0, 2]);
    let echo = SocketAddr::from(([10, 9, 0, 1], ECHO_PORT));
    let stream = session.tcp_connect(echo).await.expect("connect");
    let (mut read, mut write) = tokio::io::split(stream);
    let data: Vec<u8> = (0..1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let sent = data.clone();
    let writer = tokio::spawn(async move {
        write.write_all(&sent).await.expect("write");
        write
    });
    let mut back = vec![0; data.len()];
    tokio::time::timeout(Duration::from_secs(60), read.read_exact(&mut back))
        .await
        .expect("echo in time")
        .expect("read");
    assert!(back == data, "the echo differs");
    drop(writer.await.expect("writer"));

    let udp = session.udp_bind().expect("bind");
    let mut buf = [0; 2048];
    for i in 0..300u32 {
        let message = i.to_be_bytes().repeat(100);
        udp.send_to(&message, echo).expect("send");
        let (n, from) = tokio::time::timeout(Duration::from_secs(5), udp.recv_from(&mut buf))
            .await
            .expect("datagram in time")
            .expect("receive");
        assert_eq!((&buf[..n], from), (&message[..], echo));
    }
    assert!(session.is_alive());
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_and_carries_traffic_encrypted() {
    for encryption in [Encryption::Stateless, Encryption::Stateful] {
        let password = random_password();
        let session = connect(&password, &password, encryption)
            .await
            .expect("sign in");
        carries(&session).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_password_or_a_server_without_encryption_is_refused() {
    let password = random_password();
    let error = connect(&password, &random_password(), Encryption::Stateless)
        .await
        .err()
        .expect("refused");
    assert!(error.to_string().contains("用户名或密码"), "{error}");
    let error = connect(&password, &password, Encryption::Refused)
        .await
        .err()
        .expect("refused");
    assert!(error.to_string().contains("MPPE-128"), "{error}");
}

#[test]
fn reads_control_messages_and_gre_packets() {
    let mut buffer = message(ECHO_REQUEST, &[0, 0, 0, 5]);
    let whole = buffer.clone();
    buffer.truncate(9);
    assert!(next_message(&mut buffer).unwrap().is_none());
    buffer = whole.repeat(2);
    for _ in 0..2 {
        let (kind, body) = next_message(&mut buffer).unwrap().expect("a message");
        assert_eq!((kind, body), (ECHO_REQUEST, vec![0, 0, 0, 5]));
    }
    assert!(buffer.is_empty());
    assert!(next_message(&mut vec![0; 12]).is_err());

    let packet = encapsulate(9, Some(1), Some(2), b"frame");
    assert_eq!(
        packet,
        [
            &[0x30, 0x81, 0x88, 0x0b, 0, 5, 0, 9, 0, 0, 0, 1, 0, 0, 0, 2][..],
            b"frame"
        ]
        .concat()
    );
    assert_eq!(decapsulate(&packet), Some((9, Some(1), &b"frame"[..])));
    let ack = encapsulate(9, None, Some(2), &[]);
    assert_eq!(decapsulate(&ack), Some((9, None, &[][..])));
    assert_eq!(decapsulate(&packet[..14]), None);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs root for raw GRE sockets"]
async fn carries_traffic_in_real_gre() {
    let raw = || {
        use socket2::{Domain, Protocol, Socket, Type};
        let socket = Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::from(GRE)))
            .expect("raw socket: run as root");
        socket.set_nonblocking(true).unwrap();
        socket
            .bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
            .unwrap();
        UdpSocket::from_std(socket.into()).unwrap()
    };
    let password = random_password();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let server = Server::new("alice", &password, Encryption::Stateless);
    tokio::spawn(serve(listener, raw(), true, server));
    let to = SocketAddr::from(([127, 0, 0, 1], 0));
    let call = Pptp::call(control, raw(), to, true).await.expect("call");
    let session = Session::connect(Carrier::Pptp(Box::new(call)), "alice", &password)
        .await
        .expect("sign in");
    carries(&session).await;
}
