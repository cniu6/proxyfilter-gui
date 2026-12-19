<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**A lightweight, modern, native-Rust cross-platform desktop proxy router and transparent per-app traffic splitter**

*Built with GPUI Kit & Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> <b>English</b></a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%200.8-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Screenshots](#screenshots) · [Features](#features) · [Engine Matrix](#engine-matrix) · [Download & Packaging](#download--packaging) · [Build from Source](#build-from-source)

</div>

---

## Introduction

**ProxyFilterGUI 0.01** combines a native desktop window and an asynchronous routing engine. Run `proxyfilter --version` to check your copy. The source version does not imply a published release.

- The desktop starts with no listener enabled. A fresh headless profile selects TUN. Use the [loopback example](agent-readme.md) for local tests.
- Unmatched requests use the default rule. Choose Block to prevent direct connections for unmatched traffic.
- Live traffic records stay in a 10 MiB memory buffer. The local diagnostic file stores only a timestamp, version, build type and event code.

---

## Screenshots

### Windows (real window, live sample traffic)

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-dark.png" alt="Overview (dark)" /><br />
      <sub><b>Overview · Dark</b> — live rates, dual-line chart, per-app / per-node totals, routing topology</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-light.png" alt="Overview (light)" /><br />
      <sub><b>Overview · Light</b> — adaptive day theme and sidebar mini traffic chart</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/connections-dark.png" alt="Connections" /><br />
      <sub><b>Connections</b> — compact table with process, target, matched rule, route and bytes</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/rules-dark.png" alt="Routing rules" /><br />
      <sub><b>Routing rules</b> — whole-row drag reordering, undeletable default rule, hit bars</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/proxies-dark.png" alt="Proxies and groups" /><br />
      <sub><b>Proxies &amp; groups</b> — HTTP CONNECT / SOCKS5, auto-select, failover, load balance</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/engines-dark.png" alt="Engines" /><br />
      <sub><b>Engines</b> — <code>wintun.dll</code> / <code>WinDivert</code> readiness, port status, takeover layers</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/protection-dark.png" alt="Protection" /><br />
      <sub><b>Advanced protection</b> — loop / DNS-loop guard, proxy-core bypass, UDP/QUIC policy</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-dark.png" alt="Settings" /><br />
      <sub><b>Settings</b> — tri-state theme with ripple, Mica backdrop, languages, in-memory log</sub>
    </td>
  </tr>
</table>

### macOS Screenshots (PR #2 Tray & Dual-Theme Overview)

> Captured from PR #2 with an isolated data directory and loopback port; hardware verification for the latest 0.01 changes and Network Extension is still pending.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-dark.png" alt="macOS Overview (dark)" /><br />
      <sub><b>Dark overview</b> — traffic lights, adaptive fork mark, sidebar mini sparkline</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-light.png" alt="macOS Overview (light)" /><br />
      <sub><b>Light overview</b> — aligned title band and light sidebar</sub>
    </td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-dark-menubar.png" alt="macOS dark menu-bar icon" /><br />
      <sub><b>Dark menu bar</b> — pale adaptive tile</sub>
    </td>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-light-menubar.png" alt="macOS light menu-bar icon" /><br />
      <sub><b>Light menu bar</b> — dark adaptive tile</sub>
    </td>
    <td width="34%" align="center">
      <img src="docs/acceptance/macos-tray/tray-menu.png" alt="macOS tray menu" /><br />
      <sub><b>Tray menu</b> — Open / Hide / Exit</sub>
    </td>
  </tr>
</table>

### Linux Desktop Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-overview.png" alt="Linux KDE overview" /><br />
      <sub><b>KDE Plasma overview</b> — isolated desktop session</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-wayland-gnome-mutter.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Wayland · GNOME (Mutter 46.2, nested)</b> — client-side titlebar and window buttons</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-x11-xfwm4-compositor.png" alt="Linux X11 Xfwm4 with compositor" /><br />
      <sub><b>X11 · Xfwm4 (compositor on)</b> — client frame and shadow</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-tray.png" alt="Linux KDE StatusNotifier tray" /><br />
      <sub><b>KDE StatusNotifier tray</b> — icon and menu</sub>
    </td>
  </tr>
</table>

Additional 0.01 isolated X11 captures: [port selection](docs/acceptance/linux-001-ports.png), [compact dark mode](docs/acceptance/linux-001-ports-compact.png), and [requirements check](docs/acceptance/linux-001-requirements.png). Run `bash scripts/check-unix-desktop.sh` on either platform to test a local desktop build without packaging.

---

## Features

- **Native desktop on three platforms**
  - **Windows 11/10**: Fluent backdrop (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / solid), system accent sync, UAC elevation with re-verification, background service (`ProxyFilterService`).
  - **macOS**: native traffic-light drag titlebar, auto-activation, light/dark tray icon, loopback process attribution.
  - **Linux**: StatusNotifier tray, single-instance socket wake-up, XDG data dirs, X11 HiDPI scaling.
- **Tri-state theme & fluid motion**: `Auto` (follows system) / `Light` / `Dark`, circular ripple switch, sliding nav indicator and page transitions (can be disabled).
- **Four languages + external JSON packs**: Simplified Chinese / Traditional Chinese / English / Japanese, first launch follows the system language, external JSON packs are hot-loaded with English fallback; startup failures show a bilingual diagnostic window with the exact failing field.
- **Dense tables & rule engine**: virtual lists, native `.exe` icons, whole-row drag priority, one-shot process snapshots, profile manager with **TOML / JSON / Clash YAML / Proxifier PPX** import & export.

---

## Engine Matrix

All transparent modes are **injection-free** (no DLL injection, no Winsock LSP):

| Engine | Platform | Requirements | Notes |
| :--- | :--- | :--- | :--- |
| **TUN adapter** (`smoltcp`) | Win / Linux / macOS | admin / root; Win needs signed `wintun.dll` | Recommended: dual-stack TCP/UDP for all apps, built-in upstream bypass |
| **WinDivert intercept** | Windows | admin + `WinDivert.dll` / `WinDivert64.sys` | ProxyBridge-style lock-free port bitmap + NAT relay |
| **WFP callout redirect** | Windows | admin + signed driver | Kernel redirect to loopback with process attribution |
| **nftables per-app redirect** | Linux | root + `nft` + `iproute2` | Own `inet proxyfilter` table, auto-cleaned on stop |
| **eBPF connect hooks** | Linux | root + cgroup v2 + kernel 5.14+ | Rewrites destinations in-kernel, no firewall changes |
| **Network Extension** | macOS | signed app bundle | Apple-supported per-app transparent proxy, no root |
| **pf redirect** | macOS | root | Dedicated pf anchor + `DIOCNATLOOK` |
| **Windows WFP firewall** | Windows | admin (no extra driver) | Per-app / CIDR / port block and leak guard, auto-cleanup on exit |
| **Pinned NIC egress** | Win / Linux / macOS | admin / root | Zero-port NIC pinning, fallback-to-direct or block when the NIC disappears |
| **Mixed local port + system proxy** | all | **no admin** | Loopback `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP`, one-click system proxy restored on stop |

---

## Download & Packaging

Which file to download for your system, how to install it, and how to open the unsigned app on macOS the first time: see [Download and install](docs/INSTALL.md#english).

Open **Settings → About** to check [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) for stable versions. If GitHub is unreachable, enter an HTTP(S) forward proxy for this session and retry. Review the release, confirm the download and follow its progress. After SHA-256 verification, confirm again to open the installer or replace a portable copy with a backup. The latter takes effect on next launch.

| Platform | Build | Output |
| --- | --- | --- |
| Windows x64 | `powershell -File installer/build.ps1` | Portable EXE, ZIP with guide and licenses, and NSIS 3 installer. Use `-PortableOnly` to skip NSIS. Wintun and WinDivert are embedded by default and extracted on demand |
| Linux and macOS | [Native packaging](docs/UNIX_PACKAGING.md) | x64 and arm64 portable archives, raw update binaries, Linux `.deb`, `.rpm` and `.AppImage`, macOS `.pkg` and `.dmg` |
| GitHub Actions | [Build workflow](.github/workflows/ci.yml) | Manual `build` or a pushed `v*` tag packages all six targets (24 files) with `SHA256SUMS.txt`. A tag also uploads them to a draft Release that a maintainer publishes. Unsigned |

Use Tab or Shift+Tab to navigate and Enter or Space to activate controls. Screen reader labels cover navigation, segmented choices and update progress. See [coverage](docs/R12_WINDOW_ACCEPTANCE.md).

Agents can use `proxyfilter --help` and the bundled [CLI guide](agent-readme.md) without an MCP server. Use `--data-dir <PATH>` to isolate data. `--headless` starts the selected engine immediately, including TUN in an empty folder. The guide includes a bounded loopback example.


---

## Build from Source

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

Docs: [Index](docs/INDEX.md) · [Architecture](docs/ARCHITECTURE.md) · [Engines & routing](docs/ENGINES_AND_ROUTING.md) · [UI design system](docs/UI_DESIGN_SYSTEM.md) · [Localization & diagnostics](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [Testing](docs/TESTING.md)

## References

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge): a cross-platform tool that sends chosen apps' TCP and UDP through proxies. Its WinDivert interception and local relay on Windows, its eBPF connect hooks with an epoll relay on Linux, its port decision bitmap and its handling of large connection counts are the main reference for this project's transparent engines.
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus): another GPUI desktop app; the interface style (dense tables, overview cards, sidebar and frosted layers) follows it. See the [style study](docs/STYLE_STUDY_AND_REMAINING_WORK.md) (Chinese).

More comparisons: [proxy tool references](docs/REFERENCES.md) (Chinese).

## License

Released under the [MIT](LICENSE) license.
