<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="88" height="88" alt="ProxyFilterGUI" />

# ProxyFilterGUI

### 决定每个程序的流量从哪里出去

按程序、域名、IP 分流的桌面代理客户端 · Windows / Linux / macOS · Rust 原生 · 不注入进程

[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%201.1-6f42c1)](https://gpui-kit.com/)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

**[能做什么](#能做什么) · [快速开始](#快速开始) · [界面](#界面) · [引擎](#引擎) · [命令行](#命令行) · [文档](#文档)**

<p><sub>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> <b>简体中文</b></a> ·
  <a href="docs/readme/README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="docs/readme/README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="docs/readme/README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a> ·
  <a href="docs/readme/README.es.md"><img src="https://flagcdn.com/w20/es.png" alt="ES" /> Español</a> ·
  <a href="docs/readme/README.de.md"><img src="https://flagcdn.com/w20/de.png" alt="DE" /> Deutsch</a> ·
  <a href="docs/readme/README.ko.md"><img src="https://flagcdn.com/w20/kr.png" alt="KR" /> 한국어</a> ·
  <a href="docs/readme/README.fr.md"><img src="https://flagcdn.com/w20/fr.png" alt="FR" /> Français</a> ·
  <a href="docs/readme/README.ru.md"><img src="https://flagcdn.com/w20/ru.png" alt="RU" /> Русский</a> ·
  <a href="docs/readme/README.tr.md"><img src="https://flagcdn.com/w20/tr.png" alt="TR" /> Türkçe</a> ·
  <a href="docs/readme/README.pt-BR.md"><img src="https://flagcdn.com/w20/br.png" alt="BR" /> Português (Brasil)</a> ·
  <a href="docs/readme/README.he.md"><img src="https://flagcdn.com/w20/il.png" alt="IL" /> עברית</a> ·
  <a href="docs/readme/README.uk.md"><img src="https://flagcdn.com/w20/ua.png" alt="UA" /> Українська</a> ·
  <a href="docs/readme/README.ar.md"><img src="https://flagcdn.com/w20/sa.png" alt="SA" /> العربية</a>
</sub></p>

</div>

<a href="docs/screenshots/overview-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/overview-dark.png" /><img src="docs/screenshots/overview-light.png" alt="流量总览" width="100%" /></picture></a>

浏览器走香港节点，音乐软件走东京节点，公司内网直连，广告域名阻断。写在一张规则表里，不用在每个程序里单独配代理。

| 想做的事 | 规则怎么写 |
| --- | --- |
| 浏览器固定走某个节点 | 程序 = `chrome.exe` → 代理 |
| 局域网和内网不走代理 | 目标 = `192.168.0.0/16` → 直连 |
| 拦掉广告和跟踪 | 域名 = `*.ads.example.com` → 阻断 |
| 下载工具走第二张网卡 | 程序 = `downloader.exe` → 指定网卡 |

## 能做什么

| | |
| :--- | :--- |
| **分流规则** | 按程序、域名、IP／网段、端口、协议匹配，拖动排序。出口可以是直连、节点、代理组、代理链、指定网卡或阻断，UDP 可单独设置。带命中次数和规则试算。 |
| **代理节点** | SOCKS5、SOCKS4a、HTTP、HTTPS、Shadowsocks、[L2TP / L2TP+IPsec / PPTP VPN](docs/VPN_NODES.md)。支持代理组、代理链、延迟测试和节点独立 DNS。 |
| **代理端口** | 最多 32 个独立的 HTTP／SOCKS 入口，各自指定节点、网卡、密码和客户端白名单，可一键设为系统代理。 |
| **多网卡** | 监听多张网卡，出口网卡叠加使用或按优先级备用，连不上自动换。 |
| **看得见** | 实时速率、按应用和节点累计、连接记录、分流拓扑图。 |
| **开机即用** | 可注册登录前运行的系统服务，并在启动时执行自定义脚本。 |
| **出错能收拾** | 异常退出后撤销本程序加的路由、防火墙条目和系统代理。Windows 另有默认关闭的严格模式。 |
| **搬家方便** | 规则支持 TOML、JSON、Clash YAML、Proxifier PPX 导入导出，整套配置可打包迁移。 |
| **小工具** | 端口占用、无线网络自动重连、IP 信息、域名解析、端口检测、自启动脚本。 |
| **界面** | 深浅色跟随系统，托盘运行，14 种语言。 |

## 快速开始

### 1. 下载 0.04 正式版

[`v0.04` 发布页](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)。安装包**没有签名**，第一次打开时系统会拦一下，各系统怎么放行见 [下载与安装](docs/INSTALL.md)。ARM64 电脑和真实的 Windows 7 上还没有测试过。

<!-- dl:direct:zh-CN -->

| 系统 | 一般下载这个 | 其他格式（免安装等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自动装网页版 | [windows-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 位（安装版自带浏览器） | [windows7-x64-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 位（安装版自带浏览器） | [windows7-x86-setup.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple 芯片 | [macos-arm64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [单文件程序](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

校验文件：[SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt)。全部文件也在 [v0.04 发布页](https://github.com/cniu6/proxyfilter-gui/releases/tag/v0.04)。Windows 7 便携版仍需要本机有 Chrome 或 Edge。

<!-- dl:end -->

<details>
<summary><b>中国大陆 GitHub 代理加速下载</b></summary>

<!-- dl:mirror:zh-CN -->

直连 GitHub 较慢或打不开时用这张表，点链接直接下载。默认走 `gh-proxy.com`；主安装包打不开就点下面的备用 2（`gh-proxy.org`）、3（`ghproxy.net`）、4（`ghfast.top`），其他格式打不开就把链接开头的域名换成这几个之一。这些是第三方代理，下载后请务必对照 GitHub 的 [SHA256SUMS.txt](https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/SHA256SUMS.txt) 核对校验值。

| 系统 | 一般下载这个 | 其他格式（免安装等） |
| --- | --- | --- |
| Windows 10 / 11（x64、ARM64），Win7–8.1 自动装网页版 | [windows-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-setup.exe) | [x64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.zip) · [x64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-x64-portable.exe) · [ARM64 .zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.zip) · [ARM64 .exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows-arm64-portable.exe) |
| Windows 7 64 位（安装版自带浏览器） | [windows7-x64-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x64-web-portable.exe) |
| Windows 7 32 位（安装版自带浏览器） | [windows7-x86-setup.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-setup.exe) | [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.zip) · [.exe](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-windows7-x86-web-portable.exe) |
| macOS Apple 芯片 | [macos-arm64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable.zip) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-arm64-portable) |
| macOS Intel | [macos-x64.dmg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.dmg) | [.pkg](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64.pkg) · [.zip](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable.zip) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-macos-x64-portable) |
| Linux x64 | [linux-x64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable.tar.gz) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-x64-portable) |
| Linux arm64 | [linux-arm64.deb](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb)<br>备用 [2](https://gh-proxy.org/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [3](https://ghproxy.net/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) · [4](https://ghfast.top/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.deb) | [.rpm](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.rpm) · [.AppImage](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64.AppImage) · [.tar.gz](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable.tar.gz) · [单文件程序](https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui/releases/download/v0.04/ProxyFilterGUI-0.04-linux-arm64-portable) |

<!-- dl:end -->

</details>

### 2. 或从源码构建

先装好最新的 stable Rust（`rustup update stable`）。Windows 需要 MSVC 生成工具，macOS 需要 Xcode。

```bash
git clone https://github.com/cniu6/proxyfilter-gui.git
# 中国大陆可使用: git clone https://gh-proxy.com/https://github.com/cniu6/proxyfilter-gui.git
cd proxyfilter-gui
cargo build --locked --release -p proxyfilter
./target/release/proxyfilter        # Windows: .\target\release\proxyfilter.exe
```

Windows 上要用 TUN 或 WinDivert，改用打包脚本，它会下载并校验驱动（普通 `cargo build` 不带驱动）：

```powershell
powershell -File installer/build.ps1 -Arch x64 -PortableOnly
```

<details>
<summary>Linux 需要的开发库（Debian / Ubuntu）</summary>

```bash
sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \
  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev
```

</details>

### 3. 三步上手

1. **代理节点**页添加你的节点。
2. **分流规则**页添加规则。没有命中的流量走最后的默认规则，默认直连。
3. **代理分流引擎**页确认模式（默认推荐 **TUN**，打开软件时自动启动，必要时自动请求管理员权限）。

- **接管所有程序：** 用 TUN，需要管理员或 root 权限，程序里什么都不用设。
- **不想提权：** 关闭自动启动并停用 TUN，使用本地代理端口 `127.0.0.1:8765`（HTTP 和 SOCKS5 都行）。

也可以在“设置 → 启动与后台”里随时开关自动提权与开机自动启动。

## 界面

Linux 实窗，演示数据，2026-12-25 拍摄。图片跟随 GitHub 的深浅色，点开看 2720×1720 原图。

<table>
  <tr>
    <td width="50%" align="center"><a href="docs/screenshots/rules-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/rules-dark.png" /><img src="docs/screenshots/rules-light.png" alt="分流规则" width="100%" /></picture></a><br /><b>分流规则</b></td>
    <td width="50%" align="center"><a href="docs/screenshots/connections-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/connections-dark.png" /><img src="docs/screenshots/connections-light.png" alt="连接记录" width="100%" /></picture></a><br /><b>连接记录</b></td>
  </tr>
  <tr>
    <td width="50%" align="center"><a href="docs/screenshots/proxies-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/proxies-dark.png" /><img src="docs/screenshots/proxies-light.png" alt="代理节点" width="100%" /></picture></a><br /><b>代理节点</b></td>
    <td width="50%" align="center"><a href="docs/screenshots/ports-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/ports-dark.png" /><img src="docs/screenshots/ports-light.png" alt="代理端口" width="100%" /></picture></a><br /><b>代理端口</b></td>
  </tr>
</table>

<details>
<summary><b>更多页面</b></summary>

#### 代理分流引擎

<a href="docs/screenshots/engines-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/engines-dark.png" /><img src="docs/screenshots/engines-light.png" alt="代理分流引擎" width="100%" /></picture></a>

#### 高级防护

<a href="docs/screenshots/protection-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/protection-dark.png" /><img src="docs/screenshots/protection-light.png" alt="高级防护" width="100%" /></picture></a>

#### 设置

<a href="docs/screenshots/settings-light.png"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-dark.png" /><img src="docs/screenshots/settings-light.png" alt="设置" width="100%" /></picture></a>

</details>

<details>
<summary><b>Windows 和 macOS 的窗口与托盘</b></summary>

<table>
  <tr>
    <td width="50%" align="center"><img src="docs/screenshots/platforms/macos-overview.png" alt="macOS" /><br /><sub>macOS</sub></td>
    <td width="50%" align="center"><img src="docs/screenshots/platforms/macos-tray.png" alt="macOS tray" /><br /><sub>macOS tray</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux · GNOME Wayland" /><br /><sub>Linux · GNOME Wayland</sub></td>
    <td width="50%" align="center"><img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux · KDE Plasma" /><br /><sub>Linux · KDE Plasma</sub></td>
  </tr>
</table>

macOS 图来自 GitHub 的 macOS 机器，拍摄于 2026-12-24。更多 Linux 实窗图见 [代理端口](docs/screenshots/platforms/linux-ports-select.png) · [代理端口 (compact)](docs/screenshots/platforms/linux-ports-compact-dark.png) · [代理分流引擎](docs/screenshots/platforms/linux-requirements.png)

</details>

## 引擎

主引擎一次选一个，本地代理端口可以同时开。全部模式均不使用 DLL 注入，也不使用 Winsock LSP。

| 模式 | 系统 | 需要什么 |
| :--- | :--- | :--- |
| **本地代理端口** | Windows · Linux · macOS | 无需提权 |
| **TUN 虚拟网卡**（推荐） | Windows · Linux · macOS | 管理员／root。Windows 需 `wintun.dll` |
| WinDivert 拦截 | Windows | 管理员，WinDivert 驱动 |
| nftables 重定向 | Linux | root，`nft` 和 `iproute2` |
| eBPF 连接重定向 | Linux | root，cgroup v2，内核 5.14+ |
| pf 重定向 | macOS | root，仅 TCP |
| Network Extension | macOS | 需要自己签名打包系统扩展 |
| NDIS 过滤驱动 | Windows | 管理员，软件自带 WinpkFilter 驱动（仅限非商业使用） |
| 局域网网关 | Linux | root，`nft` 和 `iproute2`。只处理把本机当网关的其他设备，选中才启用 |

已移除 **WFP 内核重定向** 与 **进程注入**（原因与边界记录见 [引擎清理记录](docs/ENGINE_CLEANUP_2026-12.md)）。各模式的边界见 [引擎与分流](docs/ENGINES_AND_ROUTING.md)。

## 命令行

内置子命令，输出 JSON，密码自动脱敏。脚本和 AI Agent 可直接调用，不需要另开服务。

```bash
# 查看运行状态
proxyfilter status
# 添加节点
proxyfilter proxies add --name hk --protocol socks5 --host 127.0.0.1 --port 1080
# 让某个程序走它
proxyfilter rules add --action proxy:<ID> --process chrome.exe
# 试算某个域名会走哪条规则
proxyfilter rules test --domain api.github.com
# 不开窗口运行
proxyfilter --headless
```

完整说明见 [Agent 调用指南](agent-readme.md)。

## 数据与安全

- 配置目录：Windows `%LOCALAPPDATA%\ProxyFilterGUI`，Linux `~/.local/share/proxyfiltergui`，macOS `~/Library/Application Support/ProxyFilterGUI`。可用 `--data-dir` 另指定。
- 配置里有节点密码，可以在设置里开启加密。导出的迁移包是明文，请妥善保管。
- 安装包没有签名。版本信息和校验值只从 GitHub 读取（直连或经你填的代理）；直连下载安装包失败时会改用内置的第三方镜像，下载结果仍按 GitHub 的校验值核对。不想经过镜像，在更新页的代理框填 `direct` 或你自己的代理。

## 当前状态

版本 0.04，仍在开发中。WinDivert 实机拦截、macOS 系统扩展和多网卡功能还没有在真机上验证。简体中文、繁體中文、English、日本語之外的译文为机器生成，未经母语者校对。

## 文档

[文档总索引](docs/INDEX.md) · [下载与安装](docs/INSTALL.md) · [引擎与分流](docs/ENGINES_AND_ROUTING.md) · [规则页](docs/RULES_PAGE.md) · [代理端口](docs/PROXY_PORTS.md) · [小工具](docs/QUICK_TOOLS.md) · [架构](docs/ARCHITECTURE.md) · [构建与验收](docs/TESTING.md)

## 参与开发

提交前请先读 [开发规范](CLAUDE.md)，然后跑：

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

```text
crates/proxyfilter-core     配置模型、规则引擎、格式交换、统计
crates/proxyfilter-engine   监听与转发、各系统的引擎
crates/proxyfilter          桌面界面、命令行、服务
```

## 参考与许可

透明引擎主要参考 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge)，界面样式参考 [Argus](https://github.com/Ray-lea/Argus)。

[MIT](LICENSE) 许可证。Windows 包里附带的 WinpkFilter 驱动是 NT KERNEL 的软件，不在 MIT 范围内，仅限非商业使用（[说明](installer/WinpkFilter-NOTICE.txt)）。
