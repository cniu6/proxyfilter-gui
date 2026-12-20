//! XDG Desktop Portal appearance settings (`org.freedesktop.appearance`).
//!
//! One-shot reads of `color-scheme` and `accent-color`, plus a single shared
//! `SettingChanged` watcher so the tray icon and the accent colour follow the
//! desktop live instead of only when the window repaints. The watcher thread
//! lives for the whole process; subscribers unregister by dropping their token.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use zbus::zvariant::{OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY_COLOR_SCHEME: &str = "color-scheme";
const KEY_ACCENT: &str = "accent-color";

/// One appearance setting that changed. `None` means "no preference".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Dark(Option<bool>),
    Accent(Option<u32>),
}

/// Portal `color-scheme`: 1 prefers dark, 2 prefers light, 0 has no preference.
pub(crate) fn parse_color_scheme(code: u32) -> Option<bool> {
    match code {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn unwrap_variants<'a, 'b>(mut value: &'b Value<'a>) -> &'b Value<'a> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

/// A `color-scheme` payload, possibly wrapped in nested variants.
pub(crate) fn dark_from_value(value: &Value<'_>) -> Option<bool> {
    match unwrap_variants(value) {
        Value::U32(code) => parse_color_scheme(*code),
        _ => None,
    }
}

/// An `accent-color` payload `(ddd)`. Components outside `0.0..=1.0` mean the
/// user has no accent preference, per the portal specification.
pub(crate) fn accent_from_value(value: &Value<'_>) -> Option<u32> {
    let Value::Structure(structure) = unwrap_variants(value) else {
        return None;
    };
    let [r, g, b] = structure.fields() else {
        return None;
    };
    let channel = |field: &Value<'_>| match unwrap_variants(field) {
        Value::F64(v) if v.is_finite() && (0.0..=1.0).contains(v) => {
            Some((v * 255.0).round() as u32)
        }
        _ => None,
    };
    let rgb = (channel(r)? << 16) | (channel(g)? << 8) | channel(b)?;
    (rgb != 0).then_some(rgb)
}

/// Route one `SettingChanged` signal to the setting this app follows.
pub(crate) fn classify(namespace: &str, key: &str, value: &Value<'_>) -> Option<Change> {
    if namespace != NAMESPACE {
        return None;
    }
    match key {
        KEY_COLOR_SCHEME => Some(Change::Dark(dark_from_value(value))),
        KEY_ACCENT => Some(Change::Accent(accent_from_value(value))),
        _ => None,
    }
}

fn read_value(key: &str) -> Option<OwnedValue> {
    let connection = zbus::blocking::Connection::session().ok()?;
    let reply = connection
        .call_method(
            Some(DESTINATION),
            PATH,
            Some(INTERFACE),
            "Read",
            &(NAMESPACE, key),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

/// Current portal `color-scheme`, or `None` without a portal or preference.
pub(crate) fn read_dark() -> Option<bool> {
    let value = read_value(KEY_COLOR_SCHEME)?;
    dark_from_value(&value)
}

/// Current portal `accent-color` as `0xRRGGBB`.
pub(crate) fn read_accent() -> Option<u32> {
    let value = read_value(KEY_ACCENT)?;
    accent_from_value(&value)
}

const NO_ACCENT: u32 = u32::MAX;
static ACCENT: AtomicU32 = AtomicU32::new(NO_ACCENT);
static DARK: AtomicU8 = AtomicU8::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Last accent the watcher saw. Starts the watcher on first use.
pub(crate) fn cached_accent() -> Option<u32> {
    ensure_started();
    let value = ACCENT.load(Ordering::Acquire);
    (value != NO_ACCENT).then_some(value)
}

/// Last `color-scheme` the watcher saw (`Some(true)` is dark).
#[allow(dead_code)]
pub(crate) fn cached_dark() -> Option<bool> {
    match DARK.load(Ordering::Acquire) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Bumped whenever a watched setting changes, so pollers can cheaply notice.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

fn record(change: Change) {
    match change {
        Change::Dark(dark) => DARK.store(
            match dark {
                Some(false) => 1,
                Some(true) => 2,
                None => 0,
            },
            Ordering::Release,
        ),
        Change::Accent(accent) => ACCENT.store(accent.unwrap_or(NO_ACCENT), Ordering::Release),
    }
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

type Callback = Arc<dyn Fn(Change) + Send + Sync>;

struct Hub {
    subscribers: Mutex<Vec<(u64, Callback)>>,
    next: AtomicU64,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub {
        subscribers: Mutex::new(Vec::new()),
        next: AtomicU64::new(1),
    })
}

/// Unsubscribes on drop.
pub(crate) struct Subscription(u64);

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut subscribers) = hub().subscribers.lock() {
            subscribers.retain(|(id, _)| *id != self.0);
        }
    }
}

/// Receive every watched change on the watcher thread (keep it short).
pub(crate) fn subscribe(callback: impl Fn(Change) + Send + Sync + 'static) -> Subscription {
    let hub = hub();
    let id = hub.next.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut subscribers) = hub.subscribers.lock() {
        subscribers.push((id, Arc::new(callback)));
    }
    ensure_started();
    Subscription(id)
}

fn dispatch(change: Change) {
    record(change);
    let callbacks: Vec<Callback> = hub()
        .subscribers
        .lock()
        .map(|subscribers| subscribers.iter().map(|(_, cb)| Arc::clone(cb)).collect())
        .unwrap_or_default();
    for callback in callbacks {
        callback(change);
    }
}

fn ensure_started() {
    static START: Once = Once::new();
    // Unit tests drive `dispatch` directly and must not race a real session bus.
    if cfg!(test) {
        return;
    }
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("proxyfilter-portal".into())
            .spawn(watch_loop);
    });
}

fn watch_loop() {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return;
    };
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(INTERFACE)
        .and_then(|b| b.member("SettingChanged"))
        .and_then(|b| b.path(PATH))
        .map(|b| b.build())
    else {
        return;
    };
    // Subscribe first, then read, so a change between the two is not lost.
    let Ok(signals) = zbus::blocking::MessageIterator::for_match_rule(rule, &connection, None)
    else {
        return;
    };
    if let Some(dark) = read_dark() {
        dispatch(Change::Dark(Some(dark)));
    }
    if let Some(accent) = read_accent() {
        dispatch(Change::Accent(Some(accent)));
    }
    for message in signals {
        let Ok(message) = message else { break };
        let Ok((namespace, key, value)) =
            message.body().deserialize::<(String, String, OwnedValue)>()
        else {
            continue;
        };
        if let Some(change) = classify(&namespace, &key, &value) {
            dispatch(change);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{StructureBuilder, Value};

    fn accent(r: f64, g: f64, b: f64) -> Value<'static> {
        Value::Structure(
            StructureBuilder::new()
                .add_field(r)
                .add_field(g)
                .add_field(b)
                .build()
                .unwrap(),
        )
    }

    #[test]
    fn color_scheme_codes_map_to_a_tristate() {
        assert_eq!(parse_color_scheme(1), Some(true));
        assert_eq!(parse_color_scheme(2), Some(false));
        assert_eq!(parse_color_scheme(0), None);
        assert_eq!(parse_color_scheme(9), None);
    }

    #[test]
    fn color_scheme_survives_nested_variants() {
        let nested = Value::Value(Box::new(Value::Value(Box::new(Value::U32(1)))));
        assert_eq!(dark_from_value(&nested), Some(true));
        assert_eq!(dark_from_value(&Value::U32(2)), Some(false));
        assert_eq!(dark_from_value(&Value::Str("dark".into())), None);
    }

    #[test]
    fn accent_converts_normalised_floats_and_rejects_unset() {
        assert_eq!(accent_from_value(&accent(1.0, 0.0, 0.0)), Some(0xff0000));
        assert_eq!(
            accent_from_value(&accent(0.2392, 0.6824, 0.9137)),
            Some(0x3daee9)
        );
        // Out-of-range channels are the portal's way of saying "no accent".
        assert_eq!(accent_from_value(&accent(-1.0, -1.0, -1.0)), None);
        assert_eq!(accent_from_value(&accent(1.2, 0.5, 0.5)), None);
        assert_eq!(accent_from_value(&accent(f64::NAN, 0.5, 0.5)), None);
        assert_eq!(accent_from_value(&accent(0.0, 0.0, 0.0)), None);
        assert_eq!(accent_from_value(&Value::U32(3)), None);
        let wrapped = Value::Value(Box::new(accent(0.0, 1.0, 0.0)));
        assert_eq!(accent_from_value(&wrapped), Some(0x00ff00));
    }

    #[test]
    fn only_the_appearance_namespace_and_known_keys_are_routed() {
        let dark = Value::U32(1);
        assert_eq!(
            classify(NAMESPACE, "color-scheme", &dark),
            Some(Change::Dark(Some(true)))
        );
        assert_eq!(
            classify(NAMESPACE, "accent-color", &accent(0.0, 0.0, 1.0)),
            Some(Change::Accent(Some(0x0000ff)))
        );
        assert_eq!(classify(NAMESPACE, "contrast", &dark), None);
        assert_eq!(classify("org.gnome.desktop", "color-scheme", &dark), None);
    }

    #[test]
    fn dispatch_records_state_and_reaches_subscribers_until_dropped() {
        use std::sync::atomic::AtomicUsize;
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&seen);
        let token = subscribe(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let before = generation();
        dispatch(Change::Dark(Some(true)));
        dispatch(Change::Accent(Some(0x123456)));
        assert!(generation() >= before + 2);
        assert_eq!(cached_dark(), Some(true));
        assert_eq!(cached_accent(), Some(0x123456));
        assert!(seen.load(Ordering::SeqCst) >= 2);
        drop(token);
        let after = seen.load(Ordering::SeqCst);
        dispatch(Change::Dark(Some(false)));
        assert_eq!(seen.load(Ordering::SeqCst), after);
        dispatch(Change::Accent(None));
        assert_eq!(cached_accent(), None);
    }
}
