//! The files of the console, built into the program so nothing is fetched
//! from elsewhere.

use crate::i18n::web as tr;
use serde_json::{json, Value};

const HTML: &str = "text/html; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const STYLE: &str = "text/css; charset=utf-8";

pub(super) fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" | "/index.html" => (HTML, include_bytes!("assets/index.html")),
        "/login.js" => (SCRIPT, include_bytes!("assets/login.js")),
        "/style.css" => (STYLE, include_bytes!("assets/style.css")),
        _ => return None,
    })
}

/// The sign-in page speaks the language the program is set to.
pub(super) fn sign_in_text() -> Value {
    json!({
        "title": tr::login_title(),
        "token": tr::token(),
        "submit": tr::login_submit(),
        "wrong": tr::login_wrong(),
        "wait": tr::login_wait(),
        "signedIn": tr::login_done(),
        "signOut": tr::login_out(),
    })
}
