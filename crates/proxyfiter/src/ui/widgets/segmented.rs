//! Segmented selector built on the kit's connected `ToggleGroup`, so every
//! multi-choice row in the app shares one native control and one style.
//!
//! The reference product's segmented control is a recessed track holding flat
//! options, with the selected option as a raised neutral. The kit's `outline`
//! variant instead outlines every option, so a row reads as a set of separate
//! buttons — which is exactly the mixed look this module removes. Here the
//! track owns the border, the background, the padding and the radius, and each
//! option is a borderless `Toggle` whose checked state paints the raised
//! neutral from [`palette::checked`](crate::ui::palette::checked).
//!
//! The checked fill is applied through the toggle's own style, after the kit
//! applies its pressed and hover styles, so it always wins and a hover never
//! looks like a selection.
use crate::ui::tokens::ROW_RADIUS;
use crate::ui::{palette, ProxyFiterApp};
use gpui_kit::component::{
    button::{Toggle, ToggleGroup},
    h_flex,
    theme::ActiveTheme,
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The option the user just turned on. Clicking the selected option turns it
/// off, which means "no change" for a single-select group.
pub(crate) fn clicked_index(states: &[bool], previous: Option<usize>) -> Option<usize> {
    states
        .iter()
        .enumerate()
        .find(|(index, on)| **on && Some(*index) != previous)
        .map(|(index, _)| index)
}

/// The recessed track every segmented group sits in: one stroke, one surface,
/// the shared small radius, and a 2 px padding that keeps the options inside
/// the border at every theme radius.
pub(crate) fn track(group: ToggleGroup, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .min_w_0()
        .flex_shrink_0()
        .rounded(ROW_RADIUS)
        .border_1()
        .border_color(theme.border)
        .bg(palette::track(cx))
        .p_0p5()
        .child(group)
}

/// One option inside a [`track`]. Checked options paint the raised neutral;
/// hover keeps the kit's weaker tint, so the two states stay distinguishable.
pub(crate) fn option(id: impl Into<ElementId>, checked: bool, cx: &App) -> Toggle {
    let theme = cx.theme();
    Toggle::new(id)
        .small()
        .checked(checked)
        .when(checked, |toggle| {
            toggle.bg(palette::checked(cx)).text_color(theme.foreground)
        })
}

/// One labelled segmented control. `on_select` runs on the UI thread with the
/// app and the chosen value.
pub fn segmented<T, L>(
    id: &'static str,
    options: &[(T, L)],
    selected: T,
    on_select: impl Fn(&mut ProxyFiterApp, T, &mut Window, &mut Context<ProxyFiterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFiterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    let selected_index = options.iter().position(|(value, _)| *value == selected);
    let values: Vec<T> = options.iter().map(|(value, _)| value.clone()).collect();
    let group = ToggleGroup::new(id)
        .segmented()
        .small()
        .children(options.iter().enumerate().map(|(index, (_, label))| {
            let label: SharedString = label.clone().into();
            option((id, index), selected_index == Some(index), cx)
                .label(label.clone())
                .tooltip(label)
        }))
        .on_click(cx.listener(move |this, states: &Vec<bool>, window, cx| {
            let Some(index) = clicked_index(states, selected_index) else {
                return;
            };
            if let Some(value) = values.get(index).cloned() {
                on_select(this, value, window, cx);
                cx.notify();
            }
        }));
    h_flex().min_w_0().child(track(group, cx))
}

#[cfg(test)]
mod tests {
    use super::clicked_index;

    #[test]
    fn clicked_index_ignores_releasing_the_selected_option() {
        assert_eq!(clicked_index(&[true, false, false], Some(1)), Some(0));
        assert_eq!(clicked_index(&[false, true, false], Some(1)), None);
        assert_eq!(clicked_index(&[false, true, false], None), Some(1));
        assert_eq!(clicked_index(&[false, false, false], Some(0)), None);
    }
}
