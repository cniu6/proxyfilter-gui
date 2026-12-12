//! Argument parsing happens before storage, network or desktop initialization.

use anyhow::{bail, ensure, Context, Result};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

pub(crate) const HELP: &str = "ProxyFiterGUI\n\
    proxyfiter [--data-dir DIR] [--headless [--run-for SECONDS]]\n\
    --data-dir DIR      Use an isolated configuration and usage directory\n\
    --headless          Run without opening a desktop window\n\
    --run-for SECONDS   Gracefully stop headless mode after 1..86400 seconds\n\
    -h, --help          Show this help without starting the engine";

/// Parsed options; a build without desktop support always runs headlessly.
pub(crate) struct Options {
    pub(crate) data_dir: PathBuf,
    pub(crate) headless: bool,
    pub(crate) run_for: Option<Duration>,
}

impl Options {
    /// Return `None` for help and never substitute the user's real profile on malformed input.
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Self>> {
        let mut args = args.into_iter();
        let mut data_dir = None;
        let mut headless = !cfg!(feature = "desktop");
        let mut run_for = None;
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("-h" | "--help") => return Ok(None),
                Some("--headless") => headless = true,
                Some("--data-dir") => {
                    ensure!(data_dir.is_none(), "--data-dir specified twice");
                    let path = args.next().context("--data-dir requires a directory")?;
                    ensure!(
                        !path.is_empty() && !path.to_string_lossy().starts_with('-'),
                        "--data-dir requires a directory"
                    );
                    data_dir = Some(PathBuf::from(path));
                }
                Some("--run-for") => {
                    ensure!(run_for.is_none(), "--run-for specified twice");
                    let secs = args
                        .next()
                        .and_then(|n| n.to_str()?.parse::<u64>().ok())
                        .filter(|n| (1..=86_400).contains(n))
                        .context("--run-for requires 1..86400 whole seconds")?;
                    run_for = Some(Duration::from_secs(secs));
                }
                _ => bail!("Unknown option. Use --help for valid arguments."),
            }
        }
        ensure!(
            headless || run_for.is_none(),
            "--run-for requires --headless"
        );
        Ok(Some(Self {
            data_dir: data_dir.unwrap_or_else(default_data_dir),
            headless,
            run_for,
        }))
    }
}

fn default_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ProxyFiterGUI")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>> {
        Options::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn explicit_storage_and_bounded_headless_runtime() {
        let args = ["--data-dir", "代理 1", "--run-for", "2", "--headless"];
        let opts = parse(&args).unwrap().unwrap();
        assert!(opts.headless);
        assert_eq!(opts.data_dir, PathBuf::from("代理 1"));
        assert_eq!(opts.run_for, Some(Duration::from_secs(2)));
        assert!(parse(&["--help"]).unwrap().is_none());
    }

    #[test]
    fn invalid_args_never_start_with_defaults() {
        for args in [
            &["--data-dir"][..],
            &["--data-dir", ""],
            &["--data-dir", "--headless"],
            &["--data-dir", "a", "--data-dir", "b"],
            &["--headless", "--run-for", "0"],
            &["--headless", "--run-for", "86401"],
            &["--headless", "--run-for", "foo"],
            &["--headles"],
        ] {
            assert!(parse(args).is_err());
        }
        #[cfg(feature = "desktop")]
        assert!(parse(&["--run-for", "1"]).is_err());
    }
}
