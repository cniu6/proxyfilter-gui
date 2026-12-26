//! Argus-style "About" sub-tab inside Settings: brand hero card, dual quick-link
//! cards (Docs & GitHub repository), and grouped Project & Support actions.
use crate::i18n::{self, settings as tr};
use crate::problem::Problem;
use crate::system::{format_diagnostics, open_folder, open_url, DiagnosticReport};
use crate::ui::tokens::{BADGE_TEXT, PAGE_TITLE};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::{
    assets,
    components::{card, hint, horizontal_rule, setting_icon_row},
    palette,
    tokens::{BODY, CAPTION, SUBCARD_RADIUS},
    widgets::pill::semantic_badge,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, v_flex, Icon, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const REPO_URL: &str = "https://github.com/cniu6/proxyfilter-gui";
const REPO_DISPLAY: &str = "github.com/cniu6/proxyfilter-gui";
const DOCS_URL: &str = "https://github.com/cniu6/proxyfilter-gui#readme";
const RELEASES_URL: &str = "https://github.com/cniu6/proxyfilter-gui/releases";
const ISSUES_URL: &str = "https://github.com/cniu6/proxyfilter-gui/issues";
const DISCUSSIONS_URL: &str = "https://github.com/cniu6/proxyfilter-gui/discussions";
const GUIDE_URL: &str = "https://github.com/cniu6/proxyfilter-gui/blob/main/docs/INDEX.md";

const THIRD_PARTY: &[(&str, &str)] = &[
    ("gpui-kit", "Apache-2.0"),
    ("tokio", "MIT"),
    ("windows-sys", "MIT/Apache-2.0"),
    ("serde", "MIT/Apache-2.0"),
    ("toml", "MIT/Apache-2.0"),
    ("chrono", "MIT/Apache-2.0"),
    ("image", "MIT/Apache-2.0"),
    ("smoltcp", "0BSD"),
    ("tracing", "MIT"),
    ("reqwest", "MIT/Apache-2.0"),
    ("sha2", "MIT/Apache-2.0"),
    ("semver", "MIT/Apache-2.0"),
    ("tempfile", "MIT/Apache-2.0"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum AboutNotice {
    License,
    ThirdParty,
}

fn trigger_url(app: &mut ProxyFilterApp, url: &str, cx: &mut Context<ProxyFilterApp>) {
    if open_url(url).is_err() {
        app.problem(&Problem::new(tr::about_open_url_failed, "PF5303").into());
    }
    cx.notify();
}

fn sub_link(
    id: &'static str,
    icon: AssetIcon,
    label: &'static str,
    url: &'static str,
    cx: &mut Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let muted_fg = cx.theme().muted_foreground;
    let hover_bg = cx.theme().secondary_hover;
    let fg = cx.theme().foreground;
    h_flex()
        .id(id)
        .tab_index(0)
        .role(Role::Link)
        .aria_label(label)
        .focus_visible(|s| s.border_1().border_color(cx.theme().primary))
        .items_center()
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(CAPTION)
        .text_color(muted_fg)
        .hover(move |s| s.bg(hover_bg).text_color(fg))
        .on_click(cx.listener(move |this, _, _, cx| trigger_url(this, url, cx)))
        .child(Icon::new(icon).with_size(px(13.)))
        .child(label)
}

fn quick_link_card(
    id: &'static str,
    leading: AnyElement,
    title: &'static str,
    subtitle: &'static str,
    main_url: &'static str,
    links: Vec<Stateful<Div>>,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let hover_bg = cx.theme().secondary_hover;
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let top_row = h_flex()
        .id(id)
        .tab_index(0)
        .role(Role::Link)
        .aria_label(title)
        .focus_visible(|s| s.border_1().border_color(cx.theme().primary))
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .p_1p5()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(cx.listener(move |this, _, _, cx| trigger_url(this, main_url, cx)))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_3()
                .child(leading)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_semibold()
                                .text_color(fg)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(CAPTION)
                                .text_color(muted_fg)
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        )
        .child(
            Icon::new(AssetIcon::ArrowRight)
                .with_size(px(15.))
                .text_color(muted_fg),
        );

    card(cx)
        .flex_1()
        .min_w(px(260.))
        .gap_2p5()
        .child(top_row)
        .child(horizontal_rule(cx))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .children(links),
        )
}

fn build_diagnostics(app: &ProxyFilterApp) -> String {
    let cfg = app.core.config.read();
    let status = app.core.engine_status();
    let locale = app
        .custom_locale
        .as_deref()
        .unwrap_or_else(|| i18n::current().tag());
    let theme = format!("{:?}", app.theme);
    let backdrop = format!("{:?}", app.backdrop);
    let status_text = format!("{status:?}");
    let rss_mib =
        (app.snapshot.daemon_rss_kb > 0).then_some(app.snapshot.daemon_rss_kb as f64 / 1024.0);
    format_diagnostics(&DiagnosticReport {
        version: crate::VERSION,
        elevated: app.elevated,
        locale,
        theme: &theme,
        backdrop: &backdrop,
        ui_scale: app.ui_scale,
        engine_mode: cfg.active_engine.short_name(),
        engine_status: &status_text,
        rules_count: cfg.rules.len(),
        nodes_count: cfg.proxies.len(),
        groups_count: cfg.proxy_groups.len(),
        ports_count: cfg.proxy_ports.len(),
        active_ports: app.core.running_ports(),
        rss_mib,
        crash_log_count: app.crash_log_count,
    })
}

fn notice_panel(kind: AboutNotice, cx: &App) -> Div {
    let theme = cx.theme();
    let mut panel = v_flex()
        .w_full()
        .p_3()
        .rounded(SUBCARD_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .gap_2();

    match kind {
        AboutNotice::License => {
            panel = panel
                .child(
                    div()
                        .text_size(CAPTION)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(tr::about_license_title()),
                )
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(prose(tr::about_license_body())),
                );
        }
        AboutNotice::ThirdParty => {
            panel = panel.child(
                div()
                    .text_size(CAPTION)
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child(tr::about_third_party_title()),
            );
            let chips = THIRD_PARTY.iter().map(|(name, license)| {
                let name = *name;
                let license = *license;
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .min_w(px(190.))
                    .max_w_full()
                    .flex_1()
                    .child(
                        div()
                            .text_size(CAPTION)
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(BADGE_TEXT)
                            .text_color(theme.muted_foreground)
                            .child(license),
                    )
            });
            panel = panel.child(h_flex().flex_wrap().gap_2().children(chips));
        }
    }
    panel
}

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let primary = cx.theme().primary;
    let fg = cx.theme().foreground;
    let border = cx.theme().border;
    let track = palette::track(cx);
    // The service-install hint only means something on Windows, where the SCM
    // background service exists.
    let privilege = if app.elevated {
        tr::privilege_admin()
    } else if crate::core::os_is("windows") {
        tr::privilege_standard()
    } else {
        tr::privilege_standard_user()
    };

    let version_pill = semantic_badge(
        format!("v{} · {}", crate::VERSION, tr::about_edition()),
        primary,
        cx,
    );

    let hero = card(cx).p_3().child(
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(240.))
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .size(px(60.))
                            .flex_shrink_0()
                            .rounded(px(14.))
                            .bg(track)
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(assets::LOGO_PNG_PATH)
                                    .size(px(44.))
                                    .rounded(px(10.))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(PAGE_TITLE)
                                            .font_semibold()
                                            .text_color(fg)
                                            .child("ProxyFilterGUI"),
                                    )
                                    .child(version_pill),
                            )
                            .child(
                                div()
                                    .text_size(BODY)
                                    .text_color(fg)
                                    .child(prose(tr::about_tagline())),
                            )
                            .child(hint(format!("{privilege} · {}", tr::about_copyright()), cx)),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .max_w_full()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("about-changelog")
                            .icon(AssetIcon::FileText)
                            .text_label(tr::about_changelog())
                            .on_click(cx.listener(|this, _, _, cx| {
                                trigger_url(this, RELEASES_URL, cx);
                            })),
                    )
                    .child(
                        Button::new("about-exit")
                            .icon(AssetIcon::Power)
                            .text_label(tr::about_exit())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.exit_application(window, cx);
                            })),
                    ),
            ),
    );

    let docs_links = vec![
        sub_link(
            "about-link-download",
            AssetIcon::Rocket,
            tr::about_link_download(),
            RELEASES_URL,
            cx,
        ),
        sub_link(
            "about-link-guide",
            AssetIcon::FileText,
            tr::about_link_guide(),
            GUIDE_URL,
            cx,
        ),
        sub_link(
            "about-link-changelog",
            AssetIcon::Activity,
            tr::about_changelog(),
            RELEASES_URL,
            cx,
        ),
    ];
    let docs_card = quick_link_card(
        "about-docs-card",
        div()
            .size(px(34.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(track)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_center()
            .child(
                img(assets::LOGO_PNG_PATH)
                    .size(px(24.))
                    .rounded(px(5.))
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
        tr::about_docs_title(),
        REPO_DISPLAY,
        DOCS_URL,
        docs_links,
        cx,
    );

    let github_links = vec![
        sub_link(
            "about-link-issues",
            AssetIcon::CircleAlert,
            tr::about_link_issues(),
            ISSUES_URL,
            cx,
        ),
        sub_link(
            "about-link-discussions",
            AssetIcon::Globe,
            tr::about_link_discussions(),
            DISCUSSIONS_URL,
            cx,
        ),
        sub_link(
            "about-link-releases",
            AssetIcon::Layers,
            tr::about_link_releases(),
            RELEASES_URL,
            cx,
        ),
    ];
    let github_card = quick_link_card(
        "about-github-card",
        div()
            .size(px(34.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(primary.opacity(0.14))
            .border_1()
            .border_color(primary.opacity(0.32))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(AssetIcon::GitBranch)
                    .with_size(px(18.))
                    .text_color(primary),
            )
            .into_any_element(),
        tr::about_github_title(),
        REPO_DISPLAY,
        REPO_URL,
        github_links,
        cx,
    );

    let diag_row = setting_icon_row(
        AssetIcon::SquareTerminal,
        tr::about_diag_title(),
        tr::about_diag_summary(),
        Button::new("about-copy-diagnostics")
            .icon(AssetIcon::Copy)
            .text_label(tr::about_diag_copy())
            .on_click(cx.listener(|this, _, _, cx| {
                let text = build_diagnostics(this);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.message(tr::about_diag_copied());
                cx.notify();
            })),
        cx,
    );

    let welcome_row = setting_icon_row(
        AssetIcon::Rocket,
        tr::welcome_guide(),
        tr::welcome_guide_summary(),
        Button::new("about-show-welcome")
            .text_label(tr::show_welcome())
            .on_click(cx.listener(|this, _, _, cx| {
                this.onboarded = false;
                cx.notify();
            })),
        cx,
    );

    let license_open = app.about_notice == Some(AboutNotice::License);
    let license_row = setting_icon_row(
        AssetIcon::ShieldCheck,
        tr::about_license_title(),
        tr::about_license_summary(),
        Button::new("about-toggle-license")
            .text_label(if license_open {
                tr::about_hide_notice()
            } else {
                tr::about_view_license()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.about_notice = if this.about_notice == Some(AboutNotice::License) {
                    None
                } else {
                    Some(AboutNotice::License)
                };
                cx.notify();
            })),
        cx,
    );

    let third_party_open = app.about_notice == Some(AboutNotice::ThirdParty);
    let third_party_row = setting_icon_row(
        AssetIcon::Layers,
        tr::about_third_party_title(),
        tr::about_third_party_summary(),
        Button::new("about-toggle-third-party")
            .text_label(if third_party_open {
                tr::about_hide_notice()
            } else {
                tr::about_view_third_party()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.about_notice = if this.about_notice == Some(AboutNotice::ThirdParty) {
                    None
                } else {
                    Some(AboutNotice::ThirdParty)
                };
                cx.notify();
            })),
        cx,
    );

    let folder_row = setting_icon_row(
        AssetIcon::FolderOpen,
        tr::about_data_logs_title(),
        format!(
            "{}\n{}",
            tr::about_data_logs_summary(),
            app.core.data_dir.display()
        ),
        Button::new("about-open-data-folder")
            .icon(AssetIcon::FolderOpen)
            .text_label(tr::open_folder())
            .on_click(cx.listener(|this, _, _, cx| {
                if open_folder(&this.core.data_dir).is_err() {
                    this.problem(&Problem::new(tr::open_folder_failed, "PF5302").into());
                }
                cx.notify();
            })),
        cx,
    );

    let support_card = card(cx)
        .gap_2()
        .child(diag_row)
        .child(horizontal_rule(cx))
        .child(welcome_row)
        .child(horizontal_rule(cx))
        .child(license_row)
        .when(license_open, |c| {
            c.child(notice_panel(AboutNotice::License, cx))
        })
        .child(horizontal_rule(cx))
        .child(third_party_row)
        .when(third_party_open, |c| {
            c.child(notice_panel(AboutNotice::ThirdParty, cx))
        })
        .child(horizontal_rule(cx))
        .child(folder_row);

    let support_section = v_flex()
        .gap_2()
        .child(
            div()
                .px_1()
                .text_size(BODY)
                .font_semibold()
                .text_color(fg)
                .child(tr::about_project_support()),
        )
        .child(support_card);

    v_flex()
        .w_full()
        .max_w(px(1440.))
        .gap_4()
        .child(hero)
        .child(crate::ui::updates::panel(app, cx))
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_3()
                .child(docs_card)
                .child(github_card),
        )
        .child(support_section)
}
