pub mod chain;
pub mod config;
pub mod dns;
mod dns_upstream;
pub mod exchange;
pub mod ipc;
pub mod issue;
pub mod latency;
pub mod mem_log;
pub mod model;
pub mod nic_set;
pub mod password;
pub mod profiles;
pub mod protection;
mod redact;
pub mod rules;
pub mod rulesets;
pub mod telemetry;
pub mod tun_tuning;

pub use chain::{ProxyChain, UpstreamRoute, MAX_CHAIN_HOPS, MIN_CHAIN_HOPS};
pub use config::{
    decrypt_bytes, encrypt_bytes, is_encrypted_bytes, AppConfig, Argon2Params, CryptoError,
    DocKind, Language, PersistenceStore, PortAuth, PortForward, PortForwardProtocol, PortListen,
    PortProtocol, Preferences, ProxyPort, SessionKey, SessionKeyHandle, CURRENT_SCHEMA_VERSION,
    DEFAULT_ENGINE, DEFAULT_PORT, ENVELOPE_MAGIC, MAX_ENCRYPTED_BYTES, MAX_PASSPHRASE_BYTES,
    MAX_PORT_FORWARDS, MAX_PORT_LISTENS, MAX_PROXY_PORTS, PORT_RANGE,
};
pub use dns::{
    is_fake_ip, is_multicast_or_link_local, parse_resolver_addr, same_program, AutoBypassReason,
    DnsAndLeakConfig, DnsServerConfig, DnsServerMode, Ipv6LeakPolicy, QuicFallbackPolicy,
    BUILTIN_PROXY_CORES,
};
pub use dns_upstream::{parse_dns_upstream, DnsUpstream, DohUrl, MAX_DOH_URLS, MAX_NODE_DNS};
pub use exchange::{
    apply_proxies_batch, apply_rules_batch, export_config_string, export_profile_string,
    export_proxies_batch, export_rules_batch, import_config_from_str, import_profile_from_str,
    import_routing_with_notes, parse_proxies_batch, parse_rules_batch, summarize_proxies_batch,
    summarize_rules_batch, BatchImportMode, ExportFormat, ImportNote, ProfileImport, ProxiesBatch,
    ProxiesBatchSummary, RulesBatch, RulesBatchSummary,
};
pub use exchange::{
    decode_bundle, encode_bundle, summarize_bundle, BundleProfile, BundleSummary, ConfigBundle,
    MAX_BUNDLE_BYTES,
};
pub use latency::{LatencyTarget, DEFAULT_LATENCY_TEST_URL};
pub use mem_log::{
    MemLogCategory, MemLogLevel, MemoryLogDelta, MemoryLogEntry, MemoryLogRing, MemoryLogSnapshot,
    MAX_MEM_LOG_BYTES,
};
pub use model::*;
pub use nic_set::{
    join_nics, nic_members, nic_strategy, valid_nic_id, valid_nic_spec, NicStrategy, MAX_NIC_SET,
};
pub use profiles::{
    decode_profile_toml, encode_profile_toml, ProfileInfo, ProfileLibrary, ProfileSummary,
    RoutingProfile, CURRENT_PROFILE_VERSION, MAX_PROFILES, MAX_PROFILE_NAME_CHARS,
};
pub use protection::{
    is_allowed_dns_qtype_over_proxy, AdvancedProtectionConfig, LoopDetectionConfig, UdpPolicy,
    DEFAULT_FLOW_LIMIT, FLOW_LIMIT_RANGE, TUN_FLOW_CAP,
};
pub use redact::redact_secrets;
pub use rules::{
    evaluation_order, evaluation_order_with_default, insert_rule_with_default, move_entry,
    move_entry_to, move_selection, preview_chain_route, preview_group_resolution,
    preview_group_resolution_with_chains, program_matches, rule_networks, shadowed_by_with_default,
    sort_preserving_priorities, validate_routing, validate_routing_with_chains, validate_rules,
    CompiledRuleSnapshot, DefaultRulePolicy, FlowQuery, GroupResolution, MatchOutcome, Move,
    OrderEntry, Place, ProgramPatterns, RuleEngine, Tables, DEFAULT_RULE_ID,
};
pub use telemetry::{TelemetrySnapshot, TelemetryStore, ThroughputPoint};
pub use tun_tuning::{TunBufferConfig, TunStackProfile};

/// A value made up at run time, so that the tests keep no password in the source.
#[cfg(test)]
pub(crate) fn made_up() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let part = || RandomState::new().build_hasher().finish().to_string();
    [part(), part()].concat()
}
