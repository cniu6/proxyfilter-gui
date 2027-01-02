<div align="center">

<img src="../../crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### 決定每個程式的流量從哪裡出去

依程式、網域、IP 分流的桌面代理用戶端 · Windows / Linux / macOS · Rust 原生 · 預設不注入行程

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](../../LICENSE)

**[能做什麼](#能做什麼) · [快速開始](#快速開始) · [介面](#介面) · [引擎](#引擎) · [命令列](#命令列) · [文件](#文件)**

<p><sub>
  <a href="../../README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> 简体中文</a> ·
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
</sub></p>

</div>

<a href="../screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/overview-dark.png" /><img src="../screenshots/overview-light.png" alt="流量總覽" width="100%" /></picture></a>

瀏覽器走香港節點，音樂軟體走東京節點，公司內網直連，廣告網域封鎖。寫在一張規則表裡，不用在每個程式裡分別設定代理。

| 想做的事 | 規則怎麼寫 |
| --- | --- |
| 瀏覽器固定走某個節點 | 程式 = `chrome.exe` → 代理 |
| 區域網路和內網不走代理 | 目標 = `192.168.0.0/16` → 直連 |
| 擋掉廣告和追蹤 | 網域 = `*.ads.example.com` → 封鎖 |
| 下載工具走第二張網卡 | 程式 = `downloader.exe` → 指定網卡 |

## 能做什麼

| | |
| :--- | :--- |
| **分流規則** | 依程式、網域、IP／網段、連接埠、協定比對，拖曳排序。出口可以是直連、節點、代理群組、代理鏈、指定網卡或封鎖，UDP 可單獨設定。附命中次數和規則試算。 |
| **代理節點** | SOCKS5、SOCKS4a、HTTP、HTTPS、Shadowsocks、[L2TP / L2TP+IPsec / PPTP VPN](../VPN_NODES.md)。支援代理群組、代理鏈、延遲測試和節點獨立 DNS。 |
| **代理連接埠** | 最多 32 個獨立的 HTTP／SOCKS 入口，各自指定節點、網卡、密碼和用戶端白名單，可一鍵設為系統代理。 |
| **多網卡** | 監聽多張網卡，出口網卡疊加使用或依優先順序備援，連不上自動換。 |
| **看得見** | 即時速率、依應用程式和節點累計、連線紀錄、分流拓撲圖。 |
| **開機即用** | 可註冊登入前執行的系統服務，並在啟動時執行自訂指令碼。 |
| **出錯能收拾** | 異常結束後撤銷本程式加的路由、防火牆項目和系統代理。Windows 另有預設關閉的嚴格模式。 |
| **搬家方便** | 規則支援 TOML、JSON、Clash YAML、Proxifier PPX 匯入匯出，整套設定可打包遷移。 |
| **小工具** | 連接埠占用、無線網路自動重連、IP 資訊、網域解析、連接埠檢測、開機指令碼。 |
| **介面** | 深淺色跟隨系統，系統匣執行，14 種語言。 |

## 快速開始

### 1. 建置程式

**0.04 正式版**已發布：[`v0.04` 發布頁](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)。安裝包未簽名，第一次開啟的放行方式見 [下載與安裝](../INSTALL.md)。

<!-- dl:direct:zh-TW -->

| 系統 | 一般下載這個 | 其他格式（免安裝等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自動裝網頁版 | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 位元（安裝版內含瀏覽器） | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 位元（安裝版內含瀏覽器） | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple 晶片 | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [單一執行檔](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [單一執行檔](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [單一執行檔](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [單一執行檔](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

校驗檔：[SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt)。全部檔案也在 [v0.04 發布頁](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)。Windows 7 免安裝版仍需要本機有 Chrome 或 Edge。

<!-- dl:end -->

<details>
<summary><b>中國大陸 GitHub 代理加速下載</b></summary>

<!-- dl:mirror:zh-TW -->

直連 GitHub 較慢或打不開時用這張表，點連結直接下載。預設走 `gh-proxy.com`；主安裝包打不開就點下面的備用 2（`gh-proxy.org`）、3（`ghproxy.net`）、4（`ghfast.top`），其他格式打不開就把連結開頭的網域換成這幾個之一。這些是第三方代理，下載後請務必對照 GitHub 的 [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) 核對校驗值。

| 系統 | 一般下載這個 | 其他格式（免安裝等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自動裝網頁版 | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 位元（安裝版內含瀏覽器） | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 位元（安裝版內含瀏覽器） | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple 晶片 | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [單一執行檔](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [單一執行檔](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [單一執行檔](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>備用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [單一執行檔](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

也可以從原始碼建置：

先安裝最新的 stable Rust（`rustup update stable`）。Windows 需要 MSVC 建置工具，macOS 需要 Xcode。

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Windows 上要用 TUN 或 WinDivert，請改用打包指令碼，它會下載並驗證驅動（一般 `cargo build` 不含驅動）：

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Linux 需要的開發函式庫（Debian / Ubuntu）</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 2. 三步上手

1. 在**代理節點**頁新增你的節點。
2. 在**分流規則**頁新增規則。沒有命中的流量走最後的預設規則，預設直連。
3. 在**代理分流引擎**頁選模式，按啟動。

- **接管所有程式：** 用 TUN，需要系統管理員或 root 權限，程式裡什麼都不用設。
- **不想提權：** 用本機代理連接埠，把程式的代理指向 `127.0.0.1:8765`，HTTP 和 SOCKS5 都行。

首次開啟時引擎是停止的：不開連接埠，不改系統代理、路由和 DNS。

## 介面

Linux 實機視窗（簡體中文介面），示範資料，2026-12-25 拍攝。圖片跟隨 GitHub 的深淺色，點開看 2720×1720 原圖。

<table>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/rules-dark.png" /><img src="../screenshots/rules-light.png" alt="分流規則" width="100%" /></picture></a><br /><b>分流規則</b></td>
    <td width="50%" align="center"><a href="../screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/connections-dark.png" /><img src="../screenshots/connections-light.png" alt="連線紀錄" width="100%" /></picture></a><br /><b>連線紀錄</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="../screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/proxies-dark.png" /><img src="../screenshots/proxies-light.png" alt="代理節點" width="100%" /></picture></a><br /><b>代理節點</b></td>
    <td width="50%" align="center"><a href="../screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/ports-dark.png" /><img src="../screenshots/ports-light.png" alt="代理連接埠" width="100%" /></picture></a><br /><b>代理連接埠</b></td>
  </tr>
</table>

<details>
<summary><b>更多頁面</b></summary>

#### 代理分流引擎

<a href="../screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/engines-dark.png" /><img src="../screenshots/engines-light.png" alt="代理分流引擎" width="100%" /></picture></a>

#### 進階防護

<a href="../screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/protection-dark.png" /><img src="../screenshots/protection-light.png" alt="進階防護" width="100%" /></picture></a>

#### 設定

<a href="../screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="../screenshots/settings-dark.png" /><img src="../screenshots/settings-light.png" alt="設定" width="100%" /></picture></a>

</details>

<details>
<summary><b>Windows 和 macOS 的視窗與系統匣</b></summary>

<table>
  <tr>
    <td width="50%" align="center"><img src="../screenshots/platforms/macos-overview.png" alt="macOS" /><br /><sub>macOS</sub></td>
    <td width="50%" align="center"><img src="../screenshots/platforms/macos-tray.png" alt="macOS tray" /><br /><sub>macOS tray</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="../screenshots/platforms/linux-wayland-gnome.png" alt="Linux · GNOME Wayland" /><br /><sub>Linux · GNOME Wayland</sub></td>
    <td width="50%" align="center"><img src="../screenshots/platforms/linux-kde-tray.png" alt="Linux · KDE Plasma" /><br /><sub>Linux · KDE Plasma</sub></td>
  </tr>
</table>

macOS 圖來自 GitHub 的 macOS 機器，拍攝於 2026-12-24。更多 Linux 實機圖見 [代理連接埠](../screenshots/platforms/linux-ports-select.png) · [代理連接埠 (compact)](../screenshots/platforms/linux-ports-compact-dark.png) · [代理分流引擎](../screenshots/platforms/linux-requirements.png)

</details>

## 引擎

主引擎一次選一個，本機代理連接埠和 Windows 防火牆規則可以同時開。所有模式都不使用 DLL 注入，也都不使用 Winsock LSP。

| 模式 | 系統 | 需要什麼 |
| :--- | :--- | :--- |
| **本機代理連接埠** | Windows · Linux · macOS | 無需提權 |
| **TUN 虛擬網卡**（推薦） | Windows · Linux · macOS | 管理員／root。Windows 需 `wintun.dll` |
| WinDivert 攔截 | Windows | 管理員，WinDivert 驅動 |
| nftables 重新導向 | Linux | root，`nft` 和 `iproute2` |
| eBPF 連線重新導向 | Linux | root，cgroup v2，核心 5.14+ |
| pf 重新導向 | macOS | root，僅 TCP |
| Network Extension | macOS | 需要自行簽章打包系統延伸功能 |
| Windows 防火牆規則 | Windows | 管理員。只能攔截或放行，不能轉送 |
| NDIS 過濾驅動程式 | Windows | 管理員，軟體內附 WinpkFilter 驅動程式（僅限非商業使用） |
| 區域網路閘道 | Linux | root，`nft` 和 `iproute2`。只處理把本機當閘道的其他裝置，選取後才啟用 |

各模式的邊界見 [引擎與分流](../ENGINES_AND_ROUTING.md)。

## 命令列

內建子命令，輸出 JSON，密碼自動遮蔽。指令碼和 AI Agent 可直接呼叫，不需要另開服務。

```bash
# 查看執行狀態
proxyfilter status
# 新增節點
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# 讓某個程式走它
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# 試算某個網域會走哪條規則
proxyfilter rules test --domain api.github.com
# 不開視窗執行
proxyfilter --headless
```

完整說明見 [Agent 呼叫指南](../../agent-readme.md)。

## 資料與安全

- 設定目錄：Windows `%LOCALAPPDATA%\ProxyFilterGUI`，Linux `~/.local/share/proxyfiltergui`，macOS `~/Library/Application Support/ProxyFilterGUI`。可用 `--data-dir` 另行指定。
- 設定裡有節點密碼，可以在設定中開啟加密。匯出的遷移包是明文，請妥善保管。
- 安裝檔沒有簽章。版本資訊和校驗值只從 GitHub 讀取（直接連線或經你填的代理）；直接下載安裝包失敗時會改用內建的第三方鏡像，下載結果仍按 GitHub 的校驗值核對。不想經過鏡像，在更新頁的代理欄填 `direct` 或你自己的代理。

## 目前狀態

版本 0.04，仍在開發中。WinDivert 實機攔截、macOS 系統延伸功能和多網卡功能還沒有在實機上驗證。簡體中文、繁體中文、English、日本語以外的譯文為機器產生，未經母語者校對。

## 文件

[文件總索引](../INDEX.md) · [下載與安裝](../INSTALL.md) · [引擎與分流](../ENGINES_AND_ROUTING.md) · [規則頁](../RULES_PAGE.md) · [代理連接埠](../PROXY_PORTS.md) · [小工具](../QUICK_TOOLS.md) · [架構](../ARCHITECTURE.md) · [建置與驗收](../TESTING.md)

專案文件以簡體中文為主。

## 參與開發

提交前請先讀 [開發規範](../../CLAUDE.md)，然後執行：

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     設定模型、規則引擎、格式交換、統計
crates/proxyfilter-engine   監聽與轉送、各系統的引擎
crates/proxyfilter          桌面介面、命令列、服務
```

## 參考與授權

透明引擎主要參考 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge)，介面樣式參考 [Argus](https://github.com/Ray-lea/Argus)。

[MIT](../../LICENSE) 授權。
