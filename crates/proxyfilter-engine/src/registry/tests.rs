use super::*;

#[test]
fn missing_and_mismatched_factories_are_rejected() {
    let mut registry = EngineRegistry::empty();
    for mode in [EngineMode::MixedInbound, EngineMode::WfpFirewall] {
        assert!(registry.try_create(mode).is_err());
    }
    registry.register(EngineMode::Tun, || {
        Arc::new(mixed::MixedInboundEngine::new())
    });
    assert!(registry.try_create(EngineMode::Tun).is_err());
    assert!(registry.descriptors().is_empty());
    registry.register(EngineMode::Tun, || Arc::new(tun::TunEngine::new()));
    assert_eq!(registry.descriptors().len(), 1);
    assert!(registry.try_create(EngineMode::Tun).is_ok());
}

#[test]
fn default_registry_registers_all_engines_with_honest_capabilities() {
    let registry = EngineRegistry::with_defaults();
    assert_eq!(registry.descriptors().len(), 13);
    // Redirect engines report a real/experimental stage only on the OS that has their hook.
    for (mode, here) in [
        (EngineMode::NftRedirect, cfg!(target_os = "linux")),
        (EngineMode::EbpfRedirect, cfg!(target_os = "linux")),
        (EngineMode::PfRedirect, cfg!(target_os = "macos")),
        (EngineMode::NetworkExtension, cfg!(target_os = "macos")),
        (EngineMode::WfpCalloutRedirect, cfg!(windows)),
        (
            EngineMode::ProcessHook,
            cfg!(any(
                target_os = "linux",
                all(windows, not(target_arch = "aarch64"))
            )),
        ),
        (EngineMode::Gateway, cfg!(target_os = "linux")),
    ] {
        let engine = registry.try_create(mode).unwrap();
        assert_eq!(engine.mode(), mode);
        let stub = engine.stage() == ImplementationStage::PreRegisteredStub;
        assert_eq!(stub, !here, "{mode:?}");
        assert_eq!(engine.capabilities().tcp, here, "{mode:?}");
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
    }
}
