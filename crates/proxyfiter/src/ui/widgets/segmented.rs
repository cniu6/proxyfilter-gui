//! Segmented selector: a row of small buttons where the active option is
//! `primary` and the rest are `outline`. Buttons keep keyboard focus and
//! carry an accessibility label.
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Sizable,
};
use gpui_kit::*;

/// Index of `selected` inside `options`; kept for tests and future aria state.
#[cfg(test)]
fn selected_index<T: PartialEq>(options: &[(T, &'static str)], selected: T) -> Option<usize> {
    options.iter().position(|(value, _)| *value == selected)
}

/// One segmented control. `on_select` runs on the UI thread with the app.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    on_select: impl Fn(&mut ProxyFiterApp, T) + Clone + 'static,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    h_flex()
        .items_center()
        .gap_1()
        .children(options.iter().enumerate().map(|(i, &(value, label))| {
            let active = value == selected;
            let pick = on_select.clone();
            let button = Button::new((id, i))
                .small()
                .label(label)
                .accessibility_label(label);
            let button = if active {
                button.primary()
            } else {
                button.outline()
            };
            button.on_click(cx.listener(move |this, _, _, cx| {
                pick(this, value);
                cx.notify();
            }))
        }))
}

#[cfg(test)]
mod tests {
    use super::selected_index;

    #[test]
    fn selected_index_finds_the_active_option() {
        let options = [(1u8, "一"), (2, "二"), (3, "三")];
        assert_eq!(selected_index(&options, 2), Some(1));
        assert_eq!(selected_index(&options, 9), None);
        assert_eq!(selected_index::<u8>(&[], 1), None);
    }
}
