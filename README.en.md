<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**A lightweight, modern, native-Rust cross-platform desktop proxy router and transparent per-app traffic splitter**

*Built with GPUI Kit & Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> <b>English</b></a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[Screenshots](#screenshots) · [Features](#features) · [Engine Matrix](#engine-matrix) · [Download & Packaging](#download--packaging) · [Build from Source](#build-from-source)

</div>

---

## Introduction

**ProxyFilterGUI 0.01** combines a native desktop window and an asynchronous routing engine. Run `proxyfilter --version` to check your copy. The source version does not imply a published release.

- A new profile selects TUN and stays stopped, so the first desktop launch opens no port. A fresh headless profile starts TUN. Use the [loopback example](agent-readme.md) for local tests.
- Starting an engine also opens the local Mixed port `127.0.0.1:8765`. If 8765 is taken, that run uses a free port from 8761–8770 and the app shows it. An unchanged old default of `127.0.0.1:17890` moves to 8765, so update clients that point at the old port.
- Unmatched requests use the default rule. Choose Block to prevent direct connections for unmatched traffic.
- Live traffic records stay in a 10 MiB memory buffer. The local diagnostic file stores only a timestamp, version, build type and event code.

---

## Screenshots

### Current interface

Real Linux windows with the Simplified Chinese UI, one light and one dark capture per page, all 2720×1720 originals (2x scale). Click an image for full size. Nodes, rules and traffic are demo data on loopback addresses. This version of the UI has not been captured on a Windows or macOS desktop yet.

#### Overview

live rates, rate chart, per-app and per-node totals, routing topology

<img src="docs/screenshots/overview-light.png" alt="Overview (light)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="Overview (dark)" width="100%" />

#### Connections

every connection by program, protocol and state

<img src="docs/screenshots/connections-light.png" alt="Connections (light)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="Connections (dark)" width="100%" />

#### Routing rules

drag to reorder, hit counts, undeletable default rule

<img src="docs/screenshots/rules-light.png" alt="Routing rules (light)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="Routing rules (dark)" width="100%" />

#### Proxies

nodes, groups, chains and latency

<img src="docs/screenshots/proxies-light.png" alt="Proxies (light)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="Proxies (dark)" width="100%" />

#### Settings

categories and search on the left

<img src="docs/screenshots/settings-light.png" alt="Settings (light)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="Settings (dark)" width="100%" />

<details>
<summary><b>Show the other pages: proxy ports, engines, advanced protection, tools</b></summary>

#### Proxy ports

independent listeners and system proxy

<img src="docs/screenshots/ports-light.png" alt="Proxy ports (light)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="Proxy ports (dark)" width="100%" />

#### Engines

dependency checks and install, available modes

<img src="docs/screenshots/engines-light.png" alt="Engines (light)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="Engines (dark)" width="100%" />

#### Advanced protection

loop detection, UDP and connection limits

<img src="docs/screenshots/protection-light.png" alt="Advanced protection (light)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="Advanced protection (dark)" width="100%" />

#### Tools

one tool per tab

<img src="docs/screenshots/tools-light.png" alt="Tools (light)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="Tools (dark)" width="100%" />

</details>

### macOS &amp; Linux previews

Each platform's window buttons and tray menu, captured on 2026-12-24.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="macOS Overview (light)" /><br />
      <sub><b>macOS light overview</b> — native traffic lights, a real window on a GitHub macOS machine</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="macOS tray menu" /><br />
      <sub><b>macOS tray menu</b> — adaptive menu-bar icon · Open / Hide / Exit</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME (Mutter)" /><br />
      <sub><b>Linux Wayland · GNOME</b> — nested Mutter 46.2 window with client-side titlebar</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux KDE StatusNotifier tray" /><br />
      <sub><b>Linux KDE</b> — Plasma 5.27 desktop, tray icon and menu at the bottom right</sub>
    </td>
  </tr>
</table>

> Hardware verification for 0.01 macOS changes and Network Extension is still pending.

More Linux X11 windows: [port selection](docs/screenshots/platforms/linux-ports-select.png), [compact dark mode](docs/screenshots/platforms/linux-ports-compact-dark.png), and [requirements check](docs/screenshots/platforms/linux-requirements.png). Run `bash scripts/check-unix-desktop.sh` on either platform to test a local desktop build without packaging.

---

## Features

- **Native desktop on three platforms**
  - **Windows 11/10**: Fluent backdrop (`Auto` / `Mica` / `Mica Alt` / `Acrylic` / solid), system accent sync, UAC elevation with re-verification, background service (`ProxyFilterService`).
  - **macOS**: native traffic-light drag titlebar, auto-activation, light/dark tray icon, loopback process attribution.
  - **Linux**: StatusNotifier tray, single-instance socket wake-up, XDG data dirs, X11 HiDPI scaling.
  - **All three**: the tray icon follows the system light or dark theme, and launching again with the same data folder brings up the running window.
- **Tri-state theme & fluid motion**: `Auto` (follows system) / `Light` / `Dark`, circular ripple switch, sliding nav indicator, and page, settings-section and tab transitions (can be disabled).
- **14 languages + external JSON packs**: Simplified Chinese / Traditional Chinese / English / Spanish / German / Japanese / Korean / French / Russian / Turkish / Portuguese (Brazil) / Hebrew / Ukrainian / Arabic. The app follows the system language by default. Translations other than Chinese, English and Japanese are machine-generated and not yet proofread by native speakers. Hebrew and Arabic get right-to-left text, but the layout is not mirrored. External JSON packs are hot-loaded with English fallback; startup failures show a bilingual diagnostic window with the exact failing field.
- **Dense tables & rule engine**: virtual lists, native `.exe` icons, whole-row drag priority, one-shot process snapshots, profile manager with **TOML / JSON / Clash YAML / Proxifier PPX** import & export.
- **Adjustable layout**: drag table columns (double-click to fit) and drag dialog edges to resize; sizes are remembered.
- **Separate UDP path**: one rule can send UDP with a different action than TCP, with its own node and outbound NIC. NICs are picked from a card grid with details on hover.
- **Compact small windows**: below 900 px wide the sidebar becomes an icon rail, below 760 px toolbar buttons keep only their icons (hover for the name); the window can shrink to 560×440.
- **Import, export and moving a setup**: the nodes page imports and exports nodes; Settings → Backup and migration packs nodes, proxy groups, chains, rules, proxy ports, profiles and interface preferences into one file. Proxy passwords in that file are plain text, so keep it safe; autostart, strict mode and the system proxy are not carried over.
- **Stacked engines**: one main engine at a time, with the local Mixed port (on by default) and, on Windows, WFP firewall rules running alongside it.
- **Cleanup after a crash**: temporary routes, firewall entries and the system proxy are removed as soon as the app dies; after a reboot or power loss, at the next sign-in or launch. See [details](docs/ADVANCED_PROTECTION.md#异常退出后的清理) (Chinese).
- **Strict mode (Windows, off by default)**: blocks outbound connections that bypass routing from boot on, and lifts the block while the app runs as administrator. Use TUN to avoid leaks. Turn it off in Advanced protection or with `proxyfilter --strict-off` from an administrator terminal. See [details](docs/ADVANCED_PROTECTION.md#严格模式windows) (Chinese).
- **Install missing dependencies (Linux)**: when `iproute2`, `nftables` or the `tun` module is missing, the Engines page shows the command and installs it after the system authorization prompt.

---

## Engine Matrix

All transparent modes are **injection-free** (no DLL injection, no Winsock LSP). Main engines do not run together; the Mixed port and WFP firewall rules can stack on top:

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
| **Mixed local port + system proxy** | all | **no admin** | Loopback `HTTP` / `CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)`, optional password, one-click system proxy restored on stop |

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
