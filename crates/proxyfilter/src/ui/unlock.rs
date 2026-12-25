//! Frameless unlock gate shown at desktop startup when `config.toml` is encrypted
//! and no `PROXYFILTER_PASSPHRASE_FILE` environment variable was supplied.
use super::shell::frame::{self, Captions, Chrome, TitleDrag};
use super::widgets::control::{input, ControlExt};
use super::{assets, palette, prefs, tokens, typography};
use crate::core::UnifiedCore;
use crate::i18n::encryption as tr;
use crate::problem::Problem;
use crate::ui::widgets::prose::prose;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Disableable, GlobalState, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

type OnUnlocked = Box<dyn Fn(Arc<UnifiedCore>, &mut Window, &mut App) + 'static>;

/// Passphrase unlock screen displayed before `UnifiedCore` opens the main window.
pub(crate) struct UnlockView {
    data_dir: PathBuf,
    prefs: prefs::UiPrefs,
    passphrase: Entity<InputState>,
    _sub: Subscription,
    revealed: bool,
    busy: bool,
    error: Option<(Problem, Option<String>)>,
    title_drag: bool,
    on_unlocked: OnUnlocked,
}

impl UnlockView {
    pub(crate) fn new(
        data_dir: PathBuf,
        prefs: prefs::UiPrefs,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_unlocked: impl Fn(Arc<UnifiedCore>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let passphrase = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::unlock_passphrase_placeholder())
                .masked(true)
        });
        let sub = cx.subscribe_in(
            &passphrase,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change if !this.busy && this.error.is_some() => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        passphrase.update(cx, |state, cx| state.focus(window, cx));
        Self {
            data_dir,
            prefs,
            passphrase,
            _sub: sub,
            revealed: false,
            busy: false,
            error: None,
            title_drag: false,
            on_unlocked: Box::new(on_unlocked),
        }
    }

    fn toggle_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = !self.revealed;
        let masked = !self.revealed;
        self.passphrase.update(cx, |state, cx| {
            state.set_masked(masked, window, cx);
        });
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pw = Zeroizing::new(self.passphrase.read(cx).value().to_string());
        if pw.is_empty() {
            self.error = Some((Problem::new(tr::empty_error, "PF1045"), None));
            self.passphrase
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        if pw.len() > proxyfilter_core::MAX_PASSPHRASE_BYTES {
            self.error = Some((Problem::new(tr::too_long_error, "PF1045"), None));
            self.passphrase
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        let data_dir = self.data_dir.clone();
        let task = cx.background_executor().spawn(async move {
            let result = UnifiedCore::boot_desktop_with_passphrase(data_dir, Some(pw.as_str()));
            drop(pw);
            result
        });
        cx.spawn_in(window, async move |weak, cx| {
            let outcome = task.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                match outcome {
                    // Stays busy: the main window opens on a later turn and
                    // then closes this one, so a second Enter must not unlock.
                    Ok(core) => {
                        this.passphrase.update(cx, |state, cx| {
                            state.set_value("", window, cx);
                        });
                        (this.on_unlocked)(core, window, cx);
                    }
                    Err(err) => {
                        this.busy = false;
                        // Clear and re-focus before storing the new error so a synchronous
                        // InputEvent::Change emitted by set_value("") cannot wipe it.
                        this.passphrase.update(cx, |state, cx| {
                            state.set_value("", window, cx);
                            state.focus(window, cx);
                        });
                        let problem = Problem::from_error(&err);
                        this.error = Some((problem, None));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chrome = Chrome::for_window(window);
        if !chrome.owns_title_row() {
            return None;
        }
        let theme = cx.theme();
        let hover_plain = theme.secondary_hover;
        let active_plain = theme.secondary_active;
        let fg = theme.foreground;
        let mac = chrome == Chrome::Overlay;

        let brand = h_flex()
            .flex_shrink_0()
            .h_full()
            .pl(if mac {
                tokens::TRAFFIC_LIGHT_INSET
            } else {
                px(12.)
            })
            .pr_3()
            .gap_2()
            .items_center()
            .child(
                img(assets::LOGO_PNG_PATH)
                    .size(px(20.))
                    .rounded(px(5.))
                    .object_fit(ObjectFit::Contain)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .font_semibold()
                    .text_color(fg)
                    .child("ProxyFilterGUI"),
            );

        let native_btn =
            move |id: &'static str, area: WindowControlArea, icon: IconName, close: bool| {
                let (hover_bg, press_bg, hover_fg) = if close {
                    (theme.danger, theme.danger_active, theme.danger_foreground)
                } else {
                    (hover_plain, active_plain, fg)
                };
                let button = div()
                    .id(id)
                    .w(tokens::CAPTION_WIDTH)
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(fg)
                    .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                    .active(move |s| s.bg(press_bg).text_color(hover_fg))
                    .child(Icon::new(icon).small());
                frame::caption_action(button, area, false)
            };

        let captions = Captions::for_window(window);
        let controls = h_flex().h_full().flex_shrink_0().items_start().child(
            h_flex()
                .h(tokens::CAPTION_HEIGHT)
                .when(captions.min, |row| {
                    row.child(native_btn(
                        "unlock-caption-min",
                        WindowControlArea::Min,
                        IconName::WindowMinimize,
                        false,
                    ))
                })
                .when(captions.close, |row| {
                    row.child(native_btn(
                        "unlock-caption-close",
                        WindowControlArea::Close,
                        IconName::WindowClose,
                        true,
                    ))
                }),
        );

        // Keep the drag hitbox separate from `controls` so `Drag` never shadows
        // child `Min`/`Close` hitboxes in forward paint order on Windows.
        let drag = frame::drag_row(
            h_flex()
                .id("unlock-window-titlebar-drag")
                .flex_1()
                .h_full()
                .min_w_0()
                .items_center()
                .child(brand)
                .child(div().flex_1().h_full()),
            chrome,
            cx,
        );

        Some(
            h_flex()
                .id("unlock-window-titlebar")
                .w_full()
                .h(tokens::SMALL_TITLEBAR_HEIGHT)
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    GlobalState::suppress_text_selection(cx)
                })
                .child(drag)
                .child(controls),
        )
    }
}

impl TitleDrag for UnlockView {
    fn title_drag(&mut self) -> &mut bool {
        &mut self.title_drag
    }
}

impl Render for UnlockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let _ = &self.prefs;

        let header = h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .child(
                h_flex()
                    .size(px(40.))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded(tokens::ROW_RADIUS)
                    .bg(palette::status_tint(theme.primary, dark))
                    .border_1()
                    .border_color(theme.primary.opacity(0.32))
                    .child(
                        Icon::new(AssetIcon::ShieldCheck)
                            .with_size(px(20.))
                            .text_color(theme.primary),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(tr::unlock_title()),
                    )
                    .child(
                        div()
                            .text_size(tokens::BODY)
                            .text_color(theme.muted_foreground)
                            .child(prose(tr::unlock_subtitle())),
                    ),
            );

        let reveal_label = if self.revealed {
            tr::unlock_hide()
        } else {
            tr::unlock_show()
        };

        let form = v_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr::unlock_passphrase_label()),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input(&self.passphrase, tr::unlock_passphrase_label())),
                    )
                    .child(
                        Button::new("unlock-toggle-reveal")
                            .text_label(reveal_label)
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_reveal(window, cx);
                            })),
                    ),
            );

        let error_banner = self.error.as_ref().map(|(problem, _)| {
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(tokens::ROW_RADIUS)
                .bg(palette::status_tint(theme.danger, dark))
                .border_1()
                .border_color(theme.danger.opacity(0.32))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(tokens::CAPTION)
                        .text_color(theme.danger)
                        .child(problem.to_string()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(tokens::CAPTION)
                        .font_semibold()
                        .text_color(theme.danger)
                        .child(problem.code()),
                )
        });

        let note = h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(tokens::ROW_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div().flex_shrink_0().pt_0p5().child(
                    Icon::new(AssetIcon::Shield)
                        .with_size(px(15.))
                        .text_color(theme.muted_foreground),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(prose(tr::unlock_safety_note())),
            );

        let footer = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                Button::new("unlock-open-dir")
                    .icon(AssetIcon::FolderOpen)
                    .text_label(tr::unlock_open_dir())
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if crate::system::open_folder(&this.data_dir).is_err() {
                            this.error =
                                Some((Problem::new(tr::unlock_open_dir_failed, "PF0001"), None));
                            cx.notify();
                        }
                    })),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("unlock-quit")
                            .text_label(tr::unlock_close())
                            .disabled(self.busy)
                            .on_click(|_, window, _| {
                                window.remove_window();
                            }),
                    )
                    .child(
                        Button::new("unlock-submit")
                            .primary()
                            .text_label(if self.busy {
                                tr::unlock_unlocking()
                            } else {
                                tr::unlock_button()
                            })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(window, cx);
                            })),
                    ),
            );

        let card = v_flex()
            .w_full()
            .min_w_0()
            .max_w(px(520.))
            .rounded(tokens::CARD_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .p_6()
            .gap_4()
            .child(header)
            .child(form)
            .children(error_banner)
            .child(note)
            .child(footer);

        v_flex()
            .id("unlock-root")
            .role(Role::Dialog)
            .aria_label(tr::unlock_title())
            .aria_description(tr::unlock_subtitle())
            .size_full()
            .overflow_hidden()
            .font(typography::font())
            .text_size(tokens::BODY)
            .bg(palette::window_base(cx))
            .text_color(theme.foreground)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" && !this.busy {
                    window.remove_window();
                }
            }))
            .children(self.titlebar(window, cx))
            .child(
                v_flex()
                    .id("unlock-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .child(card),
                    ),
            )
    }
}
