//! 「保存当前为新档案…」 inline form shown under the quick bar. It shares
//! the profiles page's single name field, form state and submit path, so
//! both surfaces stay identical.
use crate::ui::views::profiles::{name_form, FormKind};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::v_flex;
use gpui_kit::*;

/// `Some` while a SaveCurrent form is open; the caller stacks it under the bar.
pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Div> {
    if !matches!(
        app.profile_form.as_ref().map(|form| &form.kind),
        Some(FormKind::SaveCurrent)
    ) {
        return None;
    }
    let form = name_form(app, cx)?;
    Some(v_flex().gap_1().px_1().py_1().child(form))
}
