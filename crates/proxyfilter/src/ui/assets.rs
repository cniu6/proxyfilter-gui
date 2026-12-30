//! Product brand assets and unified Fluent-stroke Lucide icons.
//! Using an explicit icon allowlist avoids bundling the entire upstream asset
//! catalog while restyling Lucide's 2 px stroke down to a crisp 1.8 px edge.
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub(crate) const LOGO_PATH: &str = "proxyfilter/logo.svg";
pub(crate) const LOGO_PNG_PATH: &str = "proxyfilter/logo.png";
/// Light-tile logo used when the interface renders in dark mode.
pub(crate) const LOGO_LIGHT_PNG_PATH: &str = "proxyfilter/logo-light.png";
/// Tile-less brand mark: dark glyph for light chrome.
pub(crate) const MARK_DAY_PNG_PATH: &str = "proxyfilter/mark-day.png";
/// Tile-less brand mark: light glyph for dark chrome.
pub(crate) const MARK_NIGHT_PNG_PATH: &str = "proxyfilter/mark-night.png";
const LOGO_SVG: &[u8] = include_bytes!("../../resources/logo.svg");
const LOGO_PNG: &[u8] = include_bytes!("../../resources/icons/logo-128.png");
const LOGO_LIGHT_PNG: &[u8] = include_bytes!("../../resources/icons/logo-light-128.png");
const MARK_DAY_PNG: &[u8] = include_bytes!("../../resources/icons/mark-day-128.png");
const MARK_NIGHT_PNG: &[u8] = include_bytes!("../../resources/icons/mark-night-128.png");
const STROKE_WIDTH: &str = "1.8";

gpui_kit::assets::icon_assets!(
    ProductIcons,
    [
        Activity,
        ArrowLeftRight,
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        ArrowUpRight,
        Ban,
        Blend,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        ChevronsDown,
        ChevronsUp,
        Columns3,
        CircleAlert,
        CircleCheck,
        ClipboardPaste,
        Clock,
        Copy,
        Cpu,
        Crosshair,
        Delete,
        Download,
        Ellipsis,
        EthernetPort,
        FileDown,
        FileText,
        FoldVertical,
        FolderOpen,
        Funnel,
        Gauge,
        GitBranch,
        Globe,
        Info,
        KeyRound,
        Keyboard,
        Languages,
        Layers,
        LayoutDashboard,
        Link,
        List,
        ListCollapse,
        ListTree,
        Lock,
        LockOpen,
        AppWindow,
        Minimize2,
        Monitor,
        MousePointer2,
        Moon,
        Network,
        Paintbrush,
        Palette,
        PanelRight,
        Pause,
        Pin,
        PinOff,
        Play,
        PlugZap,
        Plus,
        Power,
        Radio,
        RefreshCcw,
        RefreshCw,
        Rocket,
        Search,
        Server,
        Settings,
        Settings2,
        Shield,
        ShieldAlert,
        ShieldCheck,
        SlidersHorizontal,
        Sparkles,
        Split,
        Square,
        SquarePen,
        SquareTerminal,
        Sun,
        Trash,
        UnfoldVertical,
        Upload,
        Wifi,
        WindowClose,
        WindowMaximize,
        WindowMinimize,
        WindowRestore,
        Zap,
    ]
);

fn restyle(svg: &[u8]) -> Cow<'static, [u8]> {
    let text = String::from_utf8_lossy(svg);
    if !text.contains("stroke-width=\"2\"") {
        return Cow::Owned(svg.to_vec());
    }
    Cow::Owned(
        text.replacen(
            "stroke-width=\"2\"",
            &format!("stroke-width=\"{STROKE_WIDTH}\""),
            1,
        )
        .into_bytes(),
    )
}

/// The kit's own icons, for the parts it draws by itself.
#[cfg(not(target_arch = "wasm32"))]
fn kit() -> gpui_kit::assets::Assets {
    gpui_kit::assets::Assets
}

#[cfg(target_arch = "wasm32")]
fn kit() -> crate::kit_icons::KitIcons {
    crate::kit_icons::KitIcons
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ProductAssets;

impl AssetSource for ProductAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = crate::ui::mode_icons::load(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if path == LOGO_PATH {
            return Ok(Some(Cow::Borrowed(LOGO_SVG)));
        }
        if path == LOGO_PNG_PATH {
            return Ok(Some(Cow::Borrowed(LOGO_PNG)));
        }
        if path == LOGO_LIGHT_PNG_PATH {
            return Ok(Some(Cow::Borrowed(LOGO_LIGHT_PNG)));
        }
        if path == MARK_DAY_PNG_PATH {
            return Ok(Some(Cow::Borrowed(MARK_DAY_PNG)));
        }
        if path == MARK_NIGHT_PNG_PATH {
            return Ok(Some(Cow::Borrowed(MARK_NIGHT_PNG)));
        }
        if let Some(bytes) = ProductIcons.load(path)? {
            return Ok(Some(restyle(&bytes)));
        }
        if let Some(bytes) = kit().load(path)? {
            return Ok(Some(restyle(&bytes)));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = ProductIcons.list(path)?;
        paths.extend(kit().list(path)?);
        if LOGO_PATH.starts_with(path) {
            paths.push(LOGO_PATH.into());
        }
        if LOGO_PNG_PATH.starts_with(path) {
            paths.push(LOGO_PNG_PATH.into());
        }
        if LOGO_LIGHT_PNG_PATH.starts_with(path) {
            paths.push(LOGO_LIGHT_PNG_PATH.into());
        }
        if MARK_DAY_PNG_PATH.starts_with(path) {
            paths.push(MARK_DAY_PNG_PATH.into());
        }
        if MARK_NIGHT_PNG_PATH.starts_with(path) {
            paths.push(MARK_NIGHT_PNG_PATH.into());
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ProductAssets, LOGO_LIGHT_PNG_PATH, LOGO_PATH, LOGO_PNG_PATH, MARK_DAY_PNG_PATH,
        MARK_NIGHT_PNG_PATH, STROKE_WIDTH,
    };
    #[cfg_attr(not(test), allow(unused_imports))]
    use gpui_kit::assets::IconName;
    use gpui_kit::AssetSource;

    #[test]
    fn logo_and_product_icons_are_embedded_with_unified_stroke() {
        let logo = ProductAssets.load(LOGO_PATH).unwrap().expect("logo svg");
        let logo_text = String::from_utf8_lossy(&logo);
        assert!(logo_text.contains("<svg"));
        assert!(logo_text.contains("ProxyFilterGUI"));
        let logo_png = ProductAssets
            .load(LOGO_PNG_PATH)
            .unwrap()
            .expect("logo png");
        assert!(logo_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let logo_light = ProductAssets
            .load(LOGO_LIGHT_PNG_PATH)
            .unwrap()
            .expect("logo light png");
        assert!(logo_light.starts_with(b"\x89PNG\r\n\x1a\n"));
        for path in [MARK_DAY_PNG_PATH, MARK_NIGHT_PNG_PATH] {
            let mark = ProductAssets.load(path).unwrap().expect("brand mark png");
            assert!(mark.starts_with(b"\x89PNG\r\n\x1a\n"));
        }

        for icon in [
            IconName::LayoutDashboard,
            IconName::Activity,
            IconName::Split,
            IconName::Globe,
            IconName::EthernetPort,
            IconName::Cpu,
            IconName::ShieldCheck,
            IconName::Layers,
            IconName::Settings,
            IconName::Zap,
            IconName::Trash,
            IconName::RefreshCw,
            IconName::RefreshCcw,
            IconName::Download,
            IconName::ClipboardPaste,
            IconName::FoldVertical,
            IconName::UnfoldVertical,
        ] {
            let bytes = ProductAssets
                .load(&icon.path())
                .unwrap()
                .unwrap_or_else(|| panic!("missing icon {}", icon.path()));
            let svg = String::from_utf8_lossy(&bytes);
            assert!(svg.contains("<svg"), "{}", icon.path());
            assert!(
                !svg.contains("stroke-width=\"2\""),
                "unrestyled stroke in {}",
                icon.path()
            );
            assert!(
                svg.contains(&format!("stroke-width=\"{STROKE_WIDTH}\"")),
                "expected stroke {STROKE_WIDTH} in {}",
                icon.path()
            );
        }
    }

    /// Every icon the sources name must resolve through `ProductAssets`, or
    /// its button renders an empty square (the batch "move to top/bottom"
    /// buttons shipped that way before ChevronsUp/Down joined the list).
    #[test]
    fn every_icon_named_in_sources_is_bundled() {
        fn kebab(name: &str) -> String {
            let mut out = String::new();
            let mut prev: Option<char> = None;
            for c in name.chars() {
                if let Some(p) = prev {
                    let boundary = (c.is_ascii_uppercase()
                        && (p.is_ascii_lowercase() || p.is_ascii_digit()))
                        || (c.is_ascii_digit() && p.is_ascii_alphabetic());
                    if boundary {
                        out.push('-');
                    }
                }
                out.push(c.to_ascii_lowercase());
                prev = Some(c);
            }
            format!("icons/{out}.svg")
        }
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut missing = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            for marker in ["AssetIcon::", "IconName::"] {
                for (at, _) in text.match_indices(marker) {
                    let name: String = text[at + marker.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
                        continue;
                    }
                    let path = kebab(&name);
                    if ProductAssets.load(&path).unwrap().is_none() {
                        missing.push(format!("{name} ({path}) in {}", file.display()));
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "icons not bundled: {missing:#?}");
    }
}
