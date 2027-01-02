//! `proxyfilter web`: the console's switch for a machine without the window.
//!
//! It edits `web.json`; a running instance notices within a few seconds.

use super::adapters;
use super::settings::{self, WebSettings};
use crate::core::passphrase;
use crate::i18n::web as tr;
use crate::problem::Problem;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WebAction {
    Status,
    On(Changes),
    Off,
    /// The sign-in link for a browser on this machine.
    Url,
    Entry(Entry),
    /// The password for other devices. It is never taken from the command line.
    Password(Password),
    Token {
        renew: bool,
    },
    Cards,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Show,
    New,
    Set(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Password {
    /// Ask at the terminal, or read one line from standard input.
    Ask,
    File(PathBuf),
    Clear,
}

/// What `on` replaces; anything not named stays as saved.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    ports: Option<String>,
    addresses: Option<String>,
    adapters: Option<Vec<String>>,
}

/// `args` are the words after `web`, without `--data-dir`.
pub(crate) fn parse(args: Vec<OsString>) -> Option<WebAction> {
    let mut args = args.into_iter().map(|arg| arg.into_string().ok());
    let operation = match args.next() {
        None => return Some(WebAction::Status),
        Some(operation) => operation?,
    };
    let mut changes = Changes::default();
    let mut renew = false;
    let mut entry = Entry::Show;
    let mut password = Password::Ask;
    while let Some(flag) = args.next() {
        match (operation.as_str(), flag?.as_str()) {
            ("on", "--port") => changes.ports = Some(args.next()??),
            ("on", "--listen") => changes.addresses = Some(args.next()??),
            ("on", "--card") => changes.adapters.get_or_insert_default().push(args.next()??),
            ("token", "--new") => renew = true,
            ("entry", "--new") if entry == Entry::Show => entry = Entry::New,
            ("entry", "--set") if entry == Entry::Show => entry = Entry::Set(args.next()??),
            ("password", "--file") if password == Password::Ask => {
                password = Password::File(args.next()??.into());
            }
            ("password", "--clear") if password == Password::Ask => password = Password::Clear,
            _ => return None,
        }
    }
    Some(match operation.as_str() {
        "status" => WebAction::Status,
        "on" => WebAction::On(changes),
        "off" => WebAction::Off,
        "url" => WebAction::Url,
        "entry" => WebAction::Entry(entry),
        "password" => WebAction::Password(password),
        "token" => WebAction::Token { renew },
        "cards" => WebAction::Cards,
        _ => return None,
    })
}

fn load(data_dir: &Path) -> Result<WebSettings> {
    settings::load(data_dir).context(Problem::new(tr::invalid_settings, "PF1109"))
}

fn save(data_dir: &Path, settings: &WebSettings) -> Result<()> {
    std::fs::create_dir_all(data_dir)
        .and_then(|()| settings::save(data_dir, settings))
        .context(Problem::new(tr::save_failed, "PF1110"))
}

fn plan(settings: &WebSettings) -> Result<settings::Plan> {
    settings::plan(settings, &adapters(settings))
        .map_err(|_| Problem::new(tr::invalid_settings, "PF1109").into())
}

fn describe(settings: &WebSettings) -> Result<Value> {
    let plan = plan(settings)?;
    Ok(json!({
        "ok": true,
        "enabled": settings.enabled,
        "entry": settings.entry,
        "passwordSet": !settings.password.is_empty(),
        "ports": settings.ports,
        "listen": settings.addresses,
        "cards": settings.adapters,
        "addresses": plan.listen.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "cardsWithoutAddress": plan.missing,
    }))
}

/// Give the console the token and entry path it lacks, and keep them.
fn complete(data_dir: &Path) -> Result<WebSettings> {
    let mut saved = load(data_dir)?;
    if settings::complete(&mut saved).context(Problem::new(tr::save_failed, "PF1110"))? {
        save(data_dir, &saved)?;
    }
    Ok(saved)
}

/// The console's address for a browser on this computer, without a secret
/// beyond the entry path.
fn address(settings: &WebSettings) -> Result<String> {
    let port = settings::parse_ports(&settings.ports)
        .ok()
        .and_then(|ports| ports.first().copied())
        .context(Problem::new(tr::invalid_settings, "PF1109"))?;
    Ok(format!("http://127.0.0.1:{port}/{}/", settings.entry))
}

/// A link that signs a browser on this computer in once, turning the console
/// on if it was off; the flag says whether it was.
#[cfg(any(feature = "web-shell", feature = "desktop"))]
pub(crate) fn sign_in_link(data_dir: &Path) -> Result<(String, bool)> {
    let mut saved = load(data_dir)?;
    let turned_on = !saved.enabled;
    saved.enabled = true;
    let made = settings::complete(&mut saved).context(Problem::new(tr::save_failed, "PF1110"))?;
    if turned_on || made {
        save(data_dir, &saved)?;
    }
    let link = super::local_link(&address(&saved)?, &saved.token)
        .context(Problem::new(tr::save_failed, "PF1110"))?;
    Ok((link, turned_on))
}

/// The new password, typed twice at a terminal or given on standard input.
fn ask_password() -> Result<Zeroizing<String>> {
    let failed = || Problem::new(tr::save_failed, "PF1110");
    if !std::io::stdin().is_terminal() {
        return passphrase::read_hidden_line("").with_context(failed);
    }
    let first = passphrase::read_hidden_line(tr::password_prompt()).with_context(failed)?;
    let again = passphrase::read_hidden_line(tr::password_again()).with_context(failed)?;
    ensure!(
        *first == *again,
        Problem::new(tr::password_mismatch, "PF1109")
    );
    Ok(first)
}

fn change_sign_in(data_dir: &Path, source: Password) -> Result<Value> {
    let new = match source {
        Password::Clear => None,
        Password::Ask => Some(ask_password()?),
        Password::File(path) => Some(passphrase::read_passphrase_file(&path)?),
    };
    let short = || Problem::new(tr::password_short, "PF1109");
    let hash = match new {
        None => String::new(),
        // Nothing typed is a mistake, not a wish to remove the password.
        Some(new) => {
            ensure!(!new.is_empty(), short());
            settings::hash_password(&new).map_err(|_| short())?
        }
    };
    let mut wanted = load(data_dir)?;
    wanted.password = hash;
    save(data_dir, &wanted)?;
    Ok(json!({ "ok": true, "passwordSet": !wanted.password.is_empty() }))
}

pub(crate) fn execute(data_dir: &Path, action: WebAction) -> Result<Value> {
    Ok(match action {
        WebAction::Status => describe(&load(data_dir)?)?,
        WebAction::On(changes) => {
            let mut wanted = load(data_dir)?;
            settings::complete(&mut wanted).context(Problem::new(tr::save_failed, "PF1110"))?;
            wanted.enabled = true;
            if let Some(ports) = changes.ports {
                wanted.ports = ports;
            }
            if let Some(addresses) = changes.addresses {
                wanted.addresses = addresses;
            }
            if let Some(cards) = changes.adapters {
                wanted.adapters = cards;
            }
            // Refuse what a running instance could not listen on.
            let out = describe(&wanted)?;
            save(data_dir, &wanted)?;
            out
        }
        WebAction::Off => {
            let mut wanted = load(data_dir)?;
            wanted.enabled = false;
            save(data_dir, &wanted)?;
            describe(&wanted)?
        }
        WebAction::Url => {
            let settings = complete(data_dir)?;
            let url = format!("{}#token={}", address(&settings)?, settings.token);
            json!({ "ok": true, "enabled": settings.enabled, "url": url })
        }
        WebAction::Entry(change) => {
            let mut settings = load(data_dir)?;
            let mut dirty = false;
            match change {
                Entry::Show => {}
                Entry::New => {
                    settings.entry.clear();
                    dirty = true;
                }
                Entry::Set(text) => {
                    settings.entry = settings::parse_entry(&text)
                        .map_err(|_| Problem::new(tr::invalid_entry, "PF1109"))?;
                    dirty = true;
                }
            }
            let completed = settings::complete(&mut settings)
                .context(Problem::new(tr::save_failed, "PF1110"))?;
            if dirty || completed {
                save(data_dir, &settings)?;
            }
            json!({ "ok": true, "entry": settings.entry, "address": address(&settings)? })
        }
        WebAction::Password(source) => change_sign_in(data_dir, source)?,
        WebAction::Token { renew } => {
            let mut settings = load(data_dir)?;
            if renew {
                settings.token.clear();
            }
            let completed = settings::complete(&mut settings)
                .context(Problem::new(tr::save_failed, "PF1110"))?;
            if renew || completed {
                save(data_dir, &settings)?;
            }
            json!({ "ok": true, "token": settings.token })
        }
        WebAction::Cards => {
            let cards = proxyfilter_engine::try_list_system_interfaces()?;
            json!({
                "ok": true,
                "cards": cards
                    .iter()
                    .map(|card| json!({
                        "id": card.id,
                        "name": card.friendly_name,
                        "up": card.is_up,
                        "ipv4": card.ipv4,
                        "ipv6": card.ipv6,
                    }))
                    .collect::<Vec<_>>(),
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Option<WebAction> {
        parse(args.iter().map(OsString::from).collect())
    }

    #[test]
    fn the_words_after_web_are_read_strictly() {
        assert_eq!(words(&[]), Some(WebAction::Status));
        assert_eq!(words(&["off"]), Some(WebAction::Off));
        assert_eq!(
            words(&["token", "--new"]),
            Some(WebAction::Token { renew: true })
        );
        assert_eq!(
            words(&["on", "--port", "8815,9000", "--card", "a", "--card", "b"]),
            Some(WebAction::On(Changes {
                ports: Some("8815,9000".into()),
                addresses: None,
                adapters: Some(vec!["a".into(), "b".into()]),
            }))
        );
        for bad in [
            &["on", "--port"][..],
            &["off", "--port", "1"],
            &["open"],
            &["status", "extra"],
        ] {
            assert_eq!(words(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_entry_and_password_are_changed_from_this_computer() {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| execute(dir.path(), words(args).unwrap());
        let shown = run(&["entry"]).unwrap();
        let first = shown["entry"].as_str().unwrap().to_owned();
        assert_eq!(first.len(), 16);
        assert_eq!(run(&["entry"]).unwrap()["entry"], shown["entry"]);
        assert_ne!(run(&["entry", "--new"]).unwrap()["entry"], shown["entry"]);
        let set = run(&["entry", "--set", "my-own-entry"]).unwrap();
        assert_eq!(set["entry"], json!("my-own-entry"));
        assert!(run(&["entry", "--set", "a b"]).is_err());

        let file = dir.path().join("password.txt");
        let file_arg = file.to_str().unwrap();
        std::fs::write(&file, "short\n").unwrap();
        assert!(run(&["password", "--file", file_arg]).is_err());
        let chosen = crate::web::made_up();
        std::fs::write(&file, format!("{chosen}\n")).unwrap();
        let set = run(&["password", "--file", file_arg]).unwrap();
        assert_eq!(set["passwordSet"], json!(true));
        assert_eq!(run(&["status"]).unwrap()["passwordSet"], json!(true));
        let stored = load(dir.path()).unwrap().password;
        assert!(proxyfilter_core::password::verify_password(
            &chosen, &stored
        ));
        let cleared = run(&["password", "--clear"]).unwrap();
        assert_eq!(cleared["passwordSet"], json!(false));
        assert_eq!(load(dir.path()).unwrap().entry, "my-own-entry");

        assert_eq!(words(&["password", "open sesame"]), None);
        assert_eq!(words(&["password", "--clear", "--file", "x"]), None);
        assert_eq!(words(&["entry", "--new", "--set", "abcdefgh"]), None);
    }

    #[test]
    fn switching_on_and_off_is_saved_with_one_token() {
        let dir = std::env::temp_dir().join(format!("pf-web-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let on = execute(&dir, words(&["on", "--port", "9123"]).unwrap()).unwrap();
        assert_eq!(on["addresses"], json!(["127.0.0.1:9123"]));
        let url = execute(&dir, WebAction::Url).unwrap()["url"].to_string();
        let entry = load(&dir).unwrap().entry;
        // The link carries the token, so a failure does not print it.
        assert!(url.contains(&format!("http://127.0.0.1:9123/{entry}/#token=")));
        let token = execute(&dir, WebAction::Token { renew: false }).unwrap()["token"].clone();
        assert!(url.contains(token.as_str().unwrap()));
        // A port that cannot be read is refused and nothing is written.
        assert!(execute(&dir, words(&["on", "--port", "x"]).unwrap()).is_err());
        assert_eq!(load(&dir).unwrap().ports, "9123");
        let off = execute(&dir, WebAction::Off).unwrap();
        assert_eq!(off["enabled"], json!(false));
        assert_eq!(load(&dir).unwrap().token, token.as_str().unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn read_only_entry_and_token_do_not_rewrite_complete_settings() {
        let dir = tempfile::tempdir().unwrap();
        let existing_token = "a".repeat(64);
        let sentinel = json!({
            "enabled": false,
            "ports": "8815",
            "addresses": "",
            "adapters": [],
            "token": existing_token,
            "entry": "existing-entry01",
            "password": "",
            "_untouched": true
        });
        let path = dir.path().join("web.json");
        std::fs::write(&path, serde_json::to_vec(&sentinel).unwrap()).unwrap();

        let entry = execute(dir.path(), WebAction::Entry(Entry::Show)).unwrap();
        assert_eq!(entry["entry"], json!("existing-entry01"));
        let token = execute(dir.path(), WebAction::Token { renew: false }).unwrap();
        assert_eq!(token["token"], json!(existing_token));
        // Neither read-only command should have rewritten web.json.
        let after_read = std::fs::read_to_string(&path).unwrap();
        assert!(after_read.contains("\"_untouched\":true"), "{after_read}");

        // Mutating commands must still persist.
        execute(dir.path(), WebAction::Token { renew: true }).unwrap();
        let after_renew = std::fs::read_to_string(&path).unwrap();
        assert!(!after_renew.contains("_untouched"), "{after_renew}");
    }
}
