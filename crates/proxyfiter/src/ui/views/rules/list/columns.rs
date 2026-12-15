//! Shared column geometry for the classic table. The header and every data
//! row read these constants so the two can never drift apart.

// Explicit imports only: `gpui_kit::*` also exports a `test` attribute macro
// that would shadow Rust's built-in `#[test]` inside the test module.
use crate::i18n::rules::list as tr;
use gpui_kit::{div, px, Div, Styled};

/// One table column: fixed pixel width or a flex grow weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ColKind {
    Fixed(f32),
    Grow(f32),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Col {
    pub key: &'static str,
    pub header: fn() -> &'static str,
    pub kind: ColKind,
}

const ENABLE: Col = Col {
    key: "enable",
    header: || "",
    kind: ColKind::Fixed(40.),
};
const POSITION: Col = Col {
    key: "pos",
    header: || "#",
    kind: ColKind::Fixed(36.),
};
const NAME: Col = Col {
    key: "name",
    header: tr::name,
    kind: ColKind::Grow(1.9),
};
const APPS: Col = Col {
    key: "apps",
    header: tr::applications,
    kind: ColKind::Grow(1.25),
};
const HOSTS: Col = Col {
    key: "hosts",
    header: tr::target_host,
    kind: ColKind::Grow(1.45),
};
const PORTS: Col = Col {
    key: "ports",
    header: tr::port,
    kind: ColKind::Grow(0.75),
};
const PROTO: Col = Col {
    key: "proto",
    header: tr::protocol,
    kind: ColKind::Fixed(78.),
};
const ACTION: Col = Col {
    key: "action",
    header: tr::action,
    kind: ColKind::Grow(1.9),
};
const HITS: Col = Col {
    key: "hits",
    header: tr::hits,
    kind: ColKind::Fixed(68.),
};
const REORDER: Col = Col {
    key: "reorder",
    header: || "",
    kind: ColKind::Fixed(76.),
};

/// Wide layout: the full Proxifier-style column set.
pub(super) const WIDE: &[Col] = &[
    ENABLE, POSITION, NAME, APPS, HOSTS, PORTS, PROTO, ACTION, HITS, REORDER,
];

/// Compact layout: switch, position, name with a two-line summary, the action
/// pill and the reorder pair. The header row is hidden in this mode.
pub(super) const NARROW: &[Col] = &[
    ENABLE,
    POSITION,
    Col {
        key: "name",
        header: tr::name,
        kind: ColKind::Grow(1.6),
    },
    Col {
        key: "action",
        header: tr::action,
        kind: ColKind::Grow(1.0),
    },
    REORDER,
];

/// The flex contract one column cell must satisfy, kept as plain data so the
/// grow/basis rule is testable without a window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CellFlex {
    /// Fixed columns carry their pixel width; grow columns carry none.
    pub fixed_px: Option<f32>,
    pub grow: f32,
    pub shrink: f32,
    /// Grow columns must lay out from a zero basis: `flex_grow` alone leaves
    /// the basis at `auto`, so each cell would be sized by its own content
    /// and header/rows would disagree about column widths.
    pub zero_basis: bool,
}

pub(super) fn cell_flex(kind: ColKind) -> CellFlex {
    match kind {
        ColKind::Fixed(w) => CellFlex {
            fixed_px: Some(w),
            grow: 0.,
            shrink: 0.,
            zero_basis: false,
        },
        ColKind::Grow(w) => CellFlex {
            fixed_px: None,
            grow: w,
            shrink: 1.,
            zero_basis: true,
        },
    }
}

/// The single cell container shared by the header, data rows and the pinned
/// default row — column widths can never drift between them. This is the
/// only place `flex_grow` may appear in the rules views.
pub(super) fn cell_box(kind: ColKind) -> Div {
    let flex = cell_flex(kind);
    match flex.fixed_px {
        Some(w) => div().w(px(w)).flex_shrink_0().overflow_hidden(),
        None => div()
            .flex_grow(flex.grow)
            .flex_shrink(flex.shrink)
            .flex_basis(gpui_kit::relative(0.))
            .min_w_0()
            .overflow_hidden(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_layouts_are_non_empty_with_unique_keys() {
        for cols in [WIDE, NARROW] {
            assert!(!cols.is_empty());
            let mut keys: Vec<&str> = cols.iter().map(|c| c.key).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), cols.len(), "duplicate column key");
        }
    }

    #[test]
    fn fixed_widths_are_positive_and_grow_weights_sum_above_zero() {
        for cols in [WIDE, NARROW] {
            let grow: f32 = cols
                .iter()
                .map(|c| match c.kind {
                    ColKind::Grow(w) => w,
                    ColKind::Fixed(_) => 0.,
                })
                .sum();
            assert!(grow > 0., "layout needs at least one flex column");
            for col in cols.iter() {
                match col.kind {
                    ColKind::Fixed(w) => assert!(w > 0., "{} fixed width", col.key),
                    ColKind::Grow(w) => assert!(w > 0., "{} grow weight", col.key),
                }
            }
        }
    }

    #[test]
    fn grow_cells_must_start_from_a_zero_basis() {
        for cols in [WIDE, NARROW] {
            for col in cols.iter() {
                let flex = cell_flex(col.kind);
                match col.kind {
                    ColKind::Fixed(w) => {
                        assert_eq!(flex.fixed_px, Some(w), "{}", col.key);
                        assert_eq!(flex.grow, 0., "{}", col.key);
                        assert_eq!(flex.shrink, 0., "{}", col.key);
                    }
                    ColKind::Grow(w) => {
                        assert_eq!(flex.fixed_px, None, "{}", col.key);
                        assert_eq!(flex.grow, w, "{}", col.key);
                        assert_eq!(flex.shrink, 1., "{}", col.key);
                        assert!(flex.zero_basis, "{} needs basis 0", col.key);
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_layout_drops_the_detail_columns_but_keeps_controls() {
        let keys: Vec<&str> = NARROW.iter().map(|c| c.key).collect();
        for kept in ["enable", "pos", "name", "action", "reorder"] {
            assert!(keys.contains(&kept), "missing {kept}");
        }
        for dropped in ["apps", "hosts", "ports", "proto", "hits"] {
            assert!(!keys.contains(&dropped), "narrow keeps {dropped}");
        }
    }
}
