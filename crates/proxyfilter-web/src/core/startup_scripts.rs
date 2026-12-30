//! Startup scripts live and run on the server's computer.

pub(crate) use super::shared::{
    clamp_script, validate_script, ScriptRunResult, ScriptShell, StartupScript,
    StartupScriptsConfig, DEFAULT_TIMEOUT_SECS, MAX_DELAY_SECS, MAX_SCRIPTS,
    MAX_SCRIPT_CONTENT_BYTES, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
};
use crate::remote;
use anyhow::Result;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn new_script_id(existing: &[StartupScript]) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    loop {
        let id = format!("script-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        if !existing.iter().any(|script| script.id == id) {
            return id;
        }
    }
}

pub(crate) fn load_config(_: &Path) -> Result<StartupScriptsConfig> {
    remote::call("scripts_load", Value::Null)
}

pub(crate) async fn load_config_async() -> Result<StartupScriptsConfig> {
    remote::later("scripts_load", Value::Null).await
}

pub(crate) fn save_config(_: &Path, config: &StartupScriptsConfig) -> Result<()> {
    remote::call("scripts_save", json!([config]))
}

pub(crate) async fn save_config_async(config: StartupScriptsConfig) -> Result<()> {
    remote::later("scripts_save", json!([config])).await
}

pub(crate) fn last_results() -> Vec<ScriptRunResult> {
    remote::get("scripts_results", Value::Null)
}

pub(crate) async fn last_results_async() -> Vec<ScriptRunResult> {
    remote::later("scripts_results", Value::Null)
        .await
        .unwrap_or_default()
}

/// The server records each run itself.
pub(crate) fn record_result(_: ScriptRunResult) {}

/// Holds the page until the script ends, as the server answers only then.
pub(crate) fn run_script_blocking(script: &StartupScript) -> ScriptRunResult {
    remote::call("scripts_run", json!([script])).unwrap_or_else(|error| ScriptRunResult {
        script_id: script.id.clone(),
        exit_code: None,
        timed_out: false,
        duration_ms: 0,
        stdout: String::new(),
        stderr: String::new(),
        error: Some(error.to_string()),
        ran_at_epoch_ms: 0,
    })
}

pub(crate) async fn run_script_async(script: StartupScript) -> ScriptRunResult {
    let id = script.id.clone();
    remote::later("scripts_run", json!([script]))
        .await
        .unwrap_or_else(|error| ScriptRunResult {
            script_id: id,
            exit_code: None,
            timed_out: false,
            duration_ms: 0,
            stdout: String::new(),
            stderr: String::new(),
            error: Some(error.to_string()),
            ran_at_epoch_ms: 0,
        })
}
