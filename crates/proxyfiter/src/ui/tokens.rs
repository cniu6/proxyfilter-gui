//! Shared desktop geometry. Only the shell decides when to compact the layout.
use gpui_kit::{px, Pixels};

pub const COMPACT_BELOW: Pixels = px(1000.);
pub const SIDEBAR_WIDTH: Pixels = px(184.);
pub const COMPACT_SIDEBAR_WIDTH: Pixels = px(144.);
pub const PAGE_INSET: Pixels = px(20.);
pub const COMPACT_INSET: Pixels = px(12.);
pub const PAGE_TITLE: Pixels = px(18.);
pub const BODY: Pixels = px(14.);
pub const CAPTION: Pixels = px(12.);
pub const NOTICE_LIMIT: Pixels = px(84.);
pub const CARD_RADIUS: Pixels = px(10.);
pub const SUBCARD_RADIUS: Pixels = px(8.);
pub const ROW_RADIUS: Pixels = px(6.);
pub const METRIC_SIZE: Pixels = px(24.);
pub const COMPACT_METRIC_SIZE: Pixels = px(20.);
pub const CHART_HEIGHT: Pixels = px(156.);
pub const ROUTE_WIDTH: Pixels = px(288.);
pub const LOG_LINE_LIMIT: usize = 30;
pub const THEME_RIPPLE_MS: u64 = 300;
pub const THEME_RIPPLE_HOLD_MS: u64 = 340;
