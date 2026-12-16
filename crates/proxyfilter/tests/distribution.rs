//! The CLI guide and the raw, platform-specific update assets must reach users.

#[test]
fn windows_packaging_ships_the_guide_and_removes_only_its_own_copy() {
    let setup = include_str!("../../../installer/ProxyFilterGUI.nsi");
    assert!(setup.contains(r#"File "..\agent-readme.md""#));
    assert!(setup.contains(r#"Delete "$INSTDIR\agent-readme.md""#));
    let build = include_str!("../../../installer/build.ps1");
    assert!(build.contains("agent-readme.md"));
    assert!(build.contains("PROXYFILTER_EMBED_DRIVERS"));
    assert!(build.contains("windows-x64-portable.exe"));
}

#[test]
fn manually_dispatched_build_includes_the_packaged_guide() {
    let workflow = include_str!("../../../.github/workflows/ci.yml");
    assert!(workflow.contains("agent-readme.md"));
    assert!(workflow.contains("inputs.mode == 'build'"));
    assert!(workflow.contains("workflow_dispatch:"));
    assert!(!workflow.contains("contents: write"));
}
