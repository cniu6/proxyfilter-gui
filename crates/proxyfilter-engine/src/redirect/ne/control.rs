//! Driving the system extension through the app bundle's launcher
//! (`Contents/MacOS/ProxyFilterApp`, built from `macos/NetworkExtension/App`).
//! Activation and the proxy configuration must come from the bundle's main
//! executable, so these calls go through it rather than through Rust.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

/// `CFBundleExecutable` of ProxyFilterGUI.app; the Rust GUI sits next to it.
pub(crate) const LAUNCHER: &str = "ProxyFilterApp";

fn launcher() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let path = exe.parent().context("找不到程序目录")?.join(LAUNCHER);
    if !path.is_file() {
        bail!(
            "没有在 ProxyFilterGUI.app 里找到 {LAUNCHER} 启动器；Network Extension 只能从打包签名后的 App 使用，\
             见 macos/NetworkExtension/README.md"
        );
    }
    Ok(path)
}

/// The signed helper emits at most one short status line. Never expose launch
/// diagnostics or block shutdown on a helper waiting for user approval.
fn command(action: &str, input: &str, seconds: u64) -> Result<String> {
    let result = crate::unix_command::output(
        Command::new(launcher()?).args(["ne", action]),
        input.as_bytes(),
        Instant::now() + Duration::from_secs(seconds),
        16 * 1024,
    )?;
    if !result.status.success() || result.stdout.len() > 128 {
        bail!("系统扩展控制请求失败");
    }
    Ok(std::str::from_utf8(&result.stdout)?.trim().to_owned())
}

/// Activate the extension if needed and start the proxy pointed at our
/// bridge. The token goes over stdin, never on the command line.
pub(crate) fn start(port: u16, token: &[u8], pid: u32) -> Result<()> {
    let hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
    let config = format!("{{\"port\":{port},\"token\":\"{hex}\",\"pid\":{pid}}}");
    if command("start", &config, 210)? != "connected" {
        bail!("系统扩展未确认连接");
    }
    Ok(())
}

/// Whether the proxy is still connected; false after the user turns it off
/// in System Settings or the extension stops.
pub(crate) fn connected() -> bool {
    command("status", "", 4).is_ok_and(|status| status == "connected")
}

/// Whether the proxy is connected or actively connecting/reasserting.
pub(crate) fn active() -> bool {
    command("status", "", 4)
        .is_ok_and(|status| matches!(status.as_str(), "connected" | "connecting"))
}

/// Stop the proxy. The extension stays installed for the next start.
pub(crate) fn stop() -> Result<()> {
    match command("stop", "", 15)?.as_str() {
        "disconnected" | "not-configured" => Ok(()),
        _ => bail!("系统扩展未确认停止"),
    }
}
