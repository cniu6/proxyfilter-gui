use super::*;
use crate::{EngineContext, EngineStatus, LoopGuard};
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, NicBindingPolicy, RuleAction, RuleEngine,
    TelemetryStore,
};

fn context() -> Arc<EngineContext> {
    Arc::new(EngineContext {
        rules: Arc::new(RuleEngine::new(Vec::new(), Vec::new(), RuleAction::Block)),
        telemetry: Arc::new(TelemetryStore::new()),
        loop_guard: Arc::new(LoopGuard::new()),
        dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
        protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
        mixed_listen_addr: "127.0.0.1:0".to_owned(),
        tun_name: String::new(),
        tun_mtu: 1500,
    })
}

fn assert_inert(mode: EngineMode, engine: Arc<dyn TrafficEngine>) {
    let ctx = context();
    assert_eq!(engine.mode(), mode);
    assert_eq!(engine.stage(), ImplementationStage::PreRegisteredStub);
    let caps = engine.capabilities();
    assert!(!caps.tcp && !caps.udp && !caps.process_attribution);
    assert!(!caps.anti_cheat_safe && !caps.zero_drop_on_exit && !caps.notes.is_empty());
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert!(engine.prepare(ctx.clone()).is_err());
    assert!(engine.replace_context(ctx.clone()).is_err());
    assert!(engine.start(ctx.clone()).is_err());
    assert_eq!(engine.status(), EngineStatus::StubReady);
    assert_eq!(Arc::strong_count(&ctx), 1);
    engine.stop().unwrap();
    assert_eq!(engine.status(), EngineStatus::Stopped);
}

#[test]
fn missing_even_mixed_and_mismatched_factories_never_fallback() {
    let mut registry = EngineRegistry::empty();
    for mode in [EngineMode::MixedInbound, EngineMode::WfpFirewall] {
        assert!(registry.try_create(mode).is_err());
        assert_inert(mode, registry.create(mode));
    }
    registry.register(EngineMode::Tun, || {
        Arc::new(mixed::MixedInboundEngine::new())
    });
    assert!(registry.try_create(EngineMode::Tun).is_err());
    assert_inert(EngineMode::Tun, registry.create(EngineMode::Tun));
    assert_eq!(registry.descriptors()[0].mode, EngineMode::Tun);
    registry.register(EngineMode::Tun, || Arc::new(tun::TunEngine::new()));
    assert_eq!(registry.descriptors().len(), 1);
    assert!(registry.try_create(EngineMode::Tun).is_ok());
}

#[test]
fn reserved_modes_neither_claim_support_nor_hold_context() {
    let registry = EngineRegistry::with_defaults();
    assert_eq!(registry.descriptors().len(), 12);
    assert_inert(
        EngineMode::WinsockHook,
        registry.try_create(EngineMode::WinsockHook).unwrap(),
    );
    // Redirect engines report a real stage only on the OS that has their hook.
    for (mode, here) in [
        (EngineMode::NftRedirect, cfg!(target_os = "linux")),
        (EngineMode::EbpfRedirect, cfg!(target_os = "linux")),
        (EngineMode::PfRedirect, cfg!(target_os = "macos")),
        (EngineMode::NetworkExtension, cfg!(target_os = "macos")),
        (EngineMode::WfpCalloutRedirect, cfg!(windows)),
    ] {
        let engine = registry.try_create(mode).unwrap();
        assert_eq!(engine.mode(), mode);
        let stub = engine.stage() == ImplementationStage::PreRegisteredStub;
        assert_eq!(stub, !here, "{mode:?}");
        assert_eq!(engine.capabilities().tcp, here, "{mode:?}");
        assert!(!engine.capabilities().notes.is_empty());
    }
    let direct_nic = registry.try_create(EngineMode::DirectNic).unwrap();
    assert_eq!(direct_nic.mode(), EngineMode::DirectNic);
    assert_eq!(direct_nic.stage(), ImplementationStage::Real);
    assert!(direct_nic.capabilities().tcp && direct_nic.capabilities().udp);

    let tun = registry.try_create(EngineMode::Tun).unwrap();
    assert_eq!(tun.mode(), EngineMode::Tun);
    assert_eq!(tun.stage(), ImplementationStage::Real);
    assert!(tun.capabilities().tcp && tun.capabilities().udp);
    assert!(tun.capabilities().requires_admin);

    let windivert = registry.try_create(EngineMode::WinDivert).unwrap();
    assert_eq!(windivert.mode(), EngineMode::WinDivert);
    #[cfg(all(windows, not(target_arch = "aarch64")))]
    {
        assert_eq!(windivert.stage(), ImplementationStage::Real);
        assert!(
            windivert.capabilities().requires_admin && windivert.capabilities().requires_driver
        );
    }

    let wfp = registry.try_create(EngineMode::WfpFirewall).unwrap();
    assert_eq!(wfp.mode(), EngineMode::WfpFirewall);
    #[cfg(windows)]
    {
        assert_eq!(wfp.stage(), ImplementationStage::Real);
        assert!(wfp.capabilities().requires_admin && !wfp.capabilities().requires_driver);
        assert!(wfp.capabilities().zero_drop_on_exit);
    }
}

#[test]
fn switches_across_modes_require_explicit_support() {
    let engine = EngineRegistry::empty().create(EngineMode::MixedInbound);
    assert!(engine.can_switch_in_place(EngineMode::MixedInbound));
    assert!(!engine.can_switch_in_place(EngineMode::SystemProxyPac));
    assert!(engine
        .replace_mode_context(EngineMode::SystemProxyPac, context())
        .is_err());
    assert_eq!(engine.mode(), EngineMode::MixedInbound);
    assert_eq!(engine.status(), EngineStatus::Stopped);
}

#[test]
fn system_policy_is_not_simulated() {
    let result = direct_nic::DirectNicEngine::new().apply_binding(NicBindingPolicy {
        id: "test".to_string(),
        process_pattern: "local-test.exe".to_string(),
        target_nic_id: "missing".to_string(),
        target_nic_name: String::new(),
        zero_drop_on_exit: true,
        active_pid_count: 0,
        enabled: true,
    });
    assert!(result.is_err());
}
