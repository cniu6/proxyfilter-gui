//! Reproducible million-scale core benchmark (rules, crypto, IPC framing).
//! Does not modify host networking, system proxy, DNS, or user profiles.
//!
//! Run:
//!   cargo run --locked --release -p proxyfilter-core --example scale_bench

use anyhow::Result;
use proxyfilter_core::ipc::{
    decode_request, decode_response, encode_request, encode_response, Reply, Request, Response,
    PROTOCOL_VERSION,
};
use proxyfilter_core::{
    AppConfig, Argon2Params, FlowQuery, PersistenceStore, RoutingRule, RuleAction, RuleEngine,
    SessionKey, TransportProtocol,
};
use std::hint::black_box;
#[cfg(windows)]
use std::process::Command;
use std::time::{Duration, Instant};

const ONE_MILLION: usize = 1_000_000;

fn fmt_pct(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let pick = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
    println!(
        "  {label:<28} n={:>7} p50={:>8.3}us p95={:>8.3}us p99={:>8.3}us max={:>9.3}us",
        samples.len(),
        pick(50).as_secs_f64() * 1e6,
        pick(95).as_secs_f64() * 1e6,
        pick(99).as_secs_f64() * 1e6,
        pick(100).as_secs_f64() * 1e6
    );
}

/// Returns `(working_set_mib, private_mib)` for this process when available.
fn process_memory_mib() -> Option<(f64, f64)> {
    let pid = std::process::id();
    #[cfg(windows)]
    {
        let script =
            format!("$p = Get-Process -Id {pid}; \"$($p.WorkingSet64),$($p.PrivateMemorySize64)\"");
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .ok()?;
        let s = String::from_utf8(out.stdout).ok()?;
        let (ws, priv_b) = s.trim().split_once(',')?;
        let ws = ws.parse::<f64>().ok()? / (1024.0 * 1024.0);
        let priv_b = priv_b.parse::<f64>().ok()? / (1024.0 * 1024.0);
        Some((ws, priv_b))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = pid;
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let parse_kb = |key: &str| {
            status
                .lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<f64>().ok())
                .map(|kb| kb / 1024.0)
        };
        Some((parse_kb("VmRSS:")?, parse_kb("VmData:")?))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

fn base_rule(i: usize, priority: i32) -> RoutingRule {
    RoutingRule {
        id: format!("r{i}"),
        name: String::new(),
        enabled: true,
        priority,
        processes: Vec::new(),
        domains: Vec::new(),
        cidrs: Vec::new(),
        ports: Vec::new(),
        protocol: TransportProtocol::Any,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        hit_count: 0,
        group: None,
        tags: Vec::new(),
    }
}

fn bench_domain_scale(count: usize, suffix: bool) {
    let kind = if suffix { "suffix" } else { "exact" };
    let mem_before = process_memory_mib();

    let gen_start = Instant::now();
    let rules: Vec<RoutingRule> = (0..count)
        .map(|i| {
            let mut r = base_rule(i, (i % 1000) as i32);
            if suffix {
                r.domains.push(format!(".d{i}.example.test"));
            } else {
                r.domains.push(format!("h{i}.example.test"));
            }
            r
        })
        .collect();
    let gen_elapsed = gen_start.elapsed();

    let build_start = Instant::now();
    let engine = RuleEngine::new(rules, vec![], RuleAction::Direct);
    let build_elapsed = build_start.elapsed();
    let mem_after = process_memory_mib();

    // Build 16 distinct query targets (mix of hits at start/mid/end + misses).
    let hosts: Vec<String> = (0..16)
        .map(|k| {
            if k % 4 == 3 {
                format!("miss-{k}.other.invalid")
            } else {
                let idx = (k * (count / 12).max(1)) % count;
                if suffix {
                    format!("sub.d{idx}.example.test")
                } else {
                    format!("h{idx}.example.test")
                }
            }
        })
        .collect();

    // Sanity check hit/miss behavior before timing.
    let hit_q = FlowQuery {
        process_name: "app.exe",
        process_path: "",
        dst_domain: Some(&hosts[0]),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    let miss_q = FlowQuery {
        dst_domain: Some(&hosts[3]),
        ..hit_q
    };
    assert_eq!(engine.preview(&hit_q).action, RuleAction::Block);
    assert_eq!(engine.preview(&miss_q).action, RuleAction::Direct);

    // Measure 1,000,000 lookups (sampled latency every 100 calls to cut timer overhead).
    let sample_cap = ONE_MILLION / 100;
    let mut samples = Vec::with_capacity(sample_cap);
    let total_start = Instant::now();
    for i in 0..ONE_MILLION {
        let q = FlowQuery {
            dst_domain: Some(&hosts[i & 15]),
            ..hit_q
        };
        if i % 100 == 0 {
            let t0 = Instant::now();
            black_box(engine.preview(black_box(&q)));
            samples.push(t0.elapsed());
        } else {
            black_box(engine.preview(black_box(&q)));
        }
    }
    let total_elapsed = total_start.elapsed();
    let qps = ONE_MILLION as f64 / total_elapsed.as_secs_f64();
    let avg_ns = total_elapsed.as_secs_f64() * 1e9 / ONE_MILLION as f64;

    print!(
        "domain-{kind:<6} rules={count:>7} | gen={:>6.2}s build={:>6.2}s | 1M lookup={:>6.3}s ({:>6.2}M/s, avg={:>6.0}ns)",
        gen_elapsed.as_secs_f64(),
        build_elapsed.as_secs_f64(),
        total_elapsed.as_secs_f64(),
        qps / 1e6,
        avg_ns
    );
    if let (Some((ws0, pr0)), Some((ws1, pr1))) = (mem_before, mem_after) {
        print!(" | dWS={:+.1}MiB dPriv={:+.1}MiB", ws1 - ws0, pr1 - pr0);
    }
    println!();
    fmt_pct(&format!("domain-{kind}-{count}"), samples);
    drop(engine);
}

fn bench_cidr_scale(count: usize) {
    let mem_before = process_memory_mib();
    let rules: Vec<RoutingRule> = (0..count)
        .map(|i| {
            let mut r = base_rule(i, (i % 1000) as i32);
            let b = (i >> 8) & 0xff;
            let c = i & 0xff;
            let a = 10 + ((i >> 16) & 0x0f);
            r.cidrs.push(format!("{a}.{b}.{c}.0/24"));
            r
        })
        .collect();
    let build_start = Instant::now();
    let engine = RuleEngine::new(rules, vec![], RuleAction::Direct);
    let build_elapsed = build_start.elapsed();
    let mem_after = process_memory_mib();

    let ips: Vec<std::net::IpAddr> = (0..16)
        .map(|k| {
            if k % 4 == 3 {
                std::net::Ipv4Addr::new(192, 0, 2, k as u8).into()
            } else {
                let i = (k * (count / 12).max(1)) % count;
                let a = (10 + ((i >> 16) & 0x0f)) as u8;
                let b = ((i >> 8) & 0xff) as u8;
                let c = (i & 0xff) as u8;
                std::net::Ipv4Addr::new(a, b, c, 42).into()
            }
        })
        .collect();
    let base_q = FlowQuery {
        process_name: "app.exe",
        process_path: "",
        dst_domain: None,
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    let mut samples = Vec::with_capacity(ONE_MILLION / 100);
    let total_start = Instant::now();
    for i in 0..ONE_MILLION {
        let q = FlowQuery {
            dst_ip: Some(ips[i & 15]),
            ..base_q
        };
        if i % 100 == 0 {
            let t0 = Instant::now();
            black_box(engine.preview(black_box(&q)));
            samples.push(t0.elapsed());
        } else {
            black_box(engine.preview(black_box(&q)));
        }
    }
    let total_elapsed = total_start.elapsed();
    let qps = ONE_MILLION as f64 / total_elapsed.as_secs_f64();
    let avg_ns = total_elapsed.as_secs_f64() * 1e9 / ONE_MILLION as f64;
    print!(
        "cidr-v4       rules={count:>7} | build={:>6.2}s | 1M lookup={:>6.3}s ({:>6.2}M/s, avg={:>6.0}ns)",
        build_elapsed.as_secs_f64(),
        total_elapsed.as_secs_f64(),
        qps / 1e6,
        avg_ns
    );
    if let (Some((ws0, pr0)), Some((ws1, pr1))) = (mem_before, mem_after) {
        print!(" | dWS={:+.1}MiB dPriv={:+.1}MiB", ws1 - ws0, pr1 - pr0);
    }
    println!();
    fmt_pct(&format!("cidr-v4-{count}"), samples);
}

fn bench_mixed_rules(count: usize, lookups: usize) {
    let rules: Vec<RoutingRule> = (0..count)
        .map(|i| {
            let mut r = base_rule(i, ((i * 137) % 1009) as i32);
            r.ports = vec!["443".into(), "8443-8450".into()];
            r.protocol = TransportProtocol::Tcp;
            match i % 10 {
                0..=4 => r.processes.push(format!("tool-{i}.exe")),
                5 => r.processes.push(format!("C:/tools/tool-{i}.exe")),
                6 => r.processes.push(format!("worker-{i}-*.exe")),
                7 | 8 => r.domains.push(format!(".zone-{i}.example.org")),
                _ => {
                    r.protocol = TransportProtocol::Udp;
                    let a = 10 + ((i >> 16) & 0x0f);
                    let b = (i >> 8) & 0xff;
                    let c = i & 0xff;
                    r.cidrs.push(format!("{a}.{b}.{c}.0/24"));
                }
            }
            r
        })
        .collect();
    let build_start = Instant::now();
    let engine = RuleEngine::new(rules.clone(), vec![], RuleAction::Direct);
    let build_elapsed = build_start.elapsed();

    let mut reload_input = rules;
    reload_input[0].action = RuleAction::Direct;
    let reload_start = Instant::now();
    engine.hot_reload(reload_input, vec![], RuleAction::Direct);
    let reload_elapsed = reload_start.elapsed();

    let base = FlowQuery {
        process_name: "unknown.exe",
        process_path: "",
        dst_domain: Some("other.example.org"),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    let cases = [
        FlowQuery {
            process_name: "Tool-32.exe",
            ..base
        },
        FlowQuery {
            process_name: "worker-76-x64.exe",
            ..base
        },
        FlowQuery {
            dst_domain: Some("api.zone-87.example.org"),
            dst_port: 8445,
            ..base
        },
        FlowQuery {
            dst_domain: None,
            dst_ip: Some([10, 0, 59, 42].into()),
            protocol: TransportProtocol::Udp,
            ..base
        },
        base,
    ];
    assert_eq!(engine.preview(&cases[0]).rule_id, "r32");
    assert_eq!(engine.preview(&cases[1]).rule_id, "r76");
    assert_eq!(engine.preview(&cases[2]).rule_id, "r87");
    assert_eq!(engine.preview(&cases[3]).rule_id, "r59");
    assert_eq!(engine.preview(&cases[4]).rule_id, "default");
    let mut samples = Vec::with_capacity(lookups);
    let total_start = Instant::now();
    for i in 0..lookups {
        let q = black_box(&cases[i % cases.len()]);
        let t0 = Instant::now();
        black_box(engine.preview(q));
        samples.push(t0.elapsed());
    }
    let total_elapsed = total_start.elapsed();
    let qps = lookups as f64 / total_elapsed.as_secs_f64();
    println!(
        "mixed-w/glob  rules={count:>7} | build={:>6.3}s reload={:>6.3}s | {lookups} lookups={:>6.3}s ({:>7.0}/s)",
        build_elapsed.as_secs_f64(),
        reload_elapsed.as_secs_f64(),
        total_elapsed.as_secs_f64(),
        qps
    );
    fmt_pct(&format!("mixed-glob-{count}"), samples);
}

fn bench_crypto() -> Result<()> {
    println!("\n=== Config Encryption (Argon2id DEFAULT 64MiB/3/1 + HKDF-SHA256 + XChaCha20-Poly1305) ===");
    let mut kdf_samples = Vec::with_capacity(5);
    for _ in 0..5 {
        let t0 = Instant::now();
        let key = SessionKey::generate("bench-passphrase-!@#", Argon2Params::DEFAULT)?;
        kdf_samples.push(t0.elapsed());
        black_box(key);
    }
    fmt_pct("argon2id-default-derive", kdf_samples);

    for rule_count in [100usize, 1_000, 10_000] {
        let dir = tempfile::tempdir()?;
        let store = PersistenceStore::new(dir.path());
        let cfg = AppConfig {
            rules: (0..rule_count)
                .map(|i| {
                    let mut r = base_rule(i, i as i32);
                    r.domains.push(format!("service-{i}.example.test"));
                    r
                })
                .collect(),
            ..Default::default()
        };
        store.save_config(&cfg)?;
        let plain_bytes = std::fs::metadata(dir.path().join("config.toml"))?.len();
        store.enable_encryption("bench-passphrase-!@#")?;
        let enc_bytes = std::fs::metadata(dir.path().join("config.toml"))?.len();

        let mut save_samples = Vec::with_capacity(5);
        let mut load_samples = Vec::with_capacity(5);
        for _ in 0..5 {
            let t0 = Instant::now();
            store.save_config(&cfg)?;
            save_samples.push(t0.elapsed());

            let t1 = Instant::now();
            let (loaded, _) = store.load_config_with_warning()?;
            load_samples.push(t1.elapsed());
            assert_eq!(loaded.rules.len(), rule_count);
        }
        let save_ms = save_samples
            .iter()
            .map(|d| d.as_secs_f64() * 1e3)
            .sum::<f64>()
            / 5.0;
        let load_ms = load_samples
            .iter()
            .map(|d| d.as_secs_f64() * 1e3)
            .sum::<f64>()
            / 5.0;
        let mb = enc_bytes as f64 / (1024.0 * 1024.0);
        println!(
            "  store rules={rule_count:>5} plain={plain_bytes:>8}B enc={enc_bytes:>8}B | avg save={save_ms:>7.2}ms ({:>5.1}MiB/s) load={load_ms:>7.2}ms ({:>5.1}MiB/s)",
            mb / (save_ms / 1e3),
            mb / (load_ms / 1e3)
        );
    }
    Ok(())
}

fn bench_ipc_framing() {
    println!("\n=== IPC Wire Framing (1,000,000 encode+decode roundtrips) ===");
    let req = Request::Ping;
    let resp = Response::ok(Reply::Pong {
        protocol: PROTOCOL_VERSION,
    });
    let t0 = Instant::now();
    for _ in 0..ONE_MILLION {
        let bytes = encode_request(black_box(&req));
        let decoded = decode_request(black_box(&bytes)).unwrap();
        black_box(decoded);
        let rbytes = encode_response(black_box(&resp));
        let rdecoded = decode_response(black_box(&rbytes)).unwrap();
        black_box(rdecoded);
    }
    let elapsed = t0.elapsed();
    let ops = ONE_MILLION as f64 / elapsed.as_secs_f64();
    println!(
        "  ping/pong req+resp 1M roundtrips: {:.3}s ({:.2}M rt/s, {:.0}ns/rt)",
        elapsed.as_secs_f64(),
        ops / 1e6,
        elapsed.as_secs_f64() * 1e9 / ONE_MILLION as f64
    );
}

fn main() -> Result<()> {
    println!(
        "scale_bench | {}-{} debug_assertions={} | mem={:?}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(debug_assertions),
        process_memory_mib()
    );

    println!("\n=== RuleEngine Million-Scale Lookup & Memory ===");
    bench_domain_scale(10_000, false);
    bench_domain_scale(100_000, false);
    bench_domain_scale(1_000_000, false);
    bench_domain_scale(100_000, true);
    bench_domain_scale(1_000_000, true);
    bench_cidr_scale(100_000);
    bench_mixed_rules(10_000, 100_000);
    bench_mixed_rules(100_000, 100_000);

    bench_crypto()?;
    bench_ipc_framing();
    Ok(())
}
