//! Throwaway benchmark peer: a SOCKS5 node that serves the test protocol
//! itself. CONNECT to 127.0.0.1:18081 relays there (a chain's entry hop).
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::thread;

fn main() {
    let workers: Vec<_> = [18080u16, 18081]
        .into_iter()
        .map(|port| {
            let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind");
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    thread::spawn(move || {
                        let _ = handle(stream, port);
                    });
                }
            })
        })
        .collect();
    println!("ready");
    for w in workers {
        let _ = w.join();
    }
}

fn exact<const N: usize>(s: &mut TcpStream) -> std::io::Result<[u8; N]> {
    let mut b = [0u8; N];
    s.read_exact(&mut b)?;
    Ok(b)
}

fn handle(mut s: TcpStream, port: u16) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    let [_, n] = exact::<2>(&mut s)?;
    let mut methods = vec![0; n as usize];
    s.read_exact(&mut methods)?;
    s.write_all(&[5, 0])?;
    let [_, cmd, _, atyp] = exact::<4>(&mut s)?;
    let host = match atyp {
        1 => std::net::Ipv4Addr::from(exact::<4>(&mut s)?).to_string(),
        4 => std::net::Ipv6Addr::from(exact::<16>(&mut s)?).to_string(),
        _ => {
            let [len] = exact::<1>(&mut s)?;
            let mut name = vec![0; len as usize];
            s.read_exact(&mut name)?;
            String::from_utf8_lossy(&name).into_owned()
        }
    };
    let dport = u16::from_be_bytes(exact::<2>(&mut s)?);
    if cmd == 3 {
        let udp = UdpSocket::bind("127.0.0.1:0")?;
        let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
        reply.extend_from_slice(&udp.local_addr()?.port().to_be_bytes());
        s.write_all(&reply)?;
        thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while let Ok((n, peer)) = udp.recv_from(&mut buf) {
                let _ = udp.send_to(&buf[..n], peer);
            }
        });
        let mut one = [0u8; 1];
        while s.read(&mut one)? != 0 {}
        return Ok(());
    }
    s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])?;
    if port == 18080 && host == "127.0.0.1" && dport == 18081 {
        let up = TcpStream::connect(("127.0.0.1", dport))?;
        up.set_nodelay(true)?;
        let (mut a, mut b) = (s.try_clone()?, up.try_clone()?);
        let pump = thread::spawn(move || {
            copy(&mut a, &mut b);
        });
        let (mut a, mut b) = (up, s);
        copy(&mut a, &mut b);
        let _ = pump.join();
        return Ok(());
    }
    if dport == 53 {
        // DNS over TCP: answer with the question marked as a response.
        let len = u16::from_be_bytes(exact::<2>(&mut s)?);
        let mut msg = vec![0; usize::from(len)];
        s.read_exact(&mut msg)?;
        if msg.len() > 3 {
            msg[2] |= 0x80;
            msg[3] |= 0x80;
        }
        s.write_all(&len.to_be_bytes())?;
        return s.write_all(&msg);
    }
    serve(s)
}

fn copy(from: &mut TcpStream, to: &mut TcpStream) {
    let mut buf = vec![0u8; 256 * 1024];
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 || to.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Write);
}

fn serve(mut s: TcpStream) -> std::io::Result<()> {
    let [op] = exact::<1>(&mut s)?;
    match op {
        // One request and the server hangs up first, so the client's port is
        // free again at once.
        b'O' => {
            let mut msg = [0u8; 64];
            s.read_exact(&mut msg)?;
            s.write_all(&msg)?;
        }
        b'P' => {
            let mut msg = [0u8; 64];
            loop {
                s.read_exact(&mut msg)?;
                s.write_all(&msg)?;
            }
        }
        b'D' => {
            let buf = vec![7u8; 256 * 1024];
            loop {
                s.write_all(&buf)?;
            }
        }
        b'U' => {
            let mut left = u64::from_be_bytes(exact::<8>(&mut s)?);
            let mut buf = vec![0u8; 256 * 1024];
            while left > 0 {
                let want = buf.len().min(left as usize);
                let n = s.read(&mut buf[..want])?;
                if n == 0 {
                    return Ok(());
                }
                left -= n as u64;
            }
            s.write_all(b"K")?;
        }
        _ => {}
    }
    Ok(())
}
