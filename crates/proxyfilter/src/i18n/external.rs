//! Runtime discovery and bounded loading of external JSON language packs.
//! External files live under `<exe_dir>/locales/` or `<data_dir>/locales/` as
//! either `<tag>/<namespace>.json` directories or combined `<tag>.json` files.
//! Missing keys automatically fall back to the active built-in pack and then `en`.
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_PACK_FILE_BYTES: u64 = 256 * 1024;
const MAX_CUSTOM_PACKS: usize = 32;
const MAX_INTERNED_STRINGS: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackInfo {
    pub(crate) tag: String,
    pub(crate) display_name: String,
}

#[derive(Default)]
struct State {
    active_custom: Option<String>,
    /// Loaded packs indexed by canonical tag (built-in overrides OR custom packs).
    packs: BTreeMap<String, LoadedPack>,
}

struct LoadedPack {
    info: PackInfo,
    entries: HashMap<String, &'static str>,
}

static STATE: OnceLock<RwLock<State>> = OnceLock::new();
static INTERNER: OnceLock<parking_lot::Mutex<HashSet<&'static str>>> = OnceLock::new();

fn state() -> &'static RwLock<State> {
    STATE.get_or_init(|| RwLock::new(State::default()))
}

fn intern(value: String) -> Option<&'static str> {
    let mut set = INTERNER
        .get_or_init(|| parking_lot::Mutex::new(HashSet::new()))
        .lock();
    if let Some(&existing) = set.get(value.as_str()) {
        return Some(existing);
    }
    if set.len() >= MAX_INTERNED_STRINGS {
        return None;
    }
    let leaked: &'static str = Box::leak(value.into_boxed_str());
    set.insert(leaked);
    Some(leaked)
}

fn valid_tag(tag: &str) -> bool {
    (2..=24).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !tag.starts_with(['-', '_'])
}

fn is_builtin_tag(tag: &str) -> bool {
    super::Locale::ALL.iter().any(|locale| locale.tag() == tag)
}

fn read_bounded_json(path: &Path) -> Option<serde_json::Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_PACK_FILE_BYTES {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(trimmed).ok()
}

pub(super) fn flatten_json(
    prefix: &str,
    value: serde_json::Value,
    out: &mut HashMap<String, &'static str>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_json(&next, v, out);
            }
        }
        serde_json::Value::String(text) if !text.trim().is_empty() => {
            if let Some(leaked) = intern(text) {
                out.insert(prefix.to_owned(), leaked);
            }
        }
        _ => {}
    }
}

fn load_dir_pack(
    dir: &Path,
    entries: &mut HashMap<String, &'static str>,
    name: &mut Option<String>,
) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(value) = read_bounded_json(&path) else {
            continue;
        };
        if stem == "_meta" || stem == "meta" {
            if let Some(label) = value
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                *name = Some(label.to_owned());
            }
            continue;
        }
        flatten_json(stem, value, entries);
    }
}

fn load_file_pack(
    path: &Path,
    entries: &mut HashMap<String, &'static str>,
    name: &mut Option<String>,
) {
    let Some(mut value) = read_bounded_json(path) else {
        return;
    };
    if let Some(obj) = value.as_object_mut() {
        let meta = obj.remove("_meta").or_else(|| {
            obj.get("meta")
                .and_then(|m| m.get("name"))
                .and_then(|n| n.as_str())
                .is_some()
                .then(|| obj.remove("meta"))
                .flatten()
        });
        if let Some(meta) = meta {
            if let Some(label) = meta
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                *name = Some(label.to_owned());
            }
        }
    }
    flatten_json("", value, entries);
}

fn scan_root(root: &Path, out: &mut BTreeMap<String, LoadedPack>) {
    let locales_dir = root.join("locales");
    let Ok(meta) = fs::symlink_metadata(&locales_dir) else {
        return;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return;
    }
    let Ok(read) = fs::read_dir(&locales_dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|x| x.path())).collect();
    children.sort();
    for child in children {
        if out.len() >= MAX_CUSTOM_PACKS {
            break;
        }
        let Ok(cmeta) = fs::symlink_metadata(&child) else {
            continue;
        };
        if cmeta.file_type().is_symlink() {
            continue;
        }
        let (tag, is_dir) = if cmeta.is_dir() {
            let Some(tag) = child.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            (tag.to_owned(), true)
        } else if cmeta.is_file()
            && child
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            let Some(tag) = child.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            (tag.to_owned(), false)
        } else {
            continue;
        };
        if !valid_tag(&tag) {
            continue;
        }
        let pack = out.entry(tag.clone()).or_insert_with(|| LoadedPack {
            info: PackInfo {
                tag: tag.clone(),
                display_name: tag.clone(),
            },
            entries: HashMap::new(),
        });
        let mut custom_name = None;
        if is_dir {
            load_dir_pack(&child, &mut pack.entries, &mut custom_name);
        } else {
            load_file_pack(&child, &mut pack.entries, &mut custom_name);
        }
        if let Some(label) = custom_name {
            pack.info.display_name = label;
        } else if let Some(&name) = pack.entries.get("settings.language_name") {
            pack.info.display_name = name.to_owned();
        }
    }
    out.retain(|_, p| !p.entries.is_empty());
}

/// Scan `<exe_dir>/locales` and `<data_dir>/locales` for JSON packs and overrides.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) fn reload(data_dir: Option<&Path>) {
    let mut loaded = BTreeMap::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            scan_root(parent, &mut loaded);
        }
    }
    if let Some(dir) = data_dir {
        scan_root(dir, &mut loaded);
    }
    let mut guard = state().write();
    if let Some(active) = &guard.active_custom {
        if !loaded.contains_key(active) {
            guard.active_custom = None;
        }
    }
    guard.packs = loaded;
}

/// Custom (non-built-in) language packs currently available on disk.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) fn custom_packs() -> Vec<PackInfo> {
    state()
        .read()
        .packs
        .iter()
        .filter(|(tag, _)| !is_builtin_tag(tag))
        .map(|(_, pack)| pack.info.clone())
        .collect()
}

#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) fn activate_custom(tag: &str) -> bool {
    let mut guard = state().write();
    if !is_builtin_tag(tag) && guard.packs.contains_key(tag) {
        guard.active_custom = Some(tag.to_owned());
        true
    } else {
        guard.active_custom = None;
        false
    }
}

pub(crate) fn clear_custom() {
    state().write().active_custom = None;
}

/// Look up an active custom pack entry or an external override for a built-in locale tag.
#[cfg_attr(test, allow(dead_code))]
pub(super) fn lookup(builtin_tag: &str, key: &str) -> Option<&'static str> {
    let guard = state().read();
    if let Some(custom) = &guard.active_custom {
        if let Some(value) = guard.packs.get(custom).and_then(|p| p.entries.get(key)) {
            return Some(*value);
        }
    }
    guard
        .packs
        .get(builtin_tag)
        .and_then(|p| p.entries.get(key))
        .copied()
}

#[cfg(test)]
pub(super) fn parse_pack_dir_for_test(root: &Path) -> BTreeMap<String, (String, Vec<String>)> {
    let mut out = BTreeMap::new();
    scan_root(root, &mut out);
    out.into_iter()
        .map(|(k, v)| (k, (v.info.display_name, v.entries.into_keys().collect())))
        .collect()
}
