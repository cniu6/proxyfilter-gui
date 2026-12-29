//! Build-time validation of the optional embedded Windows x64 signed drivers.
//!
//! The driver DLL/SYS payloads are never copied into source control. A portable
//! packaging job sets `PROXYFILTER_EMBED_DRIVERS` to an absolute directory that
//! already contains the three verified files named in the pinned manifest below.
//! This script verifies those inputs and copies them into `OUT_DIR`, where the
//! runtime module embeds them. No download occurs at build time.

use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PINS: &[(&str, &str, &str)] = &[
    (
        "wintun.dll",
        "E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE",
        "embedded_wintun.dll",
    ),
    (
        "WinDivert.dll",
        "C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2",
        "embedded_windivert.dll",
    ),
    (
        "WinDivert64.sys",
        "8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2",
        "embedded_windivert64.sys",
    ),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PROXYFILTER_EMBED_DRIVERS");
    println!("cargo:rustc-check-cfg=cfg(proxyfilter_embedded_drivers)");

    embed_hook();
    embed_ndis();

    // The option is defined only for Windows x64 portable packaging. Other
    // builds must not change behavior even if the variable is present.
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let x86_64 = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64");
    if !(windows && x86_64) {
        return;
    }

    let Ok(raw) = env::var("PROXYFILTER_EMBED_DRIVERS") else {
        return;
    };
    let dir = PathBuf::from(&raw);
    assert!(
        dir.is_absolute(),
        "PROXYFILTER_EMBED_DRIVERS must be an absolute directory"
    );
    assert!(dir.is_dir(), "PROXYFILTER_EMBED_DRIVERS is not a directory");

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    for (name, expected, embedded_name) in PINS {
        let source = dir.join(name);
        // Hash the exact inputs; changes to any pinned file must invalidate the
        // build so a stale staged copy can never be embedded.
        println!("cargo:rerun-if-changed={}", source.display());
        let bytes = fs::read(&source).unwrap_or_else(|err| {
            panic!("cannot read embedded driver {}: {err}", source.display())
        });
        let actual = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>();
        assert_eq!(
            actual,
            *expected,
            "SHA-256 mismatch for embedded driver {}",
            source.display()
        );
        fs::write(out.join(embedded_name), bytes)
            .unwrap_or_else(|err| panic!("cannot stage verified driver {name}: {err}"));
    }

    // Carry only a marker into the binary; no builder path or source content is
    // recorded in diagnostics.
    println!("cargo:rustc-cfg=proxyfilter_embedded_drivers");
}

/// The process injection library. `PROXYFILTER_EMBED_HOOK` names a folder
/// holding, for Windows, `x64\proxyfilter_hook.dll` and
/// `x86\proxyfilter_hook.dll`, and for Linux `linux/libproxyfilter_hook.so`.
/// Without it a Linux build compiles the library itself, so every Linux program
/// carries it; a Windows development build looks beside itself.
fn embed_hook() {
    println!("cargo:rerun-if-env-changed=PROXYFILTER_EMBED_HOOK");
    println!("cargo:rustc-check-cfg=cfg(proxyfilter_embedded_hook)");
    let target = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let files: &[(&str, &str)] = match target.as_str() {
        "windows" => &[
            ("x64/proxyfilter_hook.dll", "hook_x64.dll"),
            ("x86/proxyfilter_hook.dll", "hook_x86.dll"),
        ],
        "linux" => &[("linux/libproxyfilter_hook.so", "hook_linux.so")],
        _ => return,
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    match env::var_os("PROXYFILTER_EMBED_HOOK").map(PathBuf::from) {
        Some(dir) => {
            for (name, staged) in files {
                let source = dir.join(name);
                println!("cargo:rerun-if-changed={}", source.display());
                fs::copy(&source, out.join(staged))
                    .unwrap_or_else(|err| panic!("cannot read {}: {err}", source.display()));
            }
        }
        None if target == "linux" => build_linux_hook(&out),
        None => return,
    }
    println!("cargo:rustc-cfg=proxyfilter_embedded_hook");
}

/// Compile `proxyfilter-hook` for the target into its own build directory, so
/// the outer Cargo's lock is not waited on.
fn build_linux_hook(out: &Path) {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let crates = manifest.parent().expect("the engine sits in crates/");
    for source in ["proxyfilter-hook/src", "proxyfilter-hook/Cargo.toml"] {
        println!("cargo:rerun-if-changed={}", crates.join(source).display());
    }
    let target = env::var("TARGET").expect("set by Cargo");
    let build = out.join("hook-build");
    let status = Command::new(env::var_os("CARGO").expect("set by Cargo"))
        .args([
            "build",
            "--locked",
            "--release",
            "--package",
            "proxyfilter-hook",
        ])
        .arg("--manifest-path")
        .arg(crates.join("proxyfilter-hook/Cargo.toml"))
        .arg("--target")
        .arg(&target)
        .arg("--target-dir")
        .arg(&build)
        // Clippy wraps the outer build; the library only needs compiling.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("cannot start Cargo for the injection library");
    assert!(status.success(), "building libproxyfilter_hook.so failed");
    let built = build.join(target).join("release/libproxyfilter_hook.so");
    fs::copy(&built, out.join("hook_linux.so"))
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", built.display()));
}

/// NT KERNEL's WinpkFilter installer, carried by the Windows programs that
/// embed their drivers: `PROXYFILTER_EMBED_NDIS` names the verified `.msi` for
/// the target's architecture. The program checks its SHA-256 before running it.
fn embed_ndis() {
    println!("cargo:rerun-if-env-changed=PROXYFILTER_EMBED_NDIS");
    println!("cargo:rustc-check-cfg=cfg(proxyfilter_embedded_ndis)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(source) = env::var_os("PROXYFILTER_EMBED_NDIS").map(PathBuf::from) else {
        return;
    };
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    fs::copy(&source, out.join("embedded_winpkfilter.msi"))
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", source.display()));
    println!("cargo:rustc-cfg=proxyfilter_embedded_ndis");
}
