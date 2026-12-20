//! Status chip of a per-application `DirectNic` rule on the independent path.
use crate::i18n::directnic as tr;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use gpui_kit::*;
use proxyfilter_engine::independent_nic::{published_statuses, PathState};

/// `None` for rules the engine has no state for (feature off or engine stopped).
pub(super) fn chip(rule_id: &str, cx: &App) -> Option<Div> {
    let status = published_statuses()
        .into_iter()
        .find(|s| s.rule_id == rule_id)?;
    let (text, tone) = match status.state {
        PathState::Active => (tr::chip_active(), TagTone::Accent),
        PathState::Pending => (tr::chip_pending(), TagTone::Warning),
        PathState::Unsupported => (tr::chip_unsupported(), TagTone::Neutral),
    };
    Some(tag_pill(text, tone, cx))
}
