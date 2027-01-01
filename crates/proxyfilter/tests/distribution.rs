//! The CLI guide and the raw, platform-specific update assets must reach users.

const LISTING_NEEDS: &str = "needs: [release-windows-setup, release-unix, check-windows7-setup, upgrade, portable, dataplane, desktop, unix-desktop]";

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
fn every_package_carries_the_third_party_notices() {
    let name = "THIRD-PARTY-NOTICES.txt";
    for script in [
        include_str!("../../../installer/build.ps1"),
        include_str!("../../../installer/build-win7.sh"),
        include_str!("../../../installer/build-unix.sh"),
        include_str!("../../../installer/unix/rpm/proxyfiltergui.spec"),
        include_str!("../../../installer/ProxyFilterGUI.nsi"),
    ] {
        assert!(script.contains(name));
    }
}

#[test]
fn windows_packaging_ships_the_guide_and_removes_only_its_own_copy() {
    let setup = include_str!("../../../installer/ProxyFilterGUI.nsi");
    // The guide arrives with whichever payload is installed; both builds stage it.
    assert!(setup.contains(r#"File /r "${${DEFINE}}\*.*""#));
    let win7 = include_str!("../../../installer/build-win7.sh");
    assert!(win7.contains(r#"cp "$root/agent-readme.md""#));
    assert!(setup.contains(r#"Delete "${DIR}\agent-readme.md""#));
    assert!(setup.contains(r#"!insertmacro DeleteProgramFiles "$INSTDIR""#));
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
    let (build, _) = release.split_once("  publish:\n").unwrap();
    for text in [
        "arch: x64",
        "arch: arm64",
        "target: linux-x64",
        "target: linux-arm64",
        "target: macos-x64",
        "target: macos-arm64",
        "SHA256SUMS.txt",
        "fetch-appimage-tools.sh",
        "--appimage-tool",
        ".AppImage",
    ] {
        assert!(build.contains(text), "missing {text}");
    }
    for text in ["--notarize", "codesign", "signtool", "softprops/"] {
        assert!(!release.contains(text), "release must not use {text}");
    }
    // Packaging never talks to Releases; only the publish job does.
    assert!(!build.contains("gh release"));
    // Windows offers the installer and, unchanged, the four portable copies it
    // is made of, each as a ZIP and as a single file. The artifacts that carry
    // them between jobs are not left on the run page.
    assert!(!build.contains("name: proxyfilter-windows-${{"));
    assert!(build.contains("name: windows-part-${{ matrix.arch }}"));
    assert!(build.contains("name: windows-part-win7-${{ matrix.arch }}"));
    assert!(build.contains(r#"startswith("windows-part-")"#));
    // Every file of the release is its own download, not wrapped in a zip, and
    // the last job uploads them all: after a re-run the run page lists only
    // that attempt's uploads.
    let (packaging, last) = build.split_once("  checksums:\n").unwrap();
    assert!(!packaging.contains("archive: false"));
    assert_eq!(last.matches("archive: false,").count(), 32);
    let mut files = vec!["windows-setup.exe".to_owned()];
    for arch in ["x86", "x64"] {
        files.push(format!("windows7-{arch}-setup.exe"));
    }
    for end in ["zip", "exe"] {
        for arch in ["x64", "arm64"] {
            files.push(format!("windows-{arch}-portable.{end}"));
        }
        for arch in ["x64", "x86"] {
            files.push(format!("windows7-{arch}-web-portable.{end}"));
        }
    }
    for arch in ["x64", "arm64"] {
        for end in [".deb", ".rpm", ".AppImage", "-portable.tar.gz", "-portable"] {
            files.push(format!("linux-{arch}{end}"));
        }
        for end in [".pkg", ".dmg", "-portable.zip", "-portable"] {
            files.push(format!("macos-{arch}{end}"));
        }
    }
    for file in files {
        let step = format!("path: 'dist/ProxyFilterGUI-*-{file}'");
        assert!(last.contains(&step), "not listed: {file}");
    }
    // The macOS portable copy is a .zip and must reach the Release as one.
    assert_eq!(workflow.matches("skip-decompress: true").count(), 1);
}

#[test]
fn windows7_browser_installers_pin_the_browser_and_are_checked_before_listing() {
    let build = include_str!("../../../installer/build-win7-setup.sh");
    let notices = include_str!("../../../third-party/components.toml");
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    let nsis = include_str!("../../../installer/ProxyFilterGUI.nsi");
    let shell = include_str!("../src/shell.rs");
    // One browser release, checked by checksum, and named in the notices.
    let version = build
        .lines()
        .find_map(|line| line.strip_prefix("browser_version="))
        .unwrap();
    assert!(notices.contains(&format!("version = \"{version}\"")));
    assert_eq!(build.matches("sha256=").count(), 2);
    assert!(build.contains("sha256sum -c -"));
    // The installer removes only a browser folder it marked itself.
    assert!(build.contains("proxyfilter-bundled.txt"));
    assert!(nsis.contains("${DIR}\\browser\\proxyfilter-bundled.txt"));
    // The bundled browser reaches this computer only.
    assert!(shell.contains("--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1"));
    // Both installers are installed and checked before any file is listed.
    assert!(workflow.contains(LISTING_NEEDS));
    assert!(workflow.contains("./installer/check-win7-browser.ps1"));
}

#[test]
fn only_the_last_job_publishes_and_only_after_every_check() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    let (_, draft) = workflow.split_once("  publish:\n").unwrap();
    assert!(workflow.contains("tags: ['v*']"));
    assert!(!workflow.contains("pull_request"));
    assert!(workflow.contains("branches: [main]"));
    assert!(draft.contains("needs.plan.outputs.publish == 'true'"));
    assert!(draft.contains("success()"));
    assert!(draft.contains("needs: [plan, checksums]"));
    assert!(draft.contains("gh release create"));
    assert!(draft.contains("--draft"));
    assert!(draft.contains("--verify-tag"));
    // It is published only after GitHub holds exactly the checked files.
    let (upload, publish) = draft.split_once("gh release edit").unwrap();
    assert!(upload.contains("sha256sum -c --strict SHA256SUMS.txt"));
    assert!(upload.contains(".digest"));
    assert!(publish.contains("--draft=false"));
    assert!(!draft.contains("softprops/"));
    // Write access exists only in the publish job, never in testing or packaging.
    assert_eq!(workflow.matches("contents: write").count(), 1);
    assert!(draft.contains("contents: write"));
}

#[test]
fn appimage_tools_are_pinned_and_checked_before_use() {
    let fetch = include_str!("../../../installer/unix/fetch-appimage-tools.sh");
    assert!(fetch.contains("appimagetool/releases/download/$TOOL_VERSION/"));
    assert!(fetch.contains("type2-runtime/releases/download/$RUNTIME_VERSION/"));
    assert!(fetch.contains("checksum mismatch"));
    assert_eq!(
        fetch
            .lines()
            .filter(|line| line.split_once('=').is_some_and(|(key, value)| {
                key.ends_with("_X64") || key.ends_with("_ARM64")
            } && value.len() == 64))
            .count(),
        4
    );
    let build = include_str!("../../../installer/build-unix.sh");
    assert!(build.contains(r#""$out/$app-$version-linux-$arch.AppImage""#));
    assert!(build.contains("--runtime-file"));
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
    // Packaging runs beside the checks; the job that lists the downloads, and
    // so the draft Release after it, waits for every one of them.
    assert!(release.contains(LISTING_NEEDS));
    // The optimized program is built once and checked where it is packaged.
    assert!(unix.contains("release: ${{ needs.plan.outputs.package != 'true' }}"));
    let (_, package) = release.split_once("  release-unix:\n").unwrap();
    let (package, _) = package.split_once("  checksums:\n").unwrap();
    for check in [
        "scripts/check-elf.py",
        "lipo \"$binary\" -verify_arch",
        "scripts/check-build-metadata.py --binary",
        "scripts/check-proxy-ports.py",
    ] {
        assert!(
            package.contains(check),
            "shipped binary not checked: {check}"
        );
    }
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
fn data_plane_checks_only_run_tests_in_namespaces() {
    for workflow in [
        include_str!("../../../.github/workflows/ci.yml"),
        include_str!("../../../.github/workflows/pr-full.yml"),
    ] {
        let (_, job) = workflow
            .split_once("  dataplane:\n")
            .expect("data-plane job");
        let (job, _) = job.split_once("\n  desktop:\n").unwrap();
        assert!(job.contains("scripts/netns/run-all.sh"));
        assert!(!job.contains("upload-artifact"));
        assert!(!job.contains("contents: write"));
    }
    let run = include_str!("../../../scripts/netns/run-all.sh");
    assert!(run.contains("redirect-test.sh") && run.contains("route-exits.sh"));
}

#[test]
fn manually_dispatched_build_includes_the_packaged_guide() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    assert!(workflow.contains("agent-readme.md"));
    let plan = include_str!("../../../scripts/release-plan.sh");
    assert!(workflow.contains("MODE: ${{ inputs.mode }}"));
    assert!(plan.contains(r#"[ "${MODE:-test}" = build ]"#));
    assert!(workflow.contains("workflow_dispatch:"));
    let (before, _) = workflow.split_once("  publish:\n").unwrap();
    assert!(!before.contains("contents: write"));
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

#[test]
fn windows_installer_checks_itself_the_system_and_speaks_every_language() {
    let nsis = include_str!("../../../installer/ProxyFilterGUI.nsi");
    // A damaged download must stop, even when /NCRC is passed.
    assert!(nsis.contains("CRCCheck force"));
    // Every program carries the same page; the compression window has to reach
    // from one copy to the next, or the installer stores each of them.
    assert!(nsis.contains("\nSetCompressorDictSize 64"));
    // The window needs Windows 10 1803; older systems are told why.
    assert!(nsis.contains("!define GUI_MIN_BUILD 17134"));
    // Windows 7 and later install something; the installer picks what runs.
    assert!(nsis.contains("${IfNot} ${AtLeastBuild} 7600"));
    for payload in ["gui-x64", "gui-arm64", "cli-x64", "cli-x86"] {
        assert!(
            nsis.contains(&format!("!insertmacro InstallPayload \"{payload}\"")),
            "{payload} is never installed"
        );
    }
    assert!(nsis.contains("!insertmacro MUI_LANGDLL_DISPLAY"));
    assert!(nsis.contains("!insertmacro MUI_UNGETLANGUAGE"));
    // The dialog itself is in the language it preselects.
    assert!(nsis.contains("!define MUI_LANGDLL_WINDOWTITLE \"$LangTitle\""));
    assert!(nsis.contains("!define MUI_LANGDLL_INFO \"$LangInfo\""));
    assert!(nsis.contains("StrCpy $LangInfo \"$(LANGDLL_INFO)\""));
    // Hong Kong and Macao read Traditional Chinese; NSIS alone picks Simplified.
    assert!(nsis.contains("${If} $0 == 3076"));
    assert!(nsis.contains("${OrIf} $0 == 5124"));
    assert!(nsis.contains("StrCpy $LANGUAGE ${LANG_TRADCHINESE}"));
    assert_eq!(
        nsis.matches("!insertmacro PrepareLanguageDialog").count(),
        2
    );
    // NSIS switches to the chosen language only after .onInit, so the notice
    // for old Windows waits until the window is being built.
    assert!(nsis.contains("!define MUI_CUSTOMFUNCTION_GUIINIT OldWindowsNotice"));
    let languages = nsis.matches("!insertmacro MUI_LANGUAGE ").count();
    assert_eq!(languages, 14);
    let mut strings = std::collections::BTreeMap::<&str, usize>::new();
    for line in nsis.lines() {
        if let Some(rest) = line.strip_prefix("LangString ") {
            *strings
                .entry(rest.split_whitespace().next().unwrap())
                .or_default() += 1;
        }
    }
    for (name, count) in strings {
        assert_eq!(count, languages, "{name} is not translated everywhere");
    }
}

#[test]
fn windows_installer_closes_a_running_copy_through_the_program() {
    let nsis = include_str!("../../../installer/ProxyFilterGUI.nsi");
    let quit = include_str!("../src/quit.rs");
    // The installer and the program agree on the command.
    assert!(quit.contains("\"--quit-installed\""));
    assert!(nsis.contains("--quit-installed"));
    // Both ways in close the copy instead of only refusing.
    assert!(nsis.contains("Call CloseBeforeInstall"));
    assert_eq!(
        nsis.matches("!insertmacro CloseRunning \"$INSTDIR\"")
            .count(),
        2
    );
    // Ending by name would also end other copies and the cleanup watcher.
    assert!(!nsis.to_lowercase().contains("taskkill"));
    // A silent run never raises an administrator prompt.
    assert!(nsis.contains("${AndIfNot} ${Silent}\n      ; A copy run as administrator"));
}

#[test]
fn windows7_build_is_checked_and_ships_inside_the_one_installer() {
    let build = include_str!("../../../installer/build-win7.sh");
    assert!(build.contains("--no-default-features"));
    assert!(build.contains("x86_64-win7-windows-gnu"));
    assert!(build.contains("i686-win7-windows-gnu"));
    assert!(build.contains("check-win7-imports.sh"));
    // Old Windows shows the interface in a browser, so the page goes along.
    assert!(build.contains("--features web-shell"));
    assert!(build.contains("PF_WEB_BUNDLE"));
    let check = include_str!("../../../installer/check-win7-imports.sh");
    for newer in [
        "ProcessPrng",
        "WaitOnAddress",
        "GetSystemTimePreciseAsFileTime",
    ] {
        assert!(check.contains(newer), "missing {newer}");
    }
    let setup = include_str!("../../../installer/build-setup.sh");
    for package in [
        "windows-x64-portable.zip",
        "windows-arm64-portable.zip",
        "windows7-$arch-web-portable",
    ] {
        assert!(setup.contains(package), "installer misses {package}");
    }
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    // One Windows installer is published, not one per architecture.
    assert!(workflow.contains("ProxyFilterGUI-$v-windows-setup.exe"));
    assert!(!workflow.contains("windows-$arch-setup.exe"));
    assert!(workflow.contains("needs: [release, release-windows7]"));
    assert!(workflow.contains(LISTING_NEEDS));
}

// `bash -p <file>` runs the file, so bash itself stands in for objdump and the
// "executable" is a script that prints an import table.
#[cfg(unix)]
#[test]
fn windows7_import_check_reads_every_row() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../installer/check-win7-imports.sh"
    );
    let dir = std::env::temp_dir().join(format!("pf-win7-imports-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let passes = |name: &str, rows: &str| {
        let table =
            format!("\tDLL Name: KERNEL32.dll\n\tvma:  Hint/Ord Member-Name Bound-To\n{rows}\n\n");
        let file = dir.join(name);
        std::fs::write(&file, format!("cat <<'EOF'\n{table}EOF\n")).unwrap();
        std::process::Command::new("bash")
            .args([script, "bash"])
            .arg(file)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(passes("plain", "\t11f85b8\t    1  Sleep"));
    assert!(passes("padded", "\t  1a2b4\t    1  Sleep"));
    let newer = "\t11f85b8\t    1  Sleep\n\t  1a2b4\t    2  ProcessPrng";
    assert!(!passes("newer", newer));
    assert!(!passes("ordinal", "\t11f85b8\t   23  <none>"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn windows7_programs_are_built_without_native_thread_storage() {
    // The linker on the build machine is too old for it: the program would die
    // on a real Windows 7 as it starts.
    let build = include_str!("../../../installer/build-win7.sh");
    assert!(build.contains("%gs:0x58|%fs:0x2c"));
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    let pin = "PROXYFILTER_WIN7_TOOLCHAIN: nightly-2026-09-01";
    assert!(workflow.contains(pin));
    assert!(build.contains("PROXYFILTER_WIN7_TOOLCHAIN:-nightly-2026-09-01}"));
}

#[test]
fn windows_programs_carry_an_icon_every_windows_can_draw() {
    // Explorer, shortcuts and download lists show a blank page for small sizes
    // stored as PNG; only the 256-pixel one may be.
    let ico: &[u8] = include_bytes!("../resources/icons/icon.ico");
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    let mut sizes = Vec::new();
    for entry in 0..count {
        let at = 6 + 16 * entry;
        let side = match ico[at] {
            0 => 256,
            side => u32::from(side),
        };
        let png = ico[number(at + 12)..].starts_with(b"\x89PNG");
        assert_eq!(png, side == 256, "{side} pixels");
        sizes.push(side);
    }
    for side in [16, 32, 48, 256] {
        assert!(sizes.contains(&side), "no {side}-pixel icon");
    }
    // MinGW builds have no rc.exe; without windres they shipped with no icon.
    let script = include_str!("../build.rs");
    assert!(script.contains("-w64-mingw32-windres"));
    let build = include_str!("../../../installer/build-win7.sh");
    assert!(build.contains("has no icon resource"));
    // The release job looks into the programs it packs and the installer it made.
    let setup = include_str!("../../../installer/build-setup.sh");
    assert_eq!(setup.matches("check-windows-icon.py").count(), 2);
}

#[test]
fn an_install_over_an_older_one_replaces_the_program_and_keeps_the_data() {
    let nsis = include_str!("../../../installer/ProxyFilterGUI.nsi");
    assert!(nsis.contains("Call RemovePreviousVersion"));
    assert!(nsis.contains("Call RefreshBootService"));
    // The data folder is removed in one place only: a box of the uninstaller
    // that starts unticked, so a silent uninstall never removes it.
    let data = r#"RMDir /r "$LOCALAPPDATA\ProxyFilterGUI""#;
    assert_eq!(nsis.matches(data).count(), 1);
    let (_, rest) = nsis
        .split_once("Section /o \"un.$(UN_DATA)\"")
        .expect("an unticked section");
    let (section, _) = rest.split_once("SectionEnd").unwrap();
    assert!(section.contains(data));
    assert!(nsis.contains("!insertmacro MUI_UNPAGE_COMPONENTS"));
    // Over an installed copy there is one question, and updates ask none.
    assert!(nsis.contains("Page custom MaintenancePage MaintenanceLeave"));
    assert!(nsis.contains("\"/UPDATE\""));
    // Both shortcuts start ticked on a first install.
    assert!(!nsis.contains("Section /o \"$(SEC_"));

    // The Unix packages close the program and update its service the same way.
    let service = include_str!("../src/service.rs");
    assert!(service.contains("\"--refresh-boot-service\""));
    for script in [
        nsis,
        include_str!("../../../installer/unix/linux/package.sh"),
        include_str!("../../../installer/unix/macos/postinstall"),
    ] {
        assert!(script.contains("--refresh-boot-service"));
    }
    let components = include_str!("../../../installer/unix/macos/component.plist");
    for key in ["BundleIsRelocatable", "BundleIsVersionChecked"] {
        let (_, rest) = components.split_once(&format!("<key>{key}</key>")).unwrap();
        assert!(rest.trim_start().starts_with("<false/>"), "{key}");
    }
}

// The release page cuts long notes short and installed copies show them from
// the top, so Chinese and the table of downloads lead; English folds below.
#[test]
fn release_notes_lead_with_chinese_and_link_every_download() {
    let manifest = include_str!("../../../Cargo.toml");
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("display-version = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap();
    let path = format!(
        "{}/../../docs/releases/v{version}.md",
        env!("CARGO_MANIFEST_DIR")
    );
    // Without this file the version is not released.
    let Ok(notes) = std::fs::read_to_string(path) else {
        return;
    };
    let at = |text: &str| notes.find(text).unwrap_or_else(|| panic!("missing {text}"));
    assert!(at("### 一般下载哪个") < at("### 更新内容"));
    assert!(at("### 更新内容") < at("<details>"));
    let chinese = &notes[..at("<details>")];
    let mut files = vec!["windows-setup.exe".to_owned()];
    for arch in ["x86", "x64"] {
        files.push(format!("windows7-{arch}-setup.exe"));
        files.push(format!("windows7-{arch}-web-portable.zip"));
        files.push(format!("windows7-{arch}-web-portable.exe"));
    }
    for arch in ["x64", "arm64"] {
        files.push(format!("windows-{arch}-portable.zip"));
        files.push(format!("windows-{arch}-portable.exe"));
        for end in [".deb", ".rpm", ".AppImage", "-portable.tar.gz", "-portable"] {
            files.push(format!("linux-{arch}{end}"));
        }
        for end in [".pkg", ".dmg", "-portable.zip", "-portable"] {
            files.push(format!("macos-{arch}{end}"));
        }
    }
    assert_eq!(files.len(), 29);
    let base = format!("releases/download/v{version}");
    for file in files {
        let link = format!("{base}/ProxyFilterGUI-{version}-{file})");
        assert!(chinese.contains(&link), "not linked: {file}");
    }
    assert!(chinese.contains(&format!("{base}/SHA256SUMS.txt)")));
}

#[cfg(unix)]
#[test]
fn a_version_is_released_once_and_only_when_it_is_ready() {
    use std::os::unix::fs::PermissionsExt;
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/release-plan.sh");
    let dir = std::env::temp_dir().join(format!("pf-release-plan-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("docs/releases")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "version = \"0.0.3\"\ndisplay-version = \"0.03\"\n",
    )
    .unwrap();
    // A stand-in for `gh` that answers with the tags and releases of the case.
    let gh = dir.join("gh");
    std::fs::write(
        &gh,
        "#!/bin/sh\ncase \"$2\" in *matching-refs*) printf '%s\\n' \"$TAGS\";; *) printf '%s\\n' \"$RELEASES\";; esac\n",
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let plan = |event: &str, git_ref: &str, tags: &str, releases: &str| {
        let output = dir.join("output");
        std::fs::write(&output, "").unwrap();
        let status = std::process::Command::new("bash")
            .arg(script)
            .current_dir(&dir)
            .env("PATH", &path)
            .env("GITHUB_OUTPUT", &output)
            .env("EVENT", event)
            .env("REF", git_ref)
            .env("REPO", "owner/name")
            .env("MODE", "build")
            .env("TAGS", tags)
            .env("RELEASES", releases)
            .output()
            .unwrap()
            .status;
        status
            .success()
            .then(|| std::fs::read_to_string(&output).unwrap())
    };
    let main =
        |tags: &str, releases: &str| plan("push", "refs/heads/main", tags, releases).unwrap();
    let released = "v0.02\nv0.01";

    // No release text yet: nothing happens.
    assert!(main("", released).contains("publish=false"));
    std::fs::write(dir.join("docs/releases/v0.03.md"), "notes").unwrap();
    let ready = main("", released);
    assert!(ready.contains("publish=true") && ready.contains("check=true"));
    assert!(ready.contains("tag=v0.03") && ready.contains("previous=v0.02"));
    // Already tagged, or older than what is out: never again.
    assert!(main("refs/tags/v0.03", released).contains("publish=false"));
    assert!(main("", "v0.04").contains("publish=false"));
    // A test build checks and packages, and publishes nothing from any ref.
    for git_ref in ["refs/heads/main", "refs/tags/v0.03"] {
        let build = plan("workflow_dispatch", git_ref, "", released).unwrap();
        assert!(build.contains("package=true") && build.contains("publish=false"));
    }
    // A pushed tag must match the version.
    let tag = |name: &str| plan("push", &format!("refs/tags/{name}"), "", released);
    assert!(tag("v0.03").unwrap().contains("prerelease=false"));
    assert!(tag("v0.03-rc1").unwrap().contains("prerelease=true"));
    assert!(tag("v0.04").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
