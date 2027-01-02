//! 「小工具 → Wi-Fi」页面：仅对「本机已保存的网络」做可选自动重连。
//!
//! 自动开启后每秒 tick 在任何页面、托盘或最小化状态都继续查询与重连；关闭时
//! 仅手动刷新或首次进入页面做一次只读查询。首次加载（含读 wifi.toml）在后台
//! 任务完成，回填后才启动调度，绝不在渲染线程查网或写盘。查询与连接都在后台
//! 线程，有超时、输出上限和单飞去重。本模块只显示快照与提交命令，不读写系统
//! 配置、不处理密码、不连接陌生网络。渲染与行组件拆分到子模块，保持文件精简。

mod render;
mod rows;

use crate::core::net_check::DEFAULT_CHECK_TARGET;
use crate::core::wifi::SaveError;
#[cfg(target_arch = "wasm32")]
use crate::core::wifi::WifiController;
#[cfg(not(target_arch = "wasm32"))]
use crate::gui_bridge::client_wifi::UiWifiController as WifiController;
use crate::i18n::wifi as tr;
use crate::ui::fields::Field;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
#[cfg(target_arch = "wasm32")]
use std::path::PathBuf;

/// 设置写入成功后才显示已保存。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SaveNotice {
    Saved,
    Failed,
}

/// 视图持有的窗口本地状态。控制器在首次 tick 时通过后台任务构造（只读磁盘、
/// 不查网），回填后开始调度。切语言只重建文案，不影响查询与已保存偏好。
pub(in crate::ui) struct State {
    controller: Option<WifiController>,
    loading: bool,
    notice: Option<SaveNotice>,
    interval: Field,
    check_target: Field,
    target_synced: bool,
    saving: bool,
}

impl State {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        Self {
            controller: None,
            loading: false,
            notice: None,
            interval: Field::new_uint("", tr::custom_interval, 6, window, cx),
            check_target: Field::new_no_space(
                DEFAULT_CHECK_TARGET,
                tr::check_target_placeholder,
                window,
                cx,
            ),
            target_synced: false,
            saving: false,
        }
    }

    /// 取得控制器引用用于提交命令。后台加载完成前返回 `None`，按钮此时应禁用。
    pub(in crate::ui) fn controller_ref(&self) -> Option<&WifiController> {
        self.controller.as_ref()
    }

    /// 当前保存反馈。
    pub(in crate::ui) fn notice(&self) -> Option<SaveNotice> {
        self.notice
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.interval.refresh(window, cx);
        self.check_target.refresh(window, cx);
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(controller) = &self.controller {
            controller.invalidate();
        }
    }
}

impl ProxyFilterApp {
    /// One outstanding save keeps adapter priorities and interval changes ordered.
    fn save_wifi(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&WifiController) -> Result<(), SaveError> + Send + 'static,
    ) {
        if self.wifi.saving || self.exiting {
            return;
        }
        let Some(controller) = self.wifi.controller.clone() else {
            return;
        };
        self.wifi.saving = true;
        self.wifi.notice = None;
        let job = cx
            .background_executor()
            .spawn(async move { change(&controller) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |app, cx| {
                app.wifi.saving = false;
                app.wifi.notice = Some(if result.is_ok() {
                    SaveNotice::Saved
                } else {
                    SaveNotice::Failed
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 由应用级定时器每秒调用（含托盘、无窗口时）。不按页面可见性裁剪：自动重连开启后
    /// 在其它页、最小化或托盘都继续工作；关闭时控制器只在首次进入时查一次。
    /// 首次调用安排后台任务加载偏好，回填后启动调度，渲染线程不读盘不查网。
    pub(in crate::ui) fn tick_wifi(&mut self, cx: &mut Context<Self>) {
        if self.exiting || self.wifi.saving {
            return;
        }
        if self.wifi.controller.is_none() {
            // In the web console over a desktop host, avoid fetching Wi-Fi state
            // until the user actually visits the Wi-Fi tab.
            #[cfg(target_arch = "wasm32")]
            if crate::core::host().has_desktop_window
                && !(self.active_tab == crate::ui::NavTab::Tools
                    && self.tool_tab == crate::ui::ToolTab::Wifi)
            {
                return;
            }
            if self.wifi.loading {
                return;
            }
            self.wifi.loading = true;
            #[cfg(target_arch = "wasm32")]
            let load = {
                let data_dir: PathBuf = self.core.data_dir.clone();
                let loop_guard = self.core.loop_guard.clone();
                cx.background_executor()
                    .spawn(async move { WifiController::new(&data_dir, loop_guard) })
            };
            #[cfg(not(target_arch = "wasm32"))]
            let load = {
                let core = std::sync::Arc::clone(&self.core);
                cx.background_executor()
                    .spawn(async move { core.create_wifi_controller() })
            };
            cx.spawn(async move |this, cx| {
                let controller = load.await;
                let _ = this.update(cx, |app, cx| {
                    if app.exiting {
                        return;
                    }
                    app.wifi.controller = Some(controller);
                    app.wifi.loading = false;
                    app.wifi.target_synced = false;
                    // Loaded state may enable auto-reconnect: start scheduling
                    // immediately without waiting for the next tick.
                    app.wifi.controller.as_ref().expect("just set").tick();
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !self.wifi.target_synced {
            if let Some(win) = cx.windows().first().copied() {
                let target = self
                    .wifi
                    .controller
                    .as_ref()
                    .expect("checked above")
                    .config()
                    .check_target;
                let field = self.wifi.check_target.entity();
                cx.spawn(async move |weak, cx| {
                    let applied = win
                        .update(cx, |_, window, cx| {
                            field.update(cx, |state, cx| {
                                let composing = state.marked_text_range(window, cx).is_some();
                                if should_sync_initial_target(state.value().as_ref(), composing) {
                                    state.set_value(target, window, cx);
                                }
                                !composing
                            })
                        })
                        .ok();
                    if applied == Some(true) {
                        let _ = weak.update(cx, |app, _| {
                            app.wifi.target_synced = true;
                        });
                    }
                })
                .detach();
            }
        }
        self.wifi.controller.as_ref().expect("checked above").tick();
    }
}

/// 页面渲染入口。`take_first_entry` 触发禁用状态下的一次只读快照。
pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    if let Some(controller) = app.wifi.controller_ref() {
        controller.take_first_entry();
    }
    render::page(app, cx)
}

fn should_sync_initial_target(current: &str, has_ime_mark: bool) -> bool {
    !has_ime_mark && current.trim() == DEFAULT_CHECK_TARGET
}

#[cfg(test)]
mod tests {
    use super::{should_sync_initial_target, DEFAULT_CHECK_TARGET};

    #[test]
    fn repro_initial_target_sync_does_not_overwrite_user_edited_target() {
        assert!(should_sync_initial_target(DEFAULT_CHECK_TARGET, false));
        assert!(!should_sync_initial_target("10.0.0.1:443", false));
        assert!(!should_sync_initial_target(DEFAULT_CHECK_TARGET, true));
    }
}
