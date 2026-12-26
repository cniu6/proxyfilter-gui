//! Program icons, read by the computer that runs the program.

use crate::remote;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(untagged)]
enum Sent {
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
        done(answer.ok().flatten().map(|sent| match sent {
            Sent::Bgra {
                width,
                height,
                bgra,
            } => Raw::Bgra {
                width,
                height,
                pixels: bgra,
            },
            Sent::Png { png } => Raw::Png(png),
        }));
    });
}
