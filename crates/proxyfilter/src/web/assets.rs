//! The files of the console, built into the program so nothing is fetched
//! from elsewhere.

use crate::i18n::web as tr;
use serde_json::{json, Value};

const HTML: &str = "text/html; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const STYLE: &str = "text/css; charset=utf-8";
const PNG: &str = "image/png";

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/web_bundle.rs"));
}

/// Whether this build carries the window's own page.
pub(super) fn has_app() -> bool {
    !bundle::BUNDLE.is_empty()
}

/// A gzip-compressed file of the window's page.
pub(super) fn packed(path: &str) -> Option<(&'static str, &'static [u8])> {
    bundle::BUNDLE
        .iter()
        .find(|(known, ..)| *known == path)
        .map(|(_, content_type, body)| (*content_type, *body))
}

pub(super) fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/app" if has_app() => (HTML, include_bytes!("assets/app.html")),
        "/app.js" => (SCRIPT, include_bytes!("assets/app.js")),
        // The window of its own takes its title bar and taskbar icon from here.
        "/icon.png" => (PNG, include_bytes!("../../resources/icons/logo-128.png")),
        "/" | "/index.html" => (HTML, include_bytes!("assets/index.html")),
        "/old.js" => (SCRIPT, include_bytes!("assets/old.js")),
        "/login.js" => (SCRIPT, include_bytes!("assets/login.js")),
        "/style.css" => (STYLE, include_bytes!("assets/style.css")),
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
