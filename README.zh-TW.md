<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**輕量、現代、原生 Rust 打造的跨平台代理分流與透明接管桌面用戶端**

*以 GPUI Kit 與 Tokio 構建。*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> <b>繁體中文</b></a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%200.8-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[介面預覽](#介面預覽) · [核心特性](#核心特性) · [引擎矩陣](#引擎能力矩陣) · [下載與打包](#下載與打包) · [從原始碼建置](#從原始碼建置)

</div>

---

## 簡介

**ProxyFilterGUI 0.01** 將桌面介面與非同步流量分流整合在單一原生程式中。執行 `proxyfilter --version` 可查看版本。原始碼的版本標記不代表已公開發行。

- 桌面預設不開啟監聽埠。空目錄的無視窗模式預設啟動 TUN，請用[回環範例](agent-readme.md)進行本機測試。
- 未命中時套用預設規則。若要禁止未命中流量直接連線，請選擇阻擋。
- 即時流量記錄使用 10 MiB 記憶體緩衝區。本機診斷檔案只保留時間、版本、建置類型與事件代碼。

---

## 介面預覽

### Windows 實機截圖（含即時範例流量）

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-dark.png" alt="流量總覽（深色）" /><br />
      <sub><b>深色 · 流量總覽</b>（即時速率、雙線曲線、應用/節點累計與分流拓撲）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-light.png" alt="流量總覽（淺色）" /><br />
      <sub><b>淺色 · 流量總覽</b>（自適應日間主題與側邊欄迷你流量圖）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/connections-dark.png" alt="連線記錄" /><br />
      <sub><b>連線記錄</b>（緊湊表格：程序、目標、命中規則、去向與流量）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/rules-dark.png" alt="分流規則" /><br />
      <sub><b>分流規則</b>（整列拖曳排序、不可刪預設規則、命中計數）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/proxies-dark.png" alt="代理節點與代理組" /><br />
      <sub><b>代理節點與代理組</b>（HTTP CONNECT / SOCKS5、自動選路、故障轉移、負載均衡）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/engines-dark.png" alt="代理分流引擎" /><br />
      <sub><b>代理分流引擎</b>（<code>wintun.dll</code> / <code>WinDivert</code> 就緒檢測與接管層級）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/protection-dark.png" alt="進階防護" /><br />
      <sub><b>進階防護</b>（連線/DNS 防環、代理核心自繞過、UDP/QUIC 策略）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-dark.png" alt="設定" /><br />
      <sub><b>設定</b>（三態主題漣漪切換、Mica 材質、多語言、純記憶體日誌）</sub>
    </td>
  </tr>
</table>

### macOS 實窗截圖（PR #2 托盤與雙主題總覽）

> 以下 5 張為 PR #2 在隔離目錄 + 迴環連接埠錄製的 macOS 實窗截圖；0.01 最新改動與系統擴充功能仍待 macOS 實機複驗。

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-dark.png" alt="macOS 流量總覽（深色）" /><br />
      <sub><b>深色總覽</b>（原生紅黃綠按鈕、自適應標誌與底部迷你流量區）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-light.png" alt="macOS 流量總覽（淺色）" /><br />
      <sub><b>淺色總覽</b>（頂部對齊橫帶與亮色側欄）</sub>
    </td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-dark-menubar.png" alt="macOS 深色選單列圖示" /><br />
      <sub><b>深色選單列圖示</b>（淺底自適應）</sub>
    </td>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-light-menubar.png" alt="macOS 淺色選單列圖示" /><br />
      <sub><b>淺色選單列圖示</b>（深底自適應）</sub>
    </td>
    <td width="34%" align="center">
      <img src="docs/acceptance/macos-tray/tray-menu.png" alt="macOS 托盤選單" /><br />
      <sub><b>托盤三項選單</b>（開啟 / 隱藏 / 結束）</sub>
    </td>
  </tr>
</table>

### Linux 桌面實窗截圖

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-overview.png" alt="Linux KDE 流量總覽" /><br />
      <sub><b>KDE Plasma 總覽</b>（獨立桌面工作階段）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-wayland-gnome-mutter.png" alt="Linux Wayland GNOME（Mutter）" /><br />
      <sub><b>Wayland · GNOME（Mutter 46.2，巢狀）</b>（自繪標題列與三鍵）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-x11-xfwm4-compositor.png" alt="Linux X11 Xfwm4 合成器視窗" /><br />
      <sub><b>X11 · Xfwm4（開啟合成器）</b>（用戶端邊框與陰影）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-tray.png" alt="Linux KDE StatusNotifier 托盤" /><br />
      <sub><b>KDE StatusNotifier 托盤</b>（圖示與選單）</sub>
    </td>
  </tr>
</table>

更多 0.01 獨立 X11 畫面：[連接埠多選](docs/acceptance/linux-001-ports.png)、[窄視窗深色模式](docs/acceptance/linux-001-ports-compact.png)與[相依性檢查](docs/acceptance/linux-001-requirements.png)。兩個平台均可執行 `bash scripts/check-unix-desktop.sh` 驗證本機建置，不會打包。

---

## 核心特性

- **原生三端桌面體驗**：Windows 11/10（Fluent 磨砂材質、系統強調色、UAC 提權二次驗證、背景服務）、macOS（原生紅黃綠標題列、選單列明暗托盤圖示）、Linux（StatusNotifier 托盤、單一實例喚醒、XDG 目錄、X11 HiDPI）。
- **三態主題與流暢動效**：`Auto` / `Light` / `Dark`，圓形漣漪擴散切換、導覽滑塊與頁面轉場（可於設定關閉）。
- **四語言與外部 JSON 語言包**：簡體中文 / 繁體中文 / English / 日本語，首次啟動依系統語言，外部語言包熱載入並以英文保底；啟動失敗時彈出雙語診斷視窗並標明具體出錯欄位。
- **緊湊表格與規則引擎**：虛擬清單、原生 `.exe` 圖示、整列拖曳調整優先順序、一次性程序快照、設定檔管理支援 **TOML / JSON / Clash YAML / Proxifier PPX** 匯入匯出。

---

## 引擎能力矩陣

所有透明接管模式均**不注入第三方程序**：

| 引擎 | 平台 | 前置條件 | 說明 |
| :--- | :--- | :--- | :--- |
| **TUN 虛擬網卡** | Win / Linux / macOS | 管理員 / root；Win 需簽章 `wintun.dll` | 預設推薦：雙棧 TCP/UDP 全應用接管 |
| **WinDivert 攔截** | Windows | 管理員 + `WinDivert` | 無鎖埠位圖 + NAT 中繼 |
| **WFP Callout 重新導向** | Windows | 管理員 + 簽章驅動 | 核心層導向回環埠並帶程序歸屬 |
| **nftables 按程式重新導向** | Linux | root + `nft` + `iproute2` | 獨立表，停止後自動清理 |
| **eBPF 連線鉤子** | Linux | root + cgroup v2 + 核心 5.14+ | 核心態改寫目的位址 |
| **Network Extension** | macOS | 簽章應用 | 蘋果官方按應用透明代理，免 root |
| **pf 防火牆重新導向** | macOS | root | 獨立 pf 錨點 |
| **Windows WFP 防火牆** | Windows | 管理員（免驅動） | 按應用/CIDR/埠阻斷與防洩漏 |
| **指定網卡出站** | 三端 | 管理員 / root | 零埠綁定網卡，網卡消失時可回退直連或阻斷 |
| **Mixed 本機埠 + 系統代理** | 全平台 | **免管理員** | 回環 `HTTP` / `CONNECT` / `SOCKS5`，停止時自動還原系統代理 |

---

## 下載與打包

各系統該下載哪個檔案、如何安裝，以及 macOS 首次開啟未簽章應用程式被攔截時如何放行，請見[下載與安裝](docs/INSTALL.md)。

開啟 **設定 → 關於** 即可從 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) 檢查正式版。連線失敗可輸入本次工作階段的 HTTP(S) 正向代理後重試。確認下載後可查看進度或取消。通過 SHA-256 驗證後再次確認，即可開啟安裝程式，或備份並替換可攜版，於下次啟動生效。

- Windows x64 執行 `powershell -File installer/build.ps1` 產生單一 EXE、附指南與授權的 ZIP 和 NSIS 3 安裝程式。`-PortableOnly` 可略過 NSIS。預設內嵌 Wintun 與 WinDivert，按需解壓。
- Linux 與 macOS 依照[本機打包步驟](docs/UNIX_PACKAGING.md)建立 x64、arm64 可攜版與 `.deb`、`.pkg`。Linux 另可產生 `.rpm` 與 `.AppImage`。[GitHub Actions](.github/workflows/ci.yml) 的手動 `build` 或推送 `v*` 標籤會打包全部六個目標，標籤另會上傳到草稿 Release。
- Tab 與 Shift+Tab 移動焦點，Enter 或空白鍵啟動控制項。導覽、分段選項和下載進度支援螢幕閱讀器。參見[驗收紀錄](docs/R12_WINDOW_ACCEPTANCE.md)。
- 自動化工具可先執行 `proxyfilter --help`，再閱讀隨附的 [CLI 指南](agent-readme.md)，無需 MCP 服務。`--headless` 會立即啟動引擎，空目錄預設為 TUN。


---

## 從原始碼建置

```powershell
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace --all-targets
cargo build --offline --locked --release -p proxyfilter
```

文件：[索引](docs/INDEX.md) · [架構](docs/ARCHITECTURE.md) · [引擎與分流](docs/ENGINES_AND_ROUTING.md) · [介面設計](docs/UI_DESIGN_SYSTEM.md) · [測試](docs/TESTING.md)

## 授權

本專案採用 [MIT](LICENSE) 授權。
