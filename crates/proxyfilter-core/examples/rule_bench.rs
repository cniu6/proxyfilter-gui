//! Reproducible, in-memory smoke benchmark. This measures neither disk I/O, config
//! parsing and validation by the application, UI response nor networking.
//! `cargo run --locked --release -p proxyfilter-core --example rule_bench [-- --check]`
use anyhow::{ensure, Result};
use proxyfilter_core::{
    rules::validate_rules, FlowQuery, RoutingRule, RuleAction, RuleEngine, TransportProtocol,
};
use std::{
    env,
    hint::black_box,
    time::{Duration, Instant},
};

const GOAL: Duration = Duration::from_millis(100);
const RELOADS: usize = 100;
const LOOKUPS: usize = 2_000;

// Seedless distribution: 50% names, 10% paths, 10% globs, 20% suffixes,
// and 10% UDP + CIDR. Priorities are deliberately not in input order.
fn rule(i: usize) -> RoutingRule {
    let mut rule = RoutingRule {
        id: format!("rule-{i}"),
        name: format!("Policy {i}"),
        enabled: true,
        priority: ((i * 137) % 1009) as i32,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec!["443".into(), "8443-8450".into()],
        protocol: TransportProtocol::Tcp,
        preferred_engine: None,
        action: RuleAction::Block,
        anti_cheat_safe: false,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        match_any_host: false,
        notes: String::new(),
        tags: Vec::new(),
        hit_count: 0,
    };
    match i % 10 {
        0..=4 => rule.processes.push(format!("tool-{i}.exe")),
        5 => rule.processes.push(format!("C:/tools/tool-{i}.exe")),
        6 => rule.processes.push(format!("worker-{i}-*.exe")),
        7 | 8 => rule.domains.push(format!(".zone-{i}.example.org")),
        _ => {
            rule.protocol = TransportProtocol::Udp;
            rule.cidrs.push(format!("10.{}.{}.0/24", i / 256, i % 256));
        }
    }
    rule
}

fn queries() -> [FlowQuery<'static>; 5] {
    let base = FlowQuery {
        process_name: "unknown.exe",
        process_path: "",
        dst_domain: Some("other.example.org"),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    [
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
    ]
}

fn report(size: usize, label: &str, mut samples: Vec<Duration>) -> bool {
    samples.sort_unstable();
    // Nearest-rank percentiles, no outlier trimming.
    let percentile = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
    let met = percentile(99) <= GOAL;
    println!("rules={size:5} {label:6} n={:4} p50={:9.3}µs p95={:9.3}µs p99={:9.3}µs max={:9.3}µs p99<=100ms={met}",
        samples.len(), percentile(50).as_secs_f64() * 1e6, percentile(95).as_secs_f64() * 1e6,
        percentile(99).as_secs_f64() * 1e6, percentile(100).as_secs_f64() * 1e6);
    met
}

fn run(size: usize) -> Result<bool> {
    let rules: Vec<_> = (0..size).map(rule).collect();
    validate_rules(&rules, &[], &RuleAction::Direct)?;
    let engine = RuleEngine::new(rules.clone(), vec![], RuleAction::Direct);
    let cases = queries();
    let verify = || {
        for (query, id) in cases
            .iter()
            .zip(["rule-32", "rule-76", "rule-87", "rule-59", "default"])
        {
            assert_eq!(engine.preview(query).rule_id, id);
        }
    };
    verify();
    let mut met = true;
    for label in ["action", "rebuild"] {
        let mut samples = Vec::with_capacity(RELOADS);
        for i in 0..RELOADS + 3 {
            // Exclude reproducing the input; include checking, indexing and publication.
            // Change one result, or force a full selector rebuild by editing a port.
            let mut input = rules.clone();
            if i % 2 == 0 {
                if label == "rebuild" {
                    input[32].ports[0] = "442".into();
                } else {
                    input[32].action = RuleAction::Direct;
                }
            }
            let start = Instant::now();
            black_box(engine.hot_reload(input, vec![], RuleAction::Direct));
            let elapsed = start.elapsed();
            let actual = engine.preview(&cases[0]);
            assert_eq!(
                actual.rule_id,
                if i % 2 == 0 && label == "rebuild" {
                    "default"
                } else {
                    "rule-32"
                }
            );
            assert_eq!(
                actual.action,
                if i % 2 == 0 {
                    RuleAction::Direct
                } else {
                    RuleAction::Block
                }
            );
            if i >= 3 {
                samples.push(elapsed);
            }
        }
        met &= report(size, label, samples);
    }
    engine.hot_reload(rules, vec![], RuleAction::Direct);
    verify();
    let mut lookup = Vec::with_capacity(LOOKUPS);
    for i in 0..LOOKUPS + 100 {
        let query = black_box(&cases[i % cases.len()]);
        let start = Instant::now();
        let outcome = engine.evaluate(query);
        let elapsed = start.elapsed();
        black_box(outcome);
        if i >= 100 {
            lookup.push(elapsed);
        }
    }
    Ok(report(size, "lookup", lookup) && met)
}

fn main() -> Result<()> {
    let check = env::args().skip(1).any(|arg| arg == "--check");
    println!(
        "{}-{} debug_assertions={} | 先单线程更新，再单线程查询 | 查询命中率 80% | action=仅改动作，rebuild=修改端口并重建，lookup=查询",
        env::consts::OS,
        env::consts::ARCH,
        cfg!(debug_assertions)
    );
    let mut met = true;
    for size in [100, 1_000, 10_000] {
        met &= run(size)?;
    }
    ensure!(!check || met, "至少一组样本的 p99 超过 100 毫秒目标");
    Ok(())
}
