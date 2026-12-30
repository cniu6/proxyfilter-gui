//! Program icons, read by the computer that runs the program.

use crate::core::shared::b64;
use crate::remote;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(untagged)]
enum Sent {
    PngB64 {
        png_b64: String,
    },
    BgraB64 {
        width: u32,
        height: u32,
        bgra_b64: String,
    },
    Bgra {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    },
    Png {
        png: Vec<u8>,
    },
}

pub(crate) enum Raw {
    Bgra {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    Png(Vec<u8>),
}

/// Ask without holding the page up; `done` gets nothing when there is no icon.
pub(crate) fn request(path: &str, done: impl FnOnce(Option<Raw>) + 'static) {
    remote::then::<Option<Sent>>("program_icon", json!([path]), move |answer| {
        done(answer.ok().flatten().and_then(|sent| match sent {
            Sent::PngB64 { png_b64 } => b64::decode(&png_b64).map(Raw::Png),
            Sent::BgraB64 {
                width,
                height,
                bgra_b64,
            } => b64::decode(&bgra_b64).map(|pixels| Raw::Bgra {
                width,
                height,
                pixels,
            }),
            Sent::Bgra {
                width,
                height,
                bgra,
            } => Some(Raw::Bgra {
                width,
                height,
                pixels: bgra,
            }),
            Sent::Png { png } => Some(Raw::Png(png)),
        }));
    });
}
