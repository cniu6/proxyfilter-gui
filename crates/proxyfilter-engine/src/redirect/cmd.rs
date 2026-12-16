//! Running the system tools that install redirect rules (`nft`, `ip`, `pfctl`).

use anyhow::{ensure, Context, Result};
use std::io::Write;
use std::process::{Command, Stdio};

/// Run `bin args`; return stdout then stderr, or fail with stderr on a non-zero exit.
pub(crate) fn run(bin: &str, args: &[&str]) -> Result<String> {
    run_with_input(bin, args, "")
}

/// Like [`run`], feeding `input` on stdin (for `nft -f -` and `pfctl -f -`).
pub(crate) fn run_with_input(bin: &str, args: &[&str], input: &str) -> Result<String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("无法执行 {bin}，请确认已安装"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    ensure!(
        out.status.success(),
        "{bin} {} 失败: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    // Some tools (pfctl) report results on stderr; keep both.
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}
