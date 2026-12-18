//! The CLI guide and the raw, platform-specific update assets must reach users.

#[test]
fn version_and_help_flags_do_not_create_a_data_directory_or_start_a_listener() {
    let dir = tempfile::tempdir().unwrap();
    let unused = dir.path().join("unopened");
    for flag in ["--version", "-V"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_proxyfilter"))
            .args(["--data-dir", unused.to_str().unwrap(), flag])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            format!("ProxyFilterGUI {}", env!("PF_DISPLAY_VERSION"))
        );
        assert!(output.stderr.is_empty());
        assert!(!unused.exists());
    }
    for flag in ["--help", "-h"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_proxyfilter"))
            .args(["--data-dir", unused.to_str().unwrap(), flag])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout)
            .unwrap()
            .contains("--version"));
        assert!(output.stderr.is_empty());
        assert!(!unused.exists());
    }
}

#[test]
fn windows_packaging_ships_the_guide_and_removes_only_its_own_copy() {
    let setup = include_str!("../../../installer/ProxyFilterGUI.nsi");
    assert!(setup.contains(r#"File "..\agent-readme.md""#));
    assert!(setup.contains(r#"Delete "$INSTDIR\agent-readme.md""#));
    let build = include_str!("../../../installer/build.ps1");
    assert!(build.contains("agent-readme.md"));
    assert!(build.contains("PROXYFILTER_EMBED_DRIVERS"));
    assert!(build.contains(r#"$base = "ProxyFilterGUI-$version-windows-$Arch""#));
    for asset in [
        "$base-portable.exe",
        "$base-portable.zip",
        "$base-setup.exe",
    ] {
        assert!(build.contains(asset), "missing {asset}");
    }
    assert!(build.contains("[ValidateSet('x64', 'arm64')]"));
}

#[test]
fn manual_build_packages_all_six_targets_without_signing_or_publishing() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    let (_, release) = workflow.split_once("  release:\n").unwrap();
    for text in [
        "arch: x64",
        "arch: arm64",
        "target: linux-x64",
        "target: linux-arm64",
        "target: macos-x64",
        "target: macos-arm64",
        "SHA256SUMS.txt",
    ] {
        assert!(release.contains(text), "missing {text}");
    }
    for text in [
        "--notarize",
        "codesign",
        "signtool",
        "gh release",
        "softprops/",
    ] {
        assert!(!release.contains(text), "release must not use {text}");
    }
}

#[test]
fn native_unix_checks_do_not_package_or_publish_anything() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    let (_, jobs) = workflow
        .split_once("  unix-desktop:\n")
        .expect("native Unix jobs");
    let (unix, release) = jobs.split_once("  release:\n").unwrap();
    for text in ["ubuntu-24.04-arm", "macos-15-intel", "PF_MAX_GLIBC"] {
        assert!(unix.contains(text), "missing {text}");
    }
    assert!(unix.contains("./.github/actions/check-unix-desktop"));
    assert!(!unix.contains("upload-artifact"));
    assert!(release.contains("needs: [portable, desktop, unix-desktop]"));
    let action = include_str!("../../../.github/actions/check-unix-desktop/action.yml");
    assert!(action.contains("bash scripts/check-unix-desktop.sh --release"));
    assert!(!action.contains("upload-artifact"));
    let native = include_str!("../../../scripts/check-unix-desktop.sh");
    assert!(native.contains("cargo rustc --locked") || native.contains("cargo build --locked"));
    assert!(native.contains("NetworkExtension/build.sh --check"));
    assert!(!native.contains("--notarize"));
    assert!(!native.contains("--build-only"));
}

#[test]
fn manually_dispatched_build_includes_the_packaged_guide() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    assert!(workflow.contains("agent-readme.md"));
    assert!(workflow.contains("inputs.mode == 'build'"));
    assert!(workflow.contains("workflow_dispatch:"));
    assert!(!workflow.contains("contents: write"));
}

#[test]
fn windows_build_reads_both_versions_from_the_workspace_manifest() {
    let build = include_str!("../../../installer/build.ps1");
    assert!(build.contains("[switch]$CheckOnly"));
    assert!(build.contains("cargo metadata --locked --offline --no-deps"));
    assert!(build.contains("display-version"));
    assert!(build.contains("/DNUMERIC_VERSION=$numeric"));
    for flag in ["VERSION", "NUMERIC_VERSION"] {
        assert!(build.contains(flag));
    }
    let nsis = include_str!("../../../installer/ProxyFilterGUI.nsi");
    assert!(nsis.contains("!error \"Pass VERSION from the workspace manifest\""));
    assert!(nsis.contains("VIProductVersion \"${NUMERIC_VERSION}.0\""));
}
