<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**輕量、現代、原生 Rust 打造的跨平台代理分流與透明接管桌面用戶端**

*以 GPUI Kit 與 Tokio 構建。*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> <b>繁體中文</b></a> ·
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

[介面預覽](#介面預覽) · [核心特性](#核心特性) · [引擎矩陣](#引擎能力矩陣) · [下載與打包](#下載與打包) · [從原始碼建置](#從原始碼建置)

</div>

---

## 簡介

**ProxyFilterGUI 0.01** 將桌面介面與非同步流量分流整合在單一原生程式中。執行 `proxyfilter --version` 可查看版本。原始碼的版本標記不代表已公開發行。

- 新設定預設選中 TUN 並保持停止，首次開啟桌面不監聽任何埠。空目錄的無視窗模式預設啟動 TUN，請用[回環範例](agent-readme.md)進行本機測試。
- 啟動引擎後同時開啟本機 Mixed 埠 `127.0.0.1:8765`。8765 被占用時本次改用 8761–8770 中空閒的埠，介面顯示實際埠號。舊設定裡沒改過的 `127.0.0.1:17890` 會移到 8765，用戶端填了舊埠號的要改過來。
- 未命中時套用預設規則。若要禁止未命中流量直接連線，請選擇阻擋。
- 即時流量記錄使用 10 MiB 記憶體緩衝區。本機診斷檔案只保留時間、版本、建置類型與事件代碼。

---

## 介面預覽

### 目前介面

Linux 實窗，簡體中文介面，每頁淺色和深色各一張，皆為 2720×1720 原圖（2 倍縮放），點圖可看原尺寸。節點、規則和流量都是本機回環位址上的示範資料。這版介面尚未在 Windows 和 macOS 桌面上截圖。

#### 流量總覽

即時速率、速率曲線、應用與節點累計、分流拓撲

<img src="docs/screenshots/overview-light.png" alt="流量總覽 (淺色)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="流量總覽 (深色)" width="100%" />

#### 連線記錄

依程式、協定、狀態查看每條連線

<img src="docs/screenshots/connections-light.png" alt="連線記錄 (淺色)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="連線記錄 (深色)" width="100%" />

#### 分流規則

拖曳排序、命中統計、不可刪除的預設規則

<img src="docs/screenshots/rules-light.png" alt="分流規則 (淺色)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="分流規則 (深色)" width="100%" />

#### 代理節點

節點、代理組、代理鏈與延遲

<img src="docs/screenshots/proxies-light.png" alt="代理節點 (淺色)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="代理節點 (深色)" width="100%" />

#### 設定

左側分類與搜尋

<img src="docs/screenshots/settings-light.png" alt="設定 (淺色)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="設定 (深色)" width="100%" />

<details>
<summary><b>展開其餘頁面：代理連接埠、代理分流引擎、進階防護、小工具</b></summary>

#### 代理連接埠

獨立監聽埠與系統代理

<img src="docs/screenshots/ports-light.png" alt="代理連接埠 (淺色)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="代理連接埠 (深色)" width="100%" />

#### 代理分流引擎

相依性檢查與安裝、可用模式

<img src="docs/screenshots/engines-light.png" alt="代理分流引擎 (淺色)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="代理分流引擎 (深色)" width="100%" />

#### 進階防護

迴圈偵測、UDP 與連線上限

<img src="docs/screenshots/protection-light.png" alt="進階防護 (淺色)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="進階防護 (深色)" width="100%" />

#### 小工具

一個標籤一個小工具

<img src="docs/screenshots/tools-light.png" alt="小工具 (淺色)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="小工具 (深色)" width="100%" />

</details>

### macOS 與 Linux 實窗預覽

各平台的視窗按鈕和托盤選單，攝於 2026-12-24。

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="macOS 流量總覽（淺色）" /><br />
      <sub><b>macOS 淺色總覽</b>（原生紅黃綠按鈕，GitHub 的 macOS 機器實窗）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="macOS 托盤選單" /><br />
      <sub><b>macOS 托盤選單</b>（自適應選單列圖示 · 開啟 / 隱藏 / 結束）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME（Mutter）" /><br />
      <sub><b>Linux Wayland · GNOME</b>（Mutter 46.2 巢狀實窗，自繪標題列）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux KDE StatusNotifier 托盤" /><br />
      <sub><b>Linux KDE</b>（Plasma 5.27 桌面，右下角是托盤圖示與選單）</sub>
    </td>
  </tr>
</table>

> macOS 最新 0.01 改動與系統擴充功能仍待實機複驗。

更多 Linux X11 實窗圖：[連接埠多選](docs/screenshots/platforms/linux-ports-select.png)、[窄視窗深色模式](docs/screenshots/platforms/linux-ports-compact-dark.png)與[相依性檢查](docs/screenshots/platforms/linux-requirements.png)。兩個平台均可執行 `bash scripts/check-unix-desktop.sh` 驗證本機建置，不會打包。

---

## 核心特性

- **原生三端桌面體驗**：Windows 11/10（Fluent 磨砂材質、系統強調色、UAC 提權二次驗證、背景服務）、macOS（原生紅黃綠標題列、選單列明暗托盤圖示）、Linux（StatusNotifier 托盤、單一實例喚醒、XDG 目錄、X11 HiDPI）。
- **三端通用**：托盤圖示跟隨系統深淺色；同一資料目錄再次啟動時喚出既有視窗。
- **三態主題與流暢動效**：`Auto` / `Light` / `Dark`，圓形漣漪擴散切換、導覽滑塊，以及頁面、設定分區和分頁的轉場（可於設定關閉）。
- **14 種介面語言與外部 JSON 語言包**：簡體中文 / 繁體中文 / English / Español / Deutsch / 日本語 / 한국어 / Français / Русский / Türkçe / Português (Brasil) / עברית / Українська / العربية，預設跟隨系統語言。中、英、日以外的譯文為機器產生，尚未經母語使用者校對；希伯來語與阿拉伯語只處理文字方向，版面不鏡像。外部語言包熱載入並以英文保底；啟動失敗時彈出雙語診斷視窗並標明具體出錯欄位。
- **緊湊表格與規則引擎**：虛擬清單、原生 `.exe` 圖示、整列拖曳調整優先順序、一次性程序快照、設定檔管理支援 **TOML / JSON / Clash YAML / Proxifier PPX** 匯入匯出。
- **版面可調**：表格欄寬可拖曳、雙擊貼合內容，對話框可拖曳邊角改大小，大小會記住。
- **UDP 獨立分流**：同一條規則裡 UDP 可走和 TCP 不同的動作，並單獨選節點與出口網卡；網卡以卡片選擇，懸停看詳情。
- **小視窗自動精簡**：寬度低於 900 時側欄收成圖示列，低於 760 時工具按鈕只留圖示（游標停留看名稱），最小可縮到 560×440。
- **匯入匯出與整機搬移**：節點頁可直接匯入、匯出節點；「設定 → 備份與搬移」把節點、代理群組、代理鏈、規則、代理埠、設定檔和介面偏好打包成一個檔案。檔案裡的代理密碼是明文，請妥善保管；開機自啟、嚴格模式和系統代理不隨檔案搬移。
- **引擎疊加**：主引擎一次選一個，本機 Mixed 埠（預設開）與 Windows 的 WFP 防火牆規則可一起執行。
- **異常結束自動清理**：當機或強制結束後立即撤銷暫時路由、防火牆項目與系統代理；重新開機或斷電後於下次登入或下次開啟時清理。詳見[說明](docs/ADVANCED_PROTECTION.md#异常退出后的清理)（簡中）。
- **嚴格模式（Windows，預設關閉）**：從開機起阻擋未經分流的對外連線，本程式以系統管理員執行時暫時放行。要避免外洩請搭配 TUN。可在「進階防護」頁或以系統管理員執行 `proxyfilter --strict-off` 關閉。詳見[說明](docs/ADVANCED_PROTECTION.md#严格模式windows)（簡中）。
- **缺相依套件時授權安裝（Linux）**：缺少 `iproute2`、`nftables` 或 `tun` 模組時，引擎頁會列出指令，經系統授權後安裝。

---

## 引擎能力矩陣

所有透明接管模式均**不注入第三方程序**。主引擎之間不能同時執行，Mixed 埠與 WFP 防火牆規則可以疊加：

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
| **Mixed 本機埠 + 系統代理** | 全平台 | **免管理員** | 回環 `HTTP` / `CONNECT` / `SOCKS5` / `SOCKS4(a)`，可設密碼，停止時自動還原系統代理 |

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
