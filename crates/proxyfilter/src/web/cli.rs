//! `proxyfilter web`: the console's switch for a machine without the window.
//!
//! It edits `web.json`; a running instance notices within a few seconds.

use super::settings::{self, WebSettings};
use super::{adapters, auth};
use crate::i18n::web as tr;
use crate::problem::Problem;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WebAction {
    Status,
    On(Changes),
    Off,
    /// The sign-in link for a browser on this machine.
    Url,
    Token {
        renew: bool,
    },
    Cards,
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
    while let Some(flag) = args.next() {
        match (operation.as_str(), flag?.as_str()) {
            ("on", "--port") => changes.ports = Some(args.next()??),
            ("on", "--listen") => changes.addresses = Some(args.next()??),
            ("on", "--card") => changes.adapters.get_or_insert_default().push(args.next()??),
            ("token", "--new") => renew = true,
            _ => return None,
        }
    }
    Some(match operation.as_str() {
        "status" => WebAction::Status,
        "on" => WebAction::On(changes),
        "off" => WebAction::Off,
        "url" => WebAction::Url,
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
        "ports": settings.ports,
        "listen": settings.addresses,
        "cards": settings.adapters,
        "addresses": plan.listen.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "cardsWithoutAddress": plan.missing,
    }))
}

/// Give the console a token if it has none.
fn with_token(mut settings: WebSettings) -> Result<WebSettings> {
    if settings.token.is_empty() {
        settings.token = auth::random_secret().context(Problem::new(tr::save_failed, "PF1110"))?;
    }
    Ok(settings)
}

fn link(settings: &WebSettings) -> Result<String> {
    let port = settings::parse_ports(&settings.ports)
        .ok()
        .and_then(|ports| ports.first().copied())
        .context(Problem::new(tr::invalid_settings, "PF1109"))?;
    Ok(format!("http://127.0.0.1:{port}/#token={}", settings.token))
}

/// The link that signs a browser on this computer in, turning the console on
/// if it was off; the flag says whether it was.
#[cfg(any(feature = "web-shell", feature = "desktop"))]
pub(crate) fn sign_in_link(data_dir: &Path) -> Result<(String, bool)> {
    let saved = load(data_dir)?;
    let turned_on = !saved.enabled;
    let had_token = !saved.token.is_empty();
    let mut settings = with_token(saved)?;
    settings.enabled = true;
    if turned_on || !had_token {
        settings::save(data_dir, &settings).context(Problem::new(tr::save_failed, "PF1110"))?;
    }
    Ok((link(&settings)?, turned_on))
}

pub(crate) fn execute(data_dir: &Path, action: WebAction) -> Result<Value> {
    Ok(match action {
        WebAction::Status => describe(&load(data_dir)?)?,
        WebAction::On(changes) => {
            let mut wanted = with_token(load(data_dir)?)?;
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
            let settings = with_token(load(data_dir)?)?;
            save(data_dir, &settings)?;
            json!({ "ok": true, "enabled": settings.enabled, "url": link(&settings)? })
        }
        WebAction::Token { renew } => {
            let mut settings = load(data_dir)?;
            if renew {
                settings.token.clear();
            }
            let settings = with_token(settings)?;
            save(data_dir, &settings)?;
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
    fn switching_on_and_off_is_saved_with_one_token() {
        let dir = std::env::temp_dir().join(format!("pf-web-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let on = execute(&dir, words(&["on", "--port", "9123"]).unwrap()).unwrap();
        assert_eq!(on["addresses"], json!(["127.0.0.1:9123"]));
        let url = execute(&dir, WebAction::Url).unwrap()["url"].to_string();
        assert!(url.contains("http://127.0.0.1:9123/#token="), "{url}");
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
}
