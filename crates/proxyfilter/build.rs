use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// The web console's page, built beforehand by `scripts/build-web.sh` into the
/// folder `PF_WEB_BUNDLE` names. Without it the console only signs in.
fn web_bundle() {
    println!("cargo:rerun-if-env-changed=PF_WEB_BUNDLE");
    let mut list = String::new();
    if let Some(dir) = env::var_os("PF_WEB_BUNDLE").map(PathBuf::from) {
        for (path, content_type, file) in [
            (
                "/pkg/proxyfilter_web.js",
                "text/javascript; charset=utf-8",
                "proxyfilter_web.js.gz",
            ),
            (
                "/pkg/proxyfilter_web_bg.wasm",
                "application/wasm",
                "proxyfilter_web_bg.wasm.gz",
            ),
        ] {
            // Absolute, as the list is included from another folder; not
            // canonical, which Windows spells in a form rustc may not read.
            let file = std::path::absolute(dir.join(file)).expect("web bundle path");
            assert!(file.is_file(), "web bundle: {} is missing", file.display());
            println!("cargo:rerun-if-changed={}", file.display());
            list.push_str(&format!(
                "({path:?}, {content_type:?}, include_bytes!({file:?})),\n"
            ));
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web_bundle.rs");
    fs::write(
        out,
        format!("pub(super) const BUNDLE: &[(&str, &str, &[u8])] = &[\n{list}];\n"),
    )
    .expect("write web bundle list");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/icons/icon.ico");
    println!("cargo:rerun-if-changed=resources/logo.svg");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rerun-if-env-changed=RC");
    let metadata: toml::Table =
        toml::from_str(include_str!("../../Cargo.toml")).expect("parse workspace manifest");
    let version = metadata["workspace"]["metadata"]["proxyfilter"]["display-version"]
        .as_str()
        .expect("workspace display-version");
    let cargo_version = env!("CARGO_PKG_VERSION");
    let canonical = match short_project_suffix(version) {
        Some(suffix) => format!(
            "0.0.{}",
            suffix.parse::<u16>().expect("valid short version")
        ),
        None => version.to_string(),
    };
    assert_eq!(
        canonical, cargo_version,
        "display-version and package version disagree"
    );
    println!("cargo:rustc-env=PF_DISPLAY_VERSION={version}");
    web_bundle();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("resources/icons/icon.ico");
    if !icon.is_file() {
        println!("cargo:warning=icon resource missing at {}", icon.display());
        return;
    }
    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=Windows SDK rc.exe not found; skipping native .ico embedding");
        return;
    };

    let canonical_icon = icon.canonicalize().unwrap_or(icon);
    let icon_rc = canonical_icon
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&canonical_icon.to_string_lossy())
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    let numeric = version_quad(cargo_version);
    let rc_content = format!(
        r#"#pragma code_page(65001)

1 ICON "{icon_rc}"

1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "ProxyFilterGUI Contributors\0"
            VALUE "FileDescription", "ProxyFilterGUI\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "proxyfilter\0"
            VALUE "OriginalFilename", "proxyfilter.exe\0"
            VALUE "ProductName", "ProxyFilterGUI\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc_path = out_dir.join("proxyfilter.rc");
    let res_path = out_dir.join("proxyfilter.res");
    fs::write(&rc_path, rc_content).expect("write generated proxyfilter.rc");

    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("run rc.exe");
    assert!(status.success(), "rc.exe failed with status {status}");

    println!(
        "cargo:rustc-link-arg-bin=proxyfilter={}",
        res_path.display()
    );
}

fn short_project_suffix(version: &str) -> Option<&str> {
    version
        .strip_prefix("0.")
        .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn version_quad(version: &str) -> String {
    let mut parts = version
        .split(['.', '-', '+'])
        .filter_map(|p| p.parse::<u16>().ok())
        .take(4)
        .collect::<Vec<_>>();
    while parts.len() < 4 {
        parts.push(0);
    }
    format!("{},{},{},{}", parts[0], parts[1], parts[2], parts[3])
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path) = env::var("RC") {
        let candidate = PathBuf::from(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = fs::read_dir(kits_root).ok()?;
    let mut candidates = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join("x64").join("rc.exe"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.pop()
}
