//! Text of the sign-in entries each OS reads (Windows `Run` value, XDG
//! autostart file, macOS LaunchAgent). Pure functions, testable anywhere.
use std::io;
use std::path::Path;

/// Name of the per-user `Run` value. The installer writes the same name, so
/// the installer and the Settings switch always describe one entry.
#[cfg(windows)]
pub(crate) const AUTOSTART_VALUE: &str = "ProxyFilterGUI";

/// macOS LaunchAgent label. It equals the app's bundle identifier, which is
/// defined once in `installer/unix/identifiers.sh`; a test keeps them equal.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) const LAUNCH_AGENT_LABEL: &str = "com.proxyfiltergui.desktop";

#[cfg(all(test, windows))]
mod win_quote_tests {
    use super::*;

    #[test]
    fn windows_arg_quoting_doubles_trailing_backslashes() {
        assert_eq!(quote_windows_arg(r"C:\PFData"), r#""C:\PFData""#);
        assert_eq!(quote_windows_arg(r"C:\PFData\"), r#""C:\PFData\\""#);
        assert_eq!(quote_windows_arg(r"D:\"), r#""D:\\""#);
        let cmd = autostart_command(Path::new(r"C:\App\pf.exe"), Some(Path::new(r"D:\")));
        assert_eq!(cmd, r#""C:\App\pf.exe" --minimized --data-dir "D:\\""#);
    }
}

#[cfg(windows)]
pub(crate) use crate::service::quote_windows_arg;

/// The command Windows runs at sign-in. `--minimized` keeps the window out of
/// the way; `--data-dir` is repeated only when this run uses a custom folder.
#[cfg(windows)]
pub(crate) fn autostart_command(exe: &Path, data_dir: Option<&Path>) -> String {
    let mut line = format!("{} --minimized", quote_windows_arg(&exe.to_string_lossy()));
    if let Some(dir) = data_dir {
        line.push_str(&format!(
            " --data-dir {}",
            quote_windows_arg(&dir.to_string_lossy())
        ));
    }
    line
}

/// The default data folder needs no flag; any other one must be named.
pub(crate) fn custom_data_dir(data_dir: &Path) -> Option<&Path> {
    (crate::core::cli::default_data_dir() != data_dir).then_some(data_dir)
}

/// One argument of a freedesktop `Exec=` line: quoted when needed, with
/// two-layer Desktop Entry escaping (key-value backslash layer + `Exec` double-
/// quote layer) and `%` doubled so it is never interpreted as a field code.
/// Rejects paths containing control characters (`\r`, `\n`, `\0`, etc.).
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub(crate) fn desktop_exec_arg(arg: &str) -> io::Result<String> {
    if arg.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "desktop entry argument contains control characters",
        ));
    }
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c));
    let arg = arg.replace('%', "%%");
    if plain {
        return Ok(arg);
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            other => out.push(other),
        }
    }
    out.push('"');
    Ok(out)
}

/// The program and arguments started at sign-in on Linux and macOS.
#[cfg_attr(not(any(test, unix)), allow(dead_code))]
pub(crate) fn autostart_args(exe: &Path, data_dir: Option<&Path>) -> Vec<String> {
    let mut args = vec![exe.display().to_string(), "--minimized".to_owned()];
    if let Some(dir) = data_dir {
        args.push("--data-dir".to_owned());
        args.push(dir.display().to_string());
    }
    args
}

/// `~/.config/autostart/proxyfilter-gui.desktop` contents.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub(crate) fn desktop_entry(args: &[String]) -> io::Result<String> {
    let exec: Vec<String> = args
        .iter()
        .map(|a| desktop_exec_arg(a))
        .collect::<io::Result<Vec<_>>>()?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=ProxyFilterGUI\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec.join(" ")
    ))
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `~/Library/LaunchAgents/<label>.plist` contents.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub(crate) fn launch_agent_plist(label: &str, args: &[String]) -> String {
    let items: String = args
        .iter()
        .map(|a| format!("        <string>{}</string>\n", xml_escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>{}</string>\n\
    <key>ProgramArguments</key>\n    <array>\n{items}    </array>\n\
    <key>RunAtLoad</key>\n    <true/>\n</dict>\n</plist>\n",
        xml_escape(label)
    )
}
