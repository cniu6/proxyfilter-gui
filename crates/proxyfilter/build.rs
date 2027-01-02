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

/// Wintun's license, for the notices page, from the driver archive the package
/// carries (`PROXYFILTER_WINTUN_LICENSE`). Empty in a build without it.
fn wintun_license() {
    println!("cargo:rerun-if-env-changed=PROXYFILTER_WINTUN_LICENSE");
    let text = std::env::var_os("PROXYFILTER_WINTUN_LICENSE").map_or_else(String::new, |path| {
        let path = std::path::PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        std::fs::read_to_string(&path).expect("read the Wintun license")
    });
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("wintun_license.txt"), text).expect("write wintun_license.txt");
}

fn main() {
    wintun_license();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/icons/icon.ico");
    println!("cargo:rerun-if-changed=resources/logo.svg");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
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
    // MinGW builds (Windows 7 and cross builds) link a COFF object made by
    // windres; MSVC builds link the .res file rc.exe makes.
    let gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let compiler = if gnu { find_windres() } else { find_rc_exe() };
    let Some(compiler) = compiler else {
        println!("cargo:warning=no resource compiler found; the program has no icon");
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
    let res_path = out_dir.join(if gnu {
        "proxyfilter-res.o"
    } else {
        "proxyfilter.res"
    });
    fs::write(&rc_path, rc_content).expect("write generated proxyfilter.rc");

    let mut command = Command::new(&compiler);
    if gnu {
        command
            .args(["-O", "coff", "-i"])
            .arg(&rc_path)
            .arg("-o")
            .arg(&res_path);
    } else {
        command
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path);
    }
    let status = command.status().expect("run the resource compiler");
    assert!(
        status.success(),
        "resource compiler failed with status {status}"
    );

    println!(
        "cargo:rustc-link-arg-bin=proxyfilter={}",
        res_path.display()
    );
    if !gnu {
        // Windows defaults the main thread to a 1 MiB stack reserve; match
        // Linux/macOS (8 MiB virtual reserve, zero extra RAM unless touched)
        // so deep debug GPUI frames never overflow `main`.
        println!("cargo:rustc-link-arg-bin=proxyfilter=/STACK:8388608");
    }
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

/// `WINDRES`, or the MinGW tool for the target's processor on the path.
fn find_windres() -> Option<PathBuf> {
    if let Some(path) = env::var_os("WINDRES") {
        return Some(PathBuf::from(path));
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str() {
        "x86" => "i686",
        "x86_64" => "x86_64",
        _ => return None,
    };
    let names = [format!("{arch}-w64-mingw32-windres"), "windres".to_owned()];
    let path = env::var_os("PATH")?;
    names.iter().find_map(|name| {
        env::split_paths(&path)
            .flat_map(|dir| [dir.join(name), dir.join(format!("{name}.exe"))])
            .find(|candidate| candidate.is_file())
    })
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
