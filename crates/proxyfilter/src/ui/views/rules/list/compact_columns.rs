//! Column geometry for the compact style: `#n`, switch, name, the flexible
//! summary, an action text label and the reorder pair. Header and rows read
//! these constants through the shared `columns::cell_box`, so widths cannot
//! drift; the narrow variant drops the summary column.
use super::columns::{Col, ColKind};
use crate::i18n::rules::list as tr;

const POS: Col = Col {
    key: "pos",
    header: || "",
    kind: ColKind::Fixed(64.),
};
const SWITCH: Col = Col {
    key: "enable",
    header: || "",
    kind: ColKind::Fixed(40.),
};
const NAME: Col = Col {
    key: "name",
    header: tr::name,
    kind: ColKind::Grow(1.5),
};
const SUMMARY: Col = Col {
    key: "summary",
    header: || "",
    kind: ColKind::Grow(1.9),
};
const ACTION: Col = Col {
    key: "action",
    header: tr::action,
    kind: ColKind::Grow(1.5),
};
const REORDER: Col = Col {
    key: "reorder",
    header: || "",
    kind: ColKind::Fixed(72.),
};

/// Wide layout: grip + `#n` on left, switch moved to far right.
pub(super) const COMPACT: &[Col] = &[POS, NAME, SUMMARY, ACTION, REORDER, SWITCH];

/// Narrow-window layout: `#n`, name, action, reorder and switch at far right.
pub(super) const COMPACT_NARROW: &[Col] = &[
    POS,
    Col {
        key: "name",
        header: tr::name,
        kind: ColKind::Grow(1.5),
    },
    Col {
        key: "action",
        header: tr::action,
        kind: ColKind::Grow(1.0),
    },
    REORDER,
    SWITCH,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::views::rules::list::columns::cell_flex;

    #[test]
    fn compact_layouts_keep_position_switch_name_action_reorder() {
        for (cols, has_summary) in [(COMPACT, true), (COMPACT_NARROW, false)] {
            let keys: Vec<&str> = cols.iter().map(|c| c.key).collect();
            for kept in ["pos", "enable", "name", "action", "reorder"] {
                assert!(keys.contains(&kept), "missing {kept}");
            }
            assert_eq!(keys.contains(&"summary"), has_summary);
        }
    }

    #[test]
    fn compact_cells_share_the_cell_box_flex_contract() {
        for col in COMPACT.iter().chain(COMPACT_NARROW.iter()) {
            let flex = cell_flex(col.kind);
            match col.kind {
                ColKind::Fixed(w) => {
                    assert_eq!(flex.fixed_px, Some(w), "{}", col.key);
                    assert_eq!(flex.grow, 0., "{}", col.key);
                }
                ColKind::Grow(w) => {
                    assert_eq!(flex.grow, w, "{}", col.key);
                    assert!(flex.zero_basis, "{} needs basis 0", col.key);
                }
            }
        }
    }
}
