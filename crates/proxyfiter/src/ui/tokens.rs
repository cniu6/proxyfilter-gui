//! Shared desktop geometry. Only the shell decides when to compact the layout.
use gpui_kit::{px, Pixels};

pub const COMPACT_BELOW: Pixels = px(1000.);
pub const SIDEBAR_WIDTH: Pixels = px(182.);
pub const COMPACT_SIDEBAR_WIDTH: Pixels = px(134.);
pub const CARD_RADIUS: Pixels = px(10.);
pub const SUBCARD_RADIUS: Pixels = px(8.);
pub const ROW_RADIUS: Pixels = px(6.);
pub const CHART_HEIGHT: Pixels = px(184.);
pub const RIGHT_RANK_WIDTH: Pixels = px(296.);
pub const PROXY_CARD_WIDTH: Pixels = px(310.);
pub const LOG_LINE_LIMIT: usize = 30;
