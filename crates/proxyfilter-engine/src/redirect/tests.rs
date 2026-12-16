use super::*;
use crate::transparent::tests::ctx;
use proxyfilter_core::RuleAction;
use std::sync::atomic::{AtomicUsize, Ordering};

static STOPS: AtomicUsize = AtomicUsize::new(0);
static REPLACES: AtomicUsize = AtomicUsize::new(0);

struct Fake;

impl Active for Fake {
    fn replace(&self, _ctx: Arc<EngineContext>) {
        REPLACES.fetch_add(1, Ordering::SeqCst);
    }
    fn healthy(&self) -> bool {
        true
    }
    fn stop(self: Box<Self>) -> Result<()> {
        STOPS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn caps() -> EngineCapabilities {
    EngineCapabilities {
        tcp: true,
        udp: true,
        process_attribution: true,
        anti_cheat_safe: true,
        zero_drop_on_exit: false,
        requires_admin: true,
        requires_driver: false,
        notes: "fake".into(),
    }
}

static OK: Spec = Spec {
    mode: EngineMode::NftRedirect,
    name: "fake",
    available: true,
    stage: ImplementationStage::Real,
    capabilities: caps,
    start: |_| Ok(Box::new(Fake)),
};

static FAILS: Spec = Spec {
    mode: EngineMode::PfRedirect,
    name: "fails",
    available: false,
    stage: ImplementationStage::Real,
    capabilities: caps,
    start: |_| bail!("no"),
};

#[test]
fn lifecycle_rejects_duplicate_start_and_replaces_in_place() {
    let engine = RedirectEngine::new(&OK);
    let stops = STOPS.load(Ordering::SeqCst);
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert!(engine.replace_context(ctx(RuleAction::Direct)).is_err());
    engine.start(ctx(RuleAction::Direct)).unwrap();
    assert_eq!(engine.status(), EngineStatus::Running);
    assert!(engine.start(ctx(RuleAction::Direct)).is_err());
    engine.replace_context(ctx(RuleAction::Block)).unwrap();
    assert!(REPLACES.load(Ordering::SeqCst) >= 1);
    engine.stop().unwrap();
    engine.stop().unwrap();
    assert_eq!(STOPS.load(Ordering::SeqCst), stops + 1);
    assert_eq!(engine.status(), EngineStatus::Stopped);
}

#[test]
fn failed_start_stays_stopped_and_unavailable_build_claims_nothing() {
    let engine = RedirectEngine::new(&FAILS);
    let ctx = ctx(RuleAction::Direct);
    assert!(engine.start(ctx.clone()).is_err());
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert_eq!(Arc::strong_count(&ctx), 1);
    assert_eq!(engine.stage(), ImplementationStage::PreRegisteredStub);
    let caps = engine.capabilities();
    assert!(!caps.tcp && !caps.udp && !caps.process_attribution && !caps.anti_cheat_safe);
}

#[test]
fn dropping_a_running_engine_removes_its_redirect() {
    let stops = STOPS.load(Ordering::SeqCst);
    let engine = RedirectEngine::new(&OK);
    engine.start(ctx(RuleAction::Direct)).unwrap();
    drop(engine);
    assert!(STOPS.load(Ordering::SeqCst) > stops);
}
