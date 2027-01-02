//! Window-local draft, persistence, and test-run state for Startup scripts.
use crate::core::startup_scripts::{
    self, clamp_script, new_script_id, validate_script, ScriptRunResult, ScriptShell,
    StartupScript, StartupScriptsConfig, DEFAULT_TIMEOUT_SECS, MAX_DELAY_SECS, MAX_SCRIPTS,
    MAX_SCRIPT_CONTENT_BYTES, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
};
use crate::i18n::startup_scripts as tr;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::EditorState;
use gpui_kit::*;

pub(super) struct Draft {
    pub editing_id: Option<String>,
    pub shell: ScriptShell,
    pub enabled: bool,
    pub name: Field,
    pub working_dir: Field,
    pub delay: Field,
    pub timeout: Field,
    pub editor: Entity<EditorState>,
    pub error: Option<String>,
}

impl Draft {
    fn from_script(
        editing_id: Option<String>,
        script: &StartupScript,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) -> Self {
        let content = script.content.clone();
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).language("bash");
            state.set_value(content, window, cx);
            state
        });
        Self {
            editing_id,
            shell: script.shell,
            enabled: script.enabled,
            name: Field::new(script.name.clone(), tr::field_name_placeholder, window, cx),
            working_dir: Field::new(
                script.working_dir.clone().unwrap_or_default(),
                tr::field_working_dir_placeholder,
                window,
                cx,
            ),
            delay: Field::new_uint(
                script.delay_secs.to_string(),
                tr::field_delay_placeholder,
                5,
                window,
                cx,
            ),
            timeout: Field::new_uint(
                script.timeout_secs.to_string(),
                tr::field_timeout_placeholder,
                5,
                window,
                cx,
            ),
            editor,
            error: None,
        }
    }

    pub(super) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.working_dir.refresh(window, cx);
        self.delay.refresh(window, cx);
        self.timeout.refresh(window, cx);
    }

    fn build_script(&self, existing: &[StartupScript], cx: &App) -> Result<StartupScript, String> {
        let name = self.name.text(cx);
        if name.is_empty() {
            return Err(tr::err_name_required().to_owned());
        }
        let delay_raw = self.delay.text(cx);
        let delay_secs = if delay_raw.is_empty() {
            0u16
        } else {
            delay_raw
                .parse::<u16>()
                .ok()
                .filter(|v| *v <= MAX_DELAY_SECS)
                .ok_or_else(|| tr::err_delay_range().to_owned())?
        };
        let timeout_raw = self.timeout.text(cx);
        let timeout_secs = if timeout_raw.is_empty() {
            DEFAULT_TIMEOUT_SECS
        } else {
            timeout_raw
                .parse::<u16>()
                .ok()
                .filter(|v| (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(v))
                .ok_or_else(|| tr::err_timeout_range().to_owned())?
        };
        let content = self.editor.read(cx).value().to_string();
        if content.len() > MAX_SCRIPT_CONTENT_BYTES {
            return Err(tr::err_content_too_large().to_owned());
        }
        let working_dir_raw = self.working_dir.text(cx);
        let working_dir = if working_dir_raw.is_empty() {
            None
        } else {
            Some(working_dir_raw)
        };
        let id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| new_script_id(existing));
        let mut script = StartupScript {
            id,
            name,
            enabled: self.enabled,
            shell: self.shell,
            content,
            working_dir,
            delay_secs,
            timeout_secs,
        };
        clamp_script(&mut script);
        validate_script(&script).map_err(|err| err.to_string())?;
        Ok(script)
    }
}

pub(super) struct TestRun {
    pub script_id: String,
    pub script_name: String,
    pub running: bool,
    pub result: Option<ScriptRunResult>,
    epoch: u64,
}

pub(in crate::ui) struct State {
    pub(super) config: StartupScriptsConfig,
    pub(super) draft: Option<Draft>,
    pub(super) test_run: Option<TestRun>,
    pub(super) saving: bool,
    pub(super) loading: bool,
    pub(super) boot_enabled: bool,
    pub(super) boot_pending_changes: bool,
    pub(super) load_error: Option<String>,
    test_epoch: u64,
    load_epoch: u64,
}

impl State {
    pub(in crate::ui) fn new() -> Self {
        Self {
            config: StartupScriptsConfig::default(),
            draft: None,
            test_run: None,
            saving: false,
            loading: false,
            boot_enabled: false,
            boot_pending_changes: false,
            load_error: None,
            test_epoch: 0,
            load_epoch: 0,
        }
    }

    pub(in crate::ui) fn script_name(&self, id: &str) -> Option<String> {
        self.config
            .items
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.name.clone())
            .filter(|n| !n.is_empty())
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        if let Some(draft) = &self.draft {
            draft.refresh(window, cx);
        }
    }

    pub(super) fn last_result_for(&self, script_id: &str) -> Option<ScriptRunResult> {
        if let Some(run) = &self.test_run {
            if run.script_id == script_id {
                if let Some(res) = &run.result {
                    return Some(res.clone());
                }
            }
        }
        startup_scripts::last_results()
            .into_iter()
            .find(|r| r.script_id == script_id)
    }

    pub(super) fn is_running_script(&self, script_id: &str) -> bool {
        self.test_run
            .as_ref()
            .is_some_and(|r| r.running && r.script_id == script_id)
    }

    pub(in crate::ui) fn has_draft(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn any_test_running(&self) -> bool {
        self.test_run.as_ref().is_some_and(|r| r.running)
    }
}

impl ProxyFilterApp {
    pub(in crate::ui) fn refresh_startup_scripts_async(
        &mut self,
        toast_on_error: bool,
        cx: &mut Context<Self>,
    ) {
        if self.startup_scripts.saving {
            return;
        }
        self.startup_scripts.loading = true;
        self.startup_scripts.load_epoch = self.startup_scripts.load_epoch.wrapping_add(1).max(1);
        let epoch = self.startup_scripts.load_epoch;
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let loaded = startup_scripts::load_config_async()
                    .await
                    .map_err(|err| err.to_string());
                let boot_on = crate::service::is_boot_service_enabled_async().await;
                let pending = if boot_on {
                    crate::service::pending_changes_async().await
                } else {
                    false
                };
                let _ = weak.update(cx, |app, cx| {
                    if app.startup_scripts.load_epoch == epoch {
                        app.startup_scripts.loading = false;
                    }
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    if !app.startup_scripts.saving && app.startup_scripts.load_epoch == epoch {
                        match loaded {
                            Ok(cfg) => {
                                app.startup_scripts.config = cfg;
                                app.startup_scripts.load_error = None;
                            }
                            Err(err) => {
                                app.startup_scripts.load_error = Some(err.clone());
                                if toast_on_error {
                                    app.error(err);
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = self.core.data_dir.clone();
            let core = std::sync::Arc::clone(&self.core);
            let task = cx.background_executor().spawn(async move {
                let loaded = core.scripts_load().map_err(|err| err.to_string());
                let results = core.scripts_results();
                let boot_on = crate::service::is_boot_service_enabled();
                let pending = boot_on && crate::service::pending_changes(&dir);
                (loaded, results, boot_on, pending)
            });
            cx.spawn(async move |weak, cx| {
                let (loaded, results, boot_on, pending) = task.await;
                for result in results {
                    startup_scripts::record_result(result);
                }
                let _ = weak.update(cx, |app, cx| {
                    if app.startup_scripts.load_epoch == epoch {
                        app.startup_scripts.loading = false;
                    }
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    if !app.startup_scripts.saving && app.startup_scripts.load_epoch == epoch {
                        match loaded {
                            Ok(cfg) => {
                                app.startup_scripts.config = cfg;
                                app.startup_scripts.load_error = None;
                            }
                            Err(err) => {
                                app.startup_scripts.load_error = Some(err.clone());
                                if toast_on_error {
                                    app.error(err);
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(in crate::ui) fn refresh_startup_boot_status(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let boot_on = crate::service::is_boot_service_enabled_async().await;
                let pending = if boot_on {
                    crate::service::pending_changes_async().await
                } else {
                    false
                };
                let _ = weak.update(cx, |app, cx| {
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = self.core.data_dir.clone();
            let task = cx.background_executor().spawn(async move {
                let boot_on = crate::service::is_boot_service_enabled();
                let pending = boot_on && crate::service::pending_changes(&dir);
                (boot_on, pending)
            });
            cx.spawn(async move |weak, cx| {
                let (boot_on, pending) = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn reload_startup_scripts(&mut self, cx: &mut Context<Self>) {
        self.refresh_startup_scripts_async(true, cx);
    }

    fn persist_startup_scripts(
        &mut self,
        next: StartupScriptsConfig,
        toast: Option<&'static str>,
        close_draft: bool,
        cx: &mut Context<Self>,
    ) {
        if self.startup_scripts.saving {
            return;
        }
        self.startup_scripts.saving = true;
        self.startup_scripts.load_epoch = self.startup_scripts.load_epoch.wrapping_add(1).max(1);
        let saved_cfg = next.clone();
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let outcome = startup_scripts::save_config_async(next).await;
                let boot_on = crate::service::is_boot_service_enabled_async().await;
                let pending = if boot_on {
                    crate::service::pending_changes_async().await
                } else {
                    false
                };
                let _ = weak.update(cx, |app, cx| {
                    app.startup_scripts.saving = false;
                    app.startup_scripts.loading = false;
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    match outcome {
                        Ok(()) => {
                            app.startup_scripts.config = saved_cfg;
                            app.startup_scripts.load_error = None;
                            if close_draft {
                                app.startup_scripts.draft = None;
                            }
                            if let Some(msg) = toast {
                                app.success(msg);
                            }
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            if let Some(draft) = &mut app.startup_scripts.draft {
                                draft.error = Some(msg.clone());
                            }
                            app.error(msg);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let data_dir = self.core.data_dir.clone();
            let core = std::sync::Arc::clone(&self.core);
            let task = cx.background_executor().spawn(async move {
                let res = core.scripts_save(&next);
                let boot_on = crate::service::is_boot_service_enabled();
                let pending = boot_on && crate::service::pending_changes(&data_dir);
                (res, boot_on, pending)
            });
            cx.spawn(async move |weak, cx| {
                let (outcome, boot_on, pending) = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.startup_scripts.saving = false;
                    app.startup_scripts.loading = false;
                    app.startup_scripts.boot_enabled = boot_on;
                    app.startup_scripts.boot_pending_changes = pending;
                    match outcome {
                        Ok(()) => {
                            app.startup_scripts.config = saved_cfg;
                            app.startup_scripts.load_error = None;
                            if close_draft {
                                app.startup_scripts.draft = None;
                            }
                            if let Some(msg) = toast {
                                app.success(msg);
                            }
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            if let Some(draft) = &mut app.startup_scripts.draft {
                                draft.error = Some(msg.clone());
                            }
                            app.error(msg);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn toggle_startup_scripts_master(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let mut next = self.startup_scripts.config.clone();
        next.enabled = enabled;
        self.persist_startup_scripts(next, Some(tr::saved()), false, cx);
    }

    pub(super) fn toggle_startup_script_item(
        &mut self,
        id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.startup_scripts.config.clone();
        let Some(item) = next.items.iter_mut().find(|s| s.id == id) else {
            return;
        };
        item.enabled = enabled;
        self.persist_startup_scripts(next, None, false, cx);
    }

    pub(super) fn reorder_startup_script(
        &mut self,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.startup_scripts.config.clone();
        if !reorder_script_items(&mut next.items, from, to) {
            return;
        }
        self.persist_startup_scripts(next, None, false, cx);
    }

    pub(in crate::ui) fn delete_startup_script(&mut self, id: String, cx: &mut Context<Self>) {
        let mut next = self.startup_scripts.config.clone();
        let before = next.items.len();
        next.items.retain(|s| s.id != id);
        if next.items.len() == before {
            return;
        }
        let close_draft = self
            .startup_scripts
            .draft
            .as_ref()
            .is_some_and(|d| d.editing_id.as_deref() == Some(id.as_str()));
        self.persist_startup_scripts(next, Some(tr::deleted()), close_draft, cx);
    }

    pub(super) fn open_new_startup_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.startup_scripts.config.items.len() >= MAX_SCRIPTS {
            self.warn(tr::err_limit_reached(MAX_SCRIPTS));
            cx.notify();
            return;
        }
        let draft_model = StartupScript::new_draft(String::new());
        let draft = Draft::from_script(None, &draft_model, window, cx);
        let focus = draft.name.entity().read(cx).focus_handle(cx);
        self.startup_scripts.draft = Some(draft);
        focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn open_edit_startup_script(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(script) = self
            .startup_scripts
            .config
            .items
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        let draft = Draft::from_script(Some(id), &script, window, cx);
        let focus = draft.name.entity().read(cx).focus_handle(cx);
        self.startup_scripts.draft = Some(draft);
        focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn set_startup_script_draft_shell(
        &mut self,
        shell: ScriptShell,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = &mut self.startup_scripts.draft {
            draft.shell = shell;
            cx.notify();
        }
    }

    pub(super) fn cancel_startup_script_draft(&mut self, cx: &mut Context<Self>) {
        self.startup_scripts.draft = None;
        cx.notify();
    }

    pub(super) fn save_startup_script_draft(&mut self, cx: &mut Context<Self>) {
        let built = {
            let Some(draft) = self.startup_scripts.draft.as_ref() else {
                return;
            };
            draft.build_script(&self.startup_scripts.config.items, cx)
        };
        let script = match built {
            Ok(s) => s,
            Err(msg) => {
                if let Some(draft) = &mut self.startup_scripts.draft {
                    draft.error = Some(msg);
                }
                cx.notify();
                return;
            }
        };
        let mut next = self.startup_scripts.config.clone();
        if let Some(existing) = next.items.iter_mut().find(|s| s.id == script.id) {
            *existing = script;
        } else if next.items.len() >= MAX_SCRIPTS {
            if let Some(draft) = &mut self.startup_scripts.draft {
                draft.error = Some(tr::err_limit_reached(MAX_SCRIPTS));
            }
            cx.notify();
            return;
        } else {
            next.items.push(script);
        }
        if let Some(draft) = &mut self.startup_scripts.draft {
            draft.error = None;
        }
        self.persist_startup_scripts(next, Some(tr::saved()), true, cx);
    }

    pub(super) fn test_run_startup_script_draft(&mut self, cx: &mut Context<Self>) {
        if self.startup_scripts.any_test_running() {
            return;
        }
        let built = {
            let Some(draft) = self.startup_scripts.draft.as_ref() else {
                return;
            };
            draft.build_script(&self.startup_scripts.config.items, cx)
        };
        let script = match built {
            Ok(s) => s,
            Err(msg) => {
                if let Some(draft) = &mut self.startup_scripts.draft {
                    draft.error = Some(msg);
                }
                cx.notify();
                return;
            }
        };
        if let Some(draft) = &mut self.startup_scripts.draft {
            draft.error = None;
        }
        self.spawn_test_run(script, cx);
    }

    pub(super) fn test_run_startup_script_item(&mut self, id: String, cx: &mut Context<Self>) {
        if self.startup_scripts.any_test_running() {
            return;
        }
        let Some(script) = self
            .startup_scripts
            .config
            .items
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        self.spawn_test_run(script, cx);
    }

    fn spawn_test_run(&mut self, script: StartupScript, cx: &mut Context<Self>) {
        self.startup_scripts.test_epoch = self.startup_scripts.test_epoch.wrapping_add(1).max(1);
        let epoch = self.startup_scripts.test_epoch;
        let script_id = script.id.clone();
        let script_name = script.name.clone();
        self.startup_scripts.test_run = Some(TestRun {
            script_id: script_id.clone(),
            script_name,
            running: true,
            result: None,
            epoch,
        });
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let result = startup_scripts::run_script_async(script).await;
                let _ = weak.update(cx, |app, cx| {
                    startup_scripts::record_result(result.clone());
                    if let Some(run) = &mut app.startup_scripts.test_run {
                        if run.epoch == epoch && run.script_id == script_id {
                            run.running = false;
                            run.result = Some(result);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let core = std::sync::Arc::clone(&self.core);
            let task = cx
                .background_executor()
                .spawn(async move { core.scripts_run(&script) });
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |app, cx| {
                    if let Ok(result) = &result {
                        startup_scripts::record_result(result.clone());
                    }
                    let mut err_msg = None;
                    if let Some(run) = &mut app.startup_scripts.test_run {
                        if run.epoch == epoch && run.script_id == script_id {
                            run.running = false;
                            match result {
                                Ok(res) => run.result = Some(res),
                                Err(err) => {
                                    err_msg = Some(err.to_string());
                                    run.result = None;
                                }
                            }
                        }
                    }
                    if let Some(msg) = err_msg {
                        app.error(msg);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn dismiss_startup_script_output(&mut self, cx: &mut Context<Self>) {
        if !self.startup_scripts.any_test_running() {
            self.startup_scripts.test_run = None;
            cx.notify();
        }
    }
}

fn reorder_script_items<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    crate::ui::widgets::reorder::move_item(items, from, to)
}

#[cfg(test)]
mod tests {
    use super::reorder_script_items;

    #[test]
    fn repro_drag_reorder_inserts_at_non_adjacent_target_slot() {
        let mut ids = vec!["s1", "s2", "s3", "s4"];
        assert!(reorder_script_items(&mut ids, 0, 2));
        assert_eq!(ids, ["s2", "s3", "s1", "s4"]);
        assert!(reorder_script_items(&mut ids, 3, 0));
        assert_eq!(ids, ["s4", "s2", "s3", "s1"]);
    }
}
