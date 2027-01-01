//! The files of the console, built into the program so nothing is fetched
//! from elsewhere.

use crate::i18n::web as tr;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

const HTML: &str = "text/html; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const STYLE: &str = "text/css; charset=utf-8";
const PNG: &str = "image/png";

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/web_bundle.rs"));
}

fn etag_for(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    let hash = digest.finalize();
    let mut etag = String::with_capacity(18);
    etag.push('"');
    for byte in &hash[..8] {
        etag.push_str(&format!("{byte:02x}"));
    }
    etag.push('"');
    etag
}

/// Whether this build carries the window's own page.
pub(super) fn has_app() -> bool {
    !bundle::BUNDLE.is_empty()
}

/// A gzip-compressed file of the window's page with its cached ETag.
pub(super) fn packed(path: &str) -> Option<(&'static str, &'static [u8], &'static str)> {
    static ETAGS: OnceLock<Vec<String>> = OnceLock::new();
    let etags = ETAGS.get_or_init(|| {
        bundle::BUNDLE
            .iter()
            .map(|(_, _, body)| etag_for(body))
            .collect()
    });
    let idx = bundle::BUNDLE
        .iter()
        .position(|(known, ..)| *known == path)?;
    let (_, content_type, body) = bundle::BUNDLE[idx];
    Some((content_type, body, etags[idx].as_str()))
}

pub(super) fn asset(path: &str) -> Option<(&'static str, &'static [u8], Option<&'static str>)> {
    fn tag(slot: &'static OnceLock<String>, bytes: &[u8]) -> &'static str {
        slot.get_or_init(|| etag_for(bytes)).as_str()
    }
    static APP_JS: OnceLock<String> = OnceLock::new();
    static ICON_PNG: OnceLock<String> = OnceLock::new();
    static OLD_JS: OnceLock<String> = OnceLock::new();
    static LOGIN_JS: OnceLock<String> = OnceLock::new();
    static STYLE_CSS: OnceLock<String> = OnceLock::new();

    Some(match path {
        "/app" if has_app() => (HTML, include_bytes!("assets/app.html"), None),
        "/app.js" => {
            let body: &'static [u8] = include_bytes!("assets/app.js");
            (SCRIPT, body, Some(tag(&APP_JS, body)))
        }
        // The window of its own takes its title bar and taskbar icon from here.
        "/icon.png" => {
            let body: &'static [u8] = include_bytes!("../../resources/icons/logo-128.png");
            (PNG, body, Some(tag(&ICON_PNG, body)))
        }
        "/" | "/index.html" => (HTML, include_bytes!("assets/index.html"), None),
        "/old.js" => {
            let body: &'static [u8] = include_bytes!("assets/old.js");
            (SCRIPT, body, Some(tag(&OLD_JS, body)))
        }
        "/login.js" => {
            let body: &'static [u8] = include_bytes!("assets/login.js");
            (SCRIPT, body, Some(tag(&LOGIN_JS, body)))
        }
        "/style.css" => {
            let body: &'static [u8] = include_bytes!("assets/style.css");
            (STYLE, body, Some(tag(&STYLE_CSS, body)))
        }
        _ => return None,
    })
}

/// The sign-in page speaks the language the program is set to.
pub(super) fn sign_in_text() -> Value {
    json!({
        "title": tr::login_title(),
        "password": tr::password(),
        "submit": tr::login_submit(),
        "wrong": tr::login_wrong(),
        "noPassword": tr::login_no_password(),
        "wait": tr::login_wait(),
        "signedIn": tr::login_done(),
        "signOut": tr::login_out(),
        "oldBrowser": tr::old_browser(),
        "noFont": tr::no_font(),
    })
}
