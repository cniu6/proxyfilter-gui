//! Throwaway benchmark client. `split_load <socks|direct> <ip:port>`; in
//! `socks` mode the first argument is `socks=HOST:PORT`.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
struct Path {
    socks: Option<SocketAddr>,
    target: SocketAddr,
}

fn address(out: &mut Vec<u8>, a: SocketAddr) {
    let SocketAddr::V4(a) = a else { panic!("IPv4") };
    out.push(1);
    out.extend_from_slice(&a.ip().octets());
    out.extend_from_slice(&a.port().to_be_bytes());
}

fn connect(p: Path) -> std::io::Result<TcpStream> {
    let mut s = TcpStream::connect_timeout(&p.socks.unwrap_or(p.target), LIMIT)?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(LIMIT))?;
    s.set_write_timeout(Some(LIMIT))?;
    if p.socks.is_some() {
        s.write_all(&[5, 1, 0])?;
        let mut two = [0u8; 2];
        s.read_exact(&mut two)?;
        let mut req = vec![5, 1, 0];
        address(&mut req, p.target);
        s.write_all(&req)?;
        let mut reply = [0u8; 10];
        s.read_exact(&mut reply)?;
        if reply[1] != 0 {
            return Err(std::io::Error::other("refused"));
        }
    }
    Ok(s)
}

fn ping(s: &mut TcpStream) -> std::io::Result<()> {
    let mut msg = [1u8; 64];
    s.write_all(&msg)?;
    s.read_exact(&mut msg)
}

fn open_one(p: Path) -> std::io::Result<TcpStream> {
    let mut s = connect(p)?;
    s.write_all(b"P")?;
    ping(&mut s)?;
    Ok(s)
}

/// Connect, one request and reply, then the server closes. Returns the times
/// until connected and until the reply, in ms.
fn once(p: Path) -> std::io::Result<(f64, f64)> {
    let start = Instant::now();
    let mut s = connect(p)?;
    let connected = ms(start);
    s.write_all(b"O")?;
    ping(&mut s)?;
    let answered = ms(start);
    let mut end = [0u8; 1];
    let _ = s.read(&mut end);
    Ok((connected, answered))
}

fn pct(mut v: Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return -1.0;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p) as usize]
}

fn ms(from: Instant) -> f64 {
    from.elapsed().as_secs_f64() * 1e3
}

fn download(p: Path, streams: usize, secs: u64) -> f64 {
    let total = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let end = start + Duration::from_secs(secs);
    let workers: Vec<_> = (0..streams)
        .map(|_| {
            let total = Arc::clone(&total);
            thread::spawn(move || {
                let Ok(mut s) = connect(p) else { return };
                if s.write_all(b"D").is_err() {
                    return;
                }
                let mut buf = vec![0u8; 256 * 1024];
                while Instant::now() < end {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            total.fetch_add(n as u64, Ordering::Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    total.load(Ordering::Relaxed) as f64 / 1e6 / start.elapsed().as_secs_f64()
}

fn upload(p: Path, secs: u64) -> f64 {
    // 64 MiB blocks, each acknowledged, so buffered bytes are not counted.
    let block = 16 * 1024 * 1024u64;
    let buf = vec![3u8; 256 * 1024];
    let start = Instant::now();
    let mut done = 0u64;
    while start.elapsed() < Duration::from_secs(secs) {
        let run = || -> std::io::Result<()> {
            let mut s = connect(p)?;
            s.write_all(b"U")?;
            s.write_all(&block.to_be_bytes())?;
            for _ in 0..block / buf.len() as u64 {
                s.write_all(&buf)?;
            }
            let mut k = [0u8; 1];
            s.read_exact(&mut k)
        };
        if run().is_err() {
            break;
        }
        done += block;
    }
    done as f64 / 1e6 / start.elapsed().as_secs_f64()
}

/// New connection per `block` bytes for `secs`: MB/s and the median ms spent
/// connecting, writing and waiting for the acknowledgement.
fn chunked(p: Path, block: u64, secs: u64) -> (f64, f64, f64, f64) {
    let buf = vec![3u8; 256 * 1024];
    let (mut opens, mut writes, mut acks) = (Vec::new(), Vec::new(), Vec::new());
    let start = Instant::now();
    let mut done = 0u64;
    while start.elapsed() < Duration::from_secs(secs) {
        let mut run = || -> std::io::Result<()> {
            let t = Instant::now();
            let mut s = connect(p)?;
            opens.push(ms(t));
            let t = Instant::now();
            s.write_all(b"U")?;
            s.write_all(&block.to_be_bytes())?;
            let mut left = block;
            while left > 0 {
                let n = buf.len().min(left as usize);
                s.write_all(&buf[..n])?;
                left -= n as u64;
            }
            writes.push(ms(t));
            let t = Instant::now();
            let mut k = [0u8; 1];
            s.read_exact(&mut k)?;
            acks.push(ms(t));
            let _ = s.read(&mut k);
            Ok(())
        };
        if run().is_err() {
            break;
        }
        done += block;
    }
    let rate = done as f64 / 1e6 / start.elapsed().as_secs_f64();
    (rate, pct(opens, 0.5), pct(writes, 0.5), pct(acks, 0.5))
}

/// `streams` long uploads at once.
fn upload_many(p: Path, streams: usize, secs: u64) -> f64 {
    let workers: Vec<_> = (0..streams)
        .map(|_| thread::spawn(move || upload_long(p, secs)))
        .collect();
    workers.into_iter().filter_map(|w| w.join().ok()).sum()
}

/// One connection, written for `secs`: what a single large upload gets.
fn upload_long(p: Path, secs: u64) -> f64 {
    let buf = vec![3u8; 256 * 1024];
    let Ok(mut s) = connect(p) else { return 0.0 };
    let start = Instant::now();
    if s.write_all(b"U").is_err() || s.write_all(&(1u64 << 40).to_be_bytes()).is_err() {
        return 0.0;
    }
    let mut done = 0u64;
    while start.elapsed() < Duration::from_secs(secs) && s.write_all(&buf).is_ok() {
        done += buf.len() as u64;
    }
    done as f64 / 1e6 / start.elapsed().as_secs_f64()
}

fn udp(p: Path) -> (f64, f64, u32) {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("udp");
    sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
    let mut header = Vec::new();
    let mut control = None;
    let mut peer = p.target;
    if let Some(socks) = p.socks {
        let Ok(mut s) = TcpStream::connect(socks) else {
            return (-1.0, -1.0, 300);
        };
        s.write_all(&[5, 1, 0]).ok();
        let mut two = [0u8; 2];
        s.read_exact(&mut two).ok();
        s.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).ok();
        let mut r = [0u8; 10];
        if s.read_exact(&mut r).is_err() || r[1] != 0 {
            return (-1.0, -1.0, 300);
        }
        peer = SocketAddr::from(([r[4], r[5], r[6], r[7]], u16::from_be_bytes([r[8], r[9]])));
        if peer.ip().is_unspecified() {
            peer.set_ip(socks.ip());
        }
        header = vec![0, 0, 0];
        address(&mut header, p.target);
        control = Some(s);
    }
    let mut times = Vec::new();
    let mut lost = 0;
    for i in 0..300u32 {
        let mut out = header.clone();
        out.extend_from_slice(&i.to_be_bytes());
        out.resize(header.len() + 200, 9);
        let start = Instant::now();
        sock.send_to(&out, peer).ok();
        let mut buf = [0u8; 2048];
        match sock.recv_from(&mut buf) {
            Ok(_) => times.push(ms(start)),
            Err(_) => lost += 1,
        }
        if lost >= 20 {
            break;
        }
    }
    drop(control);
    (pct(times.clone(), 0.5), pct(times, 0.95), lost)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("mode");
    let target: SocketAddr = args.next().expect("target").parse().expect("target");
    let p = Path {
        socks: mode
            .strip_prefix("socks=")
            .map(|a| a.parse().expect("socks")),
        target,
    };
    // The first connection pays for process lookup caches and the like.
    let _ = once(p);
    if std::env::var_os("SPLIT_PACED").is_some() {
        // A light steady stream: 1 KiB every millisecond or so for 10 s.
        let mut sent = 0u64;
        if let Ok(mut s) = connect(p) {
            let mut header = vec![b'U'];
            header.extend_from_slice(&(1u64 << 40).to_be_bytes());
            let start = Instant::now();
            if s.write_all(&header).is_ok() {
                while start.elapsed() < Duration::from_secs(10) && s.write_all(&[3u8; 1024]).is_ok() {
                    sent += 1;
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
        println!("conn50=0 paced={sent}");
        return;
    }
    if std::env::var_os("SPLIT_UPLOADS").is_some() {
        let mut parts = Vec::new();
        for streams in [1, 2, 4, 8] {
            parts.push(format!("up{streams}={:.0}", upload_many(p, streams, 5)));
            thread::sleep(Duration::from_secs(1));
        }
        println!("conn50=0 {}", parts.join(" "));
        return;
    }
    let mut opens = Vec::new();
    let mut connects = Vec::new();
    let mut failed = 0;
    for _ in 0..200 {
        match once(p) {
            Ok((c, a)) => {
                connects.push(c);
                opens.push(a);
            }
            Err(e) => {
                failed += 1;
                eprintln!("open failed: {e}");
            }
        }
        if failed > 5 {
            break;
        }
    }
    let count = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let workers: Vec<_> = (0..32)
        .map(|_| {
            let count = Arc::clone(&count);
            thread::spawn(move || {
                let mut errors = 0;
                while start.elapsed() < Duration::from_secs(8)
                    && errors < 3
                    && count.load(Ordering::Relaxed) < 6000
                {
                    match once(p) {
                        Ok(_) => {
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(_) => errors += 1,
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    let cps = count.load(Ordering::Relaxed) as f64 / start.elapsed().as_secs_f64();
    let mut rtts = Vec::new();
    if let Ok(mut s) = open_one(p) {
        for _ in 0..500 {
            let start = Instant::now();
            if ping(&mut s).is_err() {
                break;
            }
            rtts.push(ms(start));
        }
    }
    let down1 = download(p, 1, 4);
    let mut parts = Vec::new();
    for (name, size) in [("c64k", 64 * 1024u64), ("c1m", 1 << 20), ("c16m", 16 << 20)] {
        let (rate, open, write, ack) = chunked(p, size, 5);
        parts.push(format!(
            "{name}={rate:.0} {name}open={open:.2} {name}write={write:.2} {name}ack={ack:.2}"
        ));
    }
    let uplong = upload_long(p, 5);
    let up8 = upload_many(p, 8, 5);
    println!(
        "conn50={:.2} open50={:.2} open95={:.2} failed={failed} cps={:.0} rtt50={:.3} \
         down1={down1:.0} uplong={uplong:.0} up8={up8:.0} {}",
        pct(connects, 0.5),
        pct(opens.clone(), 0.5),
        pct(opens, 0.95),
        cps,
        pct(rtts.clone(), 0.5),
        parts.join(" "),
    );
}
