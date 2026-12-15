//! Shared desktop geometry and Fluent motion helpers backed by `resources/theme.json`.
use super::theme_tokens;
use gpui_kit::{px, Pixels};

pub const COMPACT_BELOW: Pixels = px(1000.);
pub const SIDEBAR_WIDTH: Pixels = px(180.);
pub const COMPACT_SIDEBAR_WIDTH: Pixels = px(144.);
pub const TITLEBAR_HEIGHT: Pixels = px(36.);
pub const STATUSBAR_HEIGHT: Pixels = px(25.);
pub const CAPTION_WIDTH: Pixels = px(44.);
pub const CAPTION_HEIGHT: Pixels = px(34.);
pub const PAGE_INSET: Pixels = px(16.);
pub const COMPACT_INSET: Pixels = px(12.);
pub const PAGE_TITLE: Pixels = px(18.);
pub const SECTION_TITLE: Pixels = px(13.);
pub const BODY: Pixels = px(13.);
pub const TABLE_TEXT: Pixels = px(12.5);
pub const CAPTION: Pixels = px(11.5);
pub const BADGE_TEXT: Pixels = px(11.);
pub const TABLE_HEADER_H: Pixels = px(30.);
pub const TABLE_ROW_H: Pixels = px(34.);
pub const TABLE_COMPACT_ROW_H: Pixels = px(28.);
pub const NOTICE_LIMIT: Pixels = px(84.);
pub const CARD_RADIUS: Pixels = px(8.);
pub const SUBCARD_RADIUS: Pixels = px(6.);
pub const ROW_RADIUS: Pixels = px(6.);
pub const METRIC_SIZE: Pixels = px(22.);
pub const COMPACT_METRIC_SIZE: Pixels = px(18.);
pub const CHART_HEIGHT: Pixels = px(148.);
pub const ROUTE_WIDTH: Pixels = px(264.);
pub const LOG_LINE_LIMIT: usize = 30;

pub(super) fn page_enter_ms() -> u64 {
    theme_tokens::active().motion.page_enter_ms
}

pub(super) fn nav_slide_ms() -> u64 {
    theme_tokens::active().motion.nav_slide_ms
}

pub(super) fn welcome_enter_ms() -> u64 {
    theme_tokens::active().motion.welcome_enter_ms
}

pub(super) fn theme_ripple_ms() -> u64 {
    theme_tokens::active().motion.theme_ripple_ms
}

pub(super) fn theme_ripple_hold_ms() -> u64 {
    theme_tokens::active().motion.theme_ripple_hold_ms
}
