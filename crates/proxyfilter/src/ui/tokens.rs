//! Shared desktop geometry and Fluent motion helpers backed by `resources/theme.json`.
use super::theme_tokens;
use gpui_kit::{px, Pixels};

pub const COMPACT_BELOW: Pixels = px(1000.);
/// Below this height a narrow window scrolls its dense pages as a whole.
pub const SHORT_BELOW: Pixels = px(860.);
/// Below this height the sidebar drops its traffic chart, keeping the numbers.
pub const CRAMPED_BELOW: Pixels = px(680.);
/// Height a dense table keeps when its page scrolls as a whole.
pub const SCROLLED_TABLE_H: Pixels = px(420.);
// From this width a detail panel sits beside its table instead of below it.
pub const WIDE_FROM: Pixels = px(1280.);
pub const SIDEBAR_WIDTH: Pixels = px(180.);
pub const COMPACT_SIDEBAR_WIDTH: Pixels = px(156.);
/// Below this width the sidebar is a rail of icons.
pub const ULTRA_COMPACT_BELOW: Pixels = px(900.);
/// Below this content width toolbar buttons keep their icon and drop the text.
pub const ICON_BUTTONS_BELOW: Pixels = px(760.);
/// The main window cannot be made smaller than this.
pub const MIN_WINDOW: (f32, f32) = (560., 440.);
pub const ULTRA_COMPACT_SIDEBAR_WIDTH: Pixels = px(52.);
/// The main window's title row holds the search box.
pub const TITLEBAR_HEIGHT: Pixels = px(48.);
/// Small windows (recovery, unlock) have a plain title row.
pub const SMALL_TITLEBAR_HEIGHT: Pixels = px(36.);
/// The row of page tabs and page controls under the title row.
pub const NAVBAR_HEIGHT: Pixels = px(40.);
pub const SEARCH_WIDTH: Pixels = px(400.);
/// macOS native traffic lights sit at the window's top-left; titlebar content
/// starts right of them. They do not zoom, so the room for them is divided by
/// the zoom.
pub fn traffic_light_inset() -> Pixels {
    px(76. / super::zoom::factor())
}
pub const STATUSBAR_HEIGHT: Pixels = px(30.);
pub const CAPTION_WIDTH: Pixels = px(44.);
pub const CAPTION_HEIGHT: Pixels = px(34.);
pub const PAGE_INSET: Pixels = px(16.);
pub const COMPACT_INSET: Pixels = px(12.);
// One type scale for every page: title 18, section/body/table 13, caption and
// table headers 12, badges 11. Pages never pick sizes of their own.
pub const PAGE_TITLE: Pixels = px(18.);
pub const SECTION_TITLE: Pixels = px(13.);
pub const BODY: Pixels = px(13.);
/// Page tabs, and the totals in a table header.
pub const NAV_TEXT: Pixels = px(14.);
pub const TABLE_TEXT: Pixels = px(13.);
pub const CAPTION: Pixels = px(12.);
pub const BADGE_TEXT: Pixels = px(11.);
/// Dense virtual tables (connections, rules, proxies): Argus-style 30 px rows
/// under a 32 px header, 10 px cell padding on both sides.
pub const TABLE_HEADER_H: Pixels = px(32.);
pub const TABLE_ROW_H: Pixels = px(30.);
/// A header with a line of totals above the titles.
pub const TABLE_TOTALS_H: Pixels = px(52.);
pub const TABLE_CELL_PAD: Pixels = px(10.);
pub const TABLE_FOOTER_H: Pixels = px(30.);
/// A table that fills the page never collapses below this.
pub const TABLE_MIN_H: Pixels = px(220.);
/// Fixed side panel beside a dense table (connection details).
pub const SIDE_PANEL_W: Pixels = px(320.);
pub const NOTICE_LIMIT: Pixels = px(84.);
/// One height for every control on a page or in a dialog: buttons, pickers,
/// text fields, segmented tracks (26 px thumb, 2 px inset, 1 px border) and
/// dropdown items. See `widgets::control`.
pub const CONTROL_H: Pixels = px(32.);
/// Controls inside a 30 px table or list row.
pub const CONTROL_DENSE_H: Pixels = px(24.);
pub const MENU_ITEM_H: Pixels = px(32.);
/// A dropdown is at least this wide even under a short trigger like "TCP".
pub const MENU_MIN_W: Pixels = px(160.);
pub const CARD_RADIUS: Pixels = px(8.);
pub const SUBCARD_RADIUS: Pixels = px(6.);
pub const ROW_RADIUS: Pixels = px(6.);
/// Large light figures of the overview band.
pub const BAND_H: Pixels = px(124.);
pub const FIGURE_SIZE: Pixels = px(30.);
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
