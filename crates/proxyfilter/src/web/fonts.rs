//! The font files the window draws its text with, for the page to use too.
//! Asian scripts are left to the browser, which has them already.

use std::path::PathBuf;

pub(super) fn installed() -> Vec<PathBuf> {
    let candidates: Vec<PathBuf> = if cfg!(windows) {
        let fonts =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
                .join("Fonts");
        [
            "SegUIVar.ttf",
            "segoeui.ttf",
            "seguisb.ttf",
            "segoeuib.ttf",
            "consola.ttf",
        ]
        .map(|name| fonts.join(name))
        .into()
    } else if cfg!(target_os = "macos") {
        [
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/SFNSMono.ttf",
        ]
        .map(PathBuf::from)
        .into()
    } else {
        [
            "noto/NotoSans-Regular.ttf",
            "noto/NotoSans-Medium.ttf",
            "noto/NotoSans-SemiBold.ttf",
            "noto/NotoSans-Bold.ttf",
            "dejavu/DejaVuSans.ttf",
            "dejavu/DejaVuSans-Bold.ttf",
            "dejavu/DejaVuSansMono.ttf",
        ]
        .map(|name| PathBuf::from("/usr/share/fonts/truetype").join(name))
        .into()
    };
    candidates
        .into_iter()
        .filter(|file| file.is_file())
        .collect()
}
