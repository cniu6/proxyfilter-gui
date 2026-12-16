//! Driving the system extension through the app bundle's launcher
//! (`Contents/MacOS/ProxyFilterApp`, built from `macos/NetworkExtension/App`).
//! Activation and the proxy configuration must come from the bundle's main
//! executable, so these calls go through it rather than through Rust.

use crate::redirect::cmd;
use anyhow::{bail, Context, Result};
use std::path::PathBuf;

/// `CFBundleExecutable` of ProxyFilter.app; the Rust GUI sits next to it.
pub(crate) const LAUNCHER: &str = "ProxyFilterApp";

fn launcher() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let path = exe.parent().context("找不到程序目录")?.join(LAUNCHER);
    if !path.is_file() {
        bail!(
            "没有在 ProxyFilter.app 里找到 {LAUNCHER} 启动器；Network Extension 只能从打包签名后的 App 使用，\
             见 macos/NetworkExtension/README.md"
        );
    }
    Ok(path)
}

/// Activate the extension if needed and start the proxy pointed at our
/// bridge. The token goes over stdin, never on the command line.
pub(crate) fn start(port: u16, token: &[u8], pid: u32) -> Result<()> {
    let hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
    let config = format!("{{\"port\":{port},\"token\":\"{hex}\",\"pid\":{pid}}}");
    let bin = launcher()?;
    cmd::run_with_input(&bin.to_string_lossy(), &["ne", "start"], &config)
        .context("启动 Network Extension 失败")?;
    Ok(())
}

/// Whether the proxy is still connected; false after the user turns it off
/// in System Settings or the extension stops.
pub(crate) fn connected() -> bool {
    let Ok(bin) = launcher() else { return false };
    cmd::run(&bin.to_string_lossy(), &["ne", "status"])
        .map(|out| out.trim() == "connected")
        .unwrap_or(false)
}

/// Stop the proxy. The extension stays installed for the next start.
pub(crate) fn stop() {
    if let Ok(bin) = launcher() {
        let _ = cmd::run(&bin.to_string_lossy(), &["ne", "stop"]);
    }
}
