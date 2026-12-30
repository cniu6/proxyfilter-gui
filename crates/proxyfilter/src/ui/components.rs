use crate::i18n::{self, settings as settings_tr, shell as tr};
use crate::ui::palette;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, ROW_RADIUS, SECTION_TITLE};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::prose::prose;
use crate::ui::{
    widgets::{pill::semantic_badge, segmented::segmented_wrap},
    ProxyFilterApp,
};
use gpui_kit::component::{
    h_flex, menu::PopupMenuItem, switch::Switch, theme::ActiveTheme, v_flex, Icon, IconName,
    IconNamed, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::{Language, Preferences};
use proxyfilter_engine::EngineStatus;

/// Standard 1 px horizontal divider styled with the active theme border color.
pub(crate) fn horizontal_rule(cx: &App) -> Div {
    div().h(px(1.)).bg(cx.theme().border)
}

/// Standard rounded frosted card container used across all pages.
pub fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .relative()
        .overflow_hidden()
        .min_w_0()
        .p_3()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .gap_2p5()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(palette::card_top_sheen(cx)),
        )
}

/// The line below a table that holds what can be done with the ticked rows.
/// It is only drawn while there are any.
pub(crate) fn selection_strip(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .px_3()
        .py_1p5()
        .rounded(CARD_RADIUS)
        .border_1()
        .border_color(theme.primary.opacity(0.30))
        .bg(palette::status_tint(theme.primary, theme.is_dark()))
}

/// Unified section header with title, muted subtitle, and optional right badge/action.
pub fn section_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    // In a narrow window the actions wrap under the title instead of
    // squeezing the title to one character per line.
    let mut row = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .flex_wrap()
        .child(
            v_flex()
                .flex_1()
                .min_w(px(240.))
                .gap_0p5()
                .child(
                    div()
                        .text_size(SECTION_TITLE)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(title.into()),
                )
                .child(hint(subtitle, cx)),
        );
    if let Some(el) = right {
        row = row.child(el);
    }
    row
}

/// The order of the built-in choices in the language menu.
const LANGUAGES: [Language; 15] = [
    Language::System,
    Language::Zh,
    Language::ZhTw,
    Language::En,
    Language::Es,
    Language::De,
    Language::Ja,
    Language::Ko,
    Language::Fr,
    Language::Ru,
    Language::Tr,
    Language::PtBr,
    Language::He,
    Language::Uk,
    Language::Ar,
];

fn language_label(choice: Language) -> &'static str {
    let locale = match choice {
        Language::System => return settings_tr::follow_system(),
        Language::En => i18n::Locale::En,
        Language::Zh => i18n::Locale::Zh,
        Language::ZhTw => i18n::Locale::ZhTw,
        Language::Ja => i18n::Locale::Ja,
        Language::Es => i18n::Locale::Es,
        Language::De => i18n::Locale::De,
        Language::Ko => i18n::Locale::Ko,
        Language::Fr => i18n::Locale::Fr,
        Language::Ru => i18n::Locale::Ru,
        Language::Tr => i18n::Locale::Tr,
        Language::PtBr => i18n::Locale::PtBr,
        Language::He => i18n::Locale::He,
        Language::Uk => i18n::Locale::Uk,
        Language::Ar => i18n::Locale::Ar,
    };
    settings_tr::language_name(locale)
}

/// Shared language selector used by both Welcome onboarding and Settings.
/// Built-in options stay uniform alongside any external JSON packs in `locales/`.
pub fn language_picker(
    id: &'static str,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    let selected = app.core.preferences().language;
    let custom_active = app.custom_locale.clone();
    let custom_packs = i18n::custom_packs();

    let current_label: SharedString = if let Some(tag) = &custom_active {
        custom_packs
            .iter()
            .find(|p| p.tag == *tag)
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| settings_tr::language_pack_custom(tag))
            .into()
    } else {
        language_label(selected).into()
    };

    let entity = cx.entity().downgrade();
    control::picker(id)
        .icon(IconName::Globe)
        .text_label(current_label)
        .picker_menu(move |menu, window, _| {
            // Fifteen names are taller than a small window, so the list scrolls.
            let room = window.viewport_size().height - px(96.);
            let mut menu = menu.scrollable(true).max_h(room);
            let builtins = LANGUAGES.map(|choice| (choice, language_label(choice)));
            for (choice, label) in builtins {
                let checked = custom_active.is_none() && selected == choice;
                let handle = entity.clone();
                menu = menu.item(control::menu_item(label).checked(checked).on_click(
                    move |_, window, cx| {
                        let _ = handle.update(cx, |this, cx| {
                            this.save_preferences(
                                Preferences {
                                    language: choice,
                                    ..this.core.preferences()
                                },
                                window,
                                cx,
                            );
                        });
                    },
                ));
            }
            if !custom_packs.is_empty() {
                menu = menu.item(PopupMenuItem::separator());
                for pack in &custom_packs {
                    let checked = custom_active.as_deref() == Some(pack.tag.as_str());
                    let tag = pack.tag.clone();
                    let label = if pack.display_name == pack.tag {
                        settings_tr::language_pack_custom(&pack.tag)
                    } else {
                        format!("{} ({})", pack.display_name, pack.tag)
                    };
                    let handle = entity.clone();
                    menu = menu.item(control::menu_item(label).checked(checked).on_click(
                        move |_, window, cx| {
                            let _ = handle.update(cx, |this, cx| {
                                this.save_custom_locale(&tag, window, cx);
                            });
                        },
                    ));
                }
            }
            menu
        })
}

/// Separate columns inside a single panel without nesting bordered surfaces.
pub fn vertical_rule(cx: &App) -> Div {
    div().w(px(1.)).flex_shrink_0().bg(cx.theme().border)
}

/// Argus-style setting row with a leading 18 px icon beside the label and description.
pub fn setting_icon_row(
    icon: impl IconNamed,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_x_5()
        .gap_y_2()
        .py_1()
        .child(
            h_flex()
                .flex_1()
                .min_w(px(230.))
                .items_start()
                .gap_3()
                .child(
                    div().pt(px(2.)).flex_shrink_0().child(
                        Icon::new(icon)
                            .with_size(px(16.))
                            .text_color(theme.foreground),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(title.into()),
                        )
                        .child(hint(detail, cx)),
                ),
        )
        .child(div().flex_shrink_0().max_w_full().child(control))
}

/// Unified toggle setting row with title, explanation, and controlled `Switch`.
pub fn setting_switch_row<F>(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    checked: bool,
    on_change: F,
    cx: &App,
) -> Div
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    let theme = cx.theme();
    let title: SharedString = title.into();
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(prose(subtitle)),
                ),
        )
        .child(
            Switch::new(id)
                .accessibility_label(title)
                .checked(checked)
                .on_change(on_change),
        )
}

/// Toggle setting row with a leading 18 px icon matching Argus settings cards.
pub fn setting_icon_switch_row<F>(
    id: impl Into<ElementId>,
    icon: impl IconNamed,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    checked: bool,
    on_change: F,
    cx: &App,
) -> Div
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    setting_icon_row(
        icon,
        title.clone(),
        subtitle,
        Switch::new(id)
            .accessibility_label(title)
            .checked(checked)
            .on_change(on_change),
        cx,
    )
}

fn status_tag(text: &'static str, accent: Hsla, cx: &App) -> Div {
    semantic_badge(text, accent, cx)
}

/// Honest runtime status pill for the active engine.
pub fn engine_status_tag(status: EngineStatus, cx: &App) -> Div {
    let theme = cx.theme();
    let (label, accent) = match status {
        EngineStatus::Running => (tr::running(), theme.success),
        EngineStatus::StubReady => (tr::unavailable(), theme.warning),
        EngineStatus::Degraded => (tr::degraded(), theme.danger),
        EngineStatus::Stopped => (tr::stopped(), theme.muted_foreground),
    };
    status_tag(label, accent, cx)
}

/// Monospace-style recessed preview / log container with smooth scrolling.
pub fn mono_box(lines: Vec<String>, empty_hint: &str, cx: &App) -> impl IntoElement {
    use gpui_kit::component::scroll::ScrollableElement;
    let theme = cx.theme();
    let mut box_div = v_flex()
        .id("mono-box-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .p_3()
        .rounded(ROW_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .gap_0p5()
        .overflow_y_scrollbar();
    if lines.is_empty() {
        box_div = box_div.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(empty_hint.to_string()),
        );
    } else {
        box_div = box_div.children(lines.into_iter().map(|line| {
            div()
                .text_size(CAPTION)
                .text_color(theme.foreground)
                .child(line)
        }));
    }
    box_div
}

/// A labelled segmented choice row. Every page uses this so the control,
/// height, radius and selected state stay identical.
pub fn choice_group<T, L>(
    id: &'static str,
    label: Option<SharedString>,
    options: &[(T, L)],
    selected: T,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Copy + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    let mut column = v_flex().min_w_0().gap_1();
    if let Some(label) = label {
        column = column.child(div().text_size(CAPTION).font_semibold().child(label));
    }
    // Wrapping only engages when the control cannot fit, so wide windows render
    // exactly the single row as before while narrow ones fold instead of crush.
    column.child(segmented_wrap(id, options, selected, on_select, cx))
}

/// Quiet secondary text for empty states, descriptions and supporting values.
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(prose(text))
}
