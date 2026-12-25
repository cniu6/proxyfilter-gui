<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**轻量、现代、原生 Rust 打造的跨平台代理分流与透明接管桌面客户端**

*Lightweight, native Rust desktop proxy router and transparent per-app splitter — built with GPUI Kit & Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> <b>简体中文</b></a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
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

[界面预览](#界面预览) · [核心特性](#核心特性) · [三端引擎矩阵](#三端引擎能力矩阵) · [下载与打包方案](#下载与打包方案) · [从源码构建](#从源码构建与测试)

</div>

---

## 简介

**ProxyFilterGUI 0.01** 用单个原生程序提供桌面窗口和无窗口入口。运行 `proxyfilter --version` 可查看产品版本。版本 `0.01` 是当前源码的标识，当前工作区没有发布对应安装包。

- 新配置默认选中 TUN 并保持停止：首次打开桌面时不监听端口，不改系统代理、DNS、路由或启动项。无窗口启动前先阅读[隔离运行说明](agent-readme.md)。
- 启动引擎后同时开本机 Mixed 端口 `127.0.0.1:8765`。8765 被占用时本次运行换用 8761–8770 里空闲的端口，界面显示实际端口。旧配置里没改过的 `127.0.0.1:17890` 会迁到 8765，客户端里填了旧端口的要改过来。
- 默认保底规则不可删除，初始动作为直连。要禁止未命中流量，可将默认动作改为阻断。
- 实时流量日志使用 10 MiB 内存缓冲。独立的本地诊断文件只记录时间、版本、构建类型和事件码，详见[诊断说明](docs/LOCALIZATION_AND_DIAGNOSTICS.md)。

---

## 界面预览

### 当前界面

Linux 实窗，简体中文界面，每页浅色和深色各一张，都是 2720×1720 原图（2 倍缩放），点图可看原尺寸。节点、规则和流量都是本机回环地址上的演示数据。这版界面还没有在 Windows 和 macOS 桌面上拍图。

#### 流量总览

实时速率、速率曲线、应用与节点累计、分流拓扑

<img src="docs/screenshots/overview-light.png" alt="流量总览 (浅色)" width="100%" />

<img src="docs/screenshots/overview-dark.png" alt="流量总览 (深色)" width="100%" />

#### 连接记录

按程序、协议、状态查看每条连接

<img src="docs/screenshots/connections-light.png" alt="连接记录 (浅色)" width="100%" />

<img src="docs/screenshots/connections-dark.png" alt="连接记录 (深色)" width="100%" />

#### 分流规则

拖动排序、命中统计、不可删除的默认规则

<img src="docs/screenshots/rules-light.png" alt="分流规则 (浅色)" width="100%" />

<img src="docs/screenshots/rules-dark.png" alt="分流规则 (深色)" width="100%" />

#### 代理节点

节点、代理组、代理链与延迟

<img src="docs/screenshots/proxies-light.png" alt="代理节点 (浅色)" width="100%" />

<img src="docs/screenshots/proxies-dark.png" alt="代理节点 (深色)" width="100%" />

#### 设置

左侧分类和搜索

<img src="docs/screenshots/settings-light.png" alt="设置 (浅色)" width="100%" />

<img src="docs/screenshots/settings-dark.png" alt="设置 (深色)" width="100%" />

<details>
<summary><b>展开其余页面：代理端口、代理分流引擎、高级防护、小工具</b></summary>

#### 代理端口

独立监听端口与系统代理

<img src="docs/screenshots/ports-light.png" alt="代理端口 (浅色)" width="100%" />

<img src="docs/screenshots/ports-dark.png" alt="代理端口 (深色)" width="100%" />

#### 代理分流引擎

依赖检查与可用模式

<img src="docs/screenshots/engines-light.png" alt="代理分流引擎 (浅色)" width="100%" />

<img src="docs/screenshots/engines-dark.png" alt="代理分流引擎 (深色)" width="100%" />

#### 高级防护

循环检测、UDP 与连接上限

<img src="docs/screenshots/protection-light.png" alt="高级防护 (浅色)" width="100%" />

<img src="docs/screenshots/protection-dark.png" alt="高级防护 (深色)" width="100%" />

#### 小工具

一个标签一个小工具

<img src="docs/screenshots/tools-light.png" alt="小工具 (浅色)" width="100%" />

<img src="docs/screenshots/tools-dark.png" alt="小工具 (深色)" width="100%" />

</details>

### macOS 与 Linux 实窗预览

各平台的窗口按钮和托盘菜单，拍摄于 2026-12-24。

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-overview.png" alt="macOS 流量总览（浅色主题）" /><br />
      <sub><b>macOS 浅色总览</b>（原生红黄绿按钮，GitHub 的 macOS 机器实窗）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/macos-tray.png" alt="macOS 托盘中文菜单" /><br />
      <sub><b>macOS 托盘菜单</b>（自适应菜单栏图标 · 打开 / 隐藏 / 退出）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-wayland-gnome.png" alt="Linux Wayland GNOME（Mutter）" /><br />
      <sub><b>Linux Wayland · GNOME</b>（Mutter 46.2 嵌套实窗，自绘标题栏）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/platforms/linux-kde-tray.png" alt="Linux KDE StatusNotifier 托盘菜单" /><br />
      <sub><b>Linux KDE</b>（Plasma 5.27 桌面，右下角是托盘图标与菜单）</sub>
    </td>
  </tr>
</table>

> macOS 最新 0.01 改动与系统扩展仍待真机复验。

更多 Linux X11 实窗图：[端口多选](docs/screenshots/platforms/linux-ports-select.png)、[窄窗深色端口页](docs/screenshots/platforms/linux-ports-compact-dark.png)和[依赖检查](docs/screenshots/platforms/linux-requirements.png)。使用独立配置和回环端口，未接管宿主网络。历次验收范围与限制见[实窗验收记录](docs/R12_WINDOW_ACCEPTANCE.md)。

---

## 核心特性

- **原生三端桌面体验**：
  - **Windows 11/10**：应用自绘标题栏与三个按钮，保留系统贴靠布局（Snap Layouts）和双击最大化、Fluent 磨砂材质（`Auto` / `Mica` / `Mica Alt` / `Acrylic` / 纯色）、系统强调色同步、工作集内存裁剪、UAC 提权与二次验证闭环，以及后台服务（`ProxyFilterService`）。
  - **macOS**：应用自绘标题行，系统红黄绿交通灯放在行内，启动自动前置、菜单栏明暗自适应托盘图标与 macOS 环回进程归因。
  - **Linux**：StatusNotifier（KDE/桌面）托盘、单实例 Unix Socket 窗口唤醒、XDG 标准数据目录、X11 HiDPI 自适应缩放；默认由应用自绘标题栏与三个按钮（X11 有无合成器、GNOME/KDE/Sway 等 Wayland 都一样），设置页可改用窗口管理器的系统外框，重启后生效。
  - **三端通用**：托盘图标跟随系统深浅色；同一数据目录再次启动时唤出已有窗口，不会多开。
- **三态主题与流畅动效**：支持 `Auto`（实时跟随系统）/ `Light` / `Dark` 及以按钮为圆心的圆形涟漪扩散切换、导航栏 2D 滑块，以及页面、设置分区和标签的切换动画（可在设置关闭）。
- **14 种界面语言与外部 JSON 语言包**：内置 **简体中文 / 繁體中文 / English / Español / Deutsch / 日本語 / 한국어 / Français / Русский / Türkçe / Português (Brasil) / עברית / Українська / العربية**（默认跟随系统语言）。除简体中文、繁體中文、English、日本語外的译文为机器生成，尚未经母语使用者校对；希伯来语和阿拉伯语只做文字方向，界面布局不镜像。支持外部 JSON 语言包热加载，缺失键自动回退英文；启动配置异常时弹出中英文双语诊断窗口（支持打开数据目录与复制错误码）。
- **紧凑型高效表格与规则引擎**：
  - 虚拟列表连续滚动不分页，原生提取 `.exe` 应用图标，支持整行 6 点拖拽手柄（`⋮⋮`）调整规则优先级；
  - 表格列宽可拖动、双击适应内容，居中弹窗可拖边角改大小，大小会记住；
  - 同一条规则里 UDP 可以走和 TCP 不同的动作，并单独选节点和出口网卡；出口网卡用卡片选择，悬浮看网卡详情；
  - 选择程序弹窗：从正在运行的程序、在线连接、文件夹里批量选，或拖到窗口上定位它的程序和子程序（Wayland 不支持定位窗口）；
  - 弹窗集中管理配置档案与在线源码编辑器，支持 **TOML / JSON / Clash YAML / Proxifier PPX** 导入导出。
- **小窗口自动紧凑**：宽度低于 900 时侧栏收成图标栏，低于 760 时工具按钮只留图标（悬停看名称），最小可缩到 560×440。
- **导入导出与整机迁移**：节点页可直接导入、导出节点；「设置 → 备份与迁移」把节点、代理组、代理链、规则、代理端口、配置档案和界面偏好打包成一个文件。文件里的代理密码是明文，请妥善保管；开机自启、严格模式和系统代理不随文件迁移。
- **引擎叠加运行**：主引擎一次选一个，本机 Mixed 端口（默认开）和 Windows 的 WFP 防火墙规则可以随它一起运行。见[叠加运行](docs/ENGINES_AND_ROUTING.md#叠加运行)。
- **异常退出自动清理**：崩溃、强制结束后立即撤销本程序加的临时路由、防火墙条目和系统代理；重启或断电后在下次登录或下次打开时清理。见[异常退出后的清理](docs/ADVANCED_PROTECTION.md#异常退出后的清理)。
- **严格模式（Windows，默认关闭）**：打开后从开机起阻断未经分流的对外连接，本程序以管理员身份运行时临时放行。要做到不泄露请配合 TUN；放行范围和关闭办法见[严格模式](docs/ADVANCED_PROTECTION.md#严格模式windows)。
- **缺依赖时授权安装（Linux）**：引擎页缺少 `iproute2`、`nftables` 或 `tun` 模块时，可先查看命令，再经系统授权框安装。

---

## 代理端口与小工具

- **[代理端口](docs/PROXY_PORTS.md)** 可独立运行最多 32 个 HTTP / SOCKS5 / SOCKS4(a) 入口。每个入口分别选择监听网卡（可同时多张）、出口网卡（可多张，叠加网速或按优先级备用，连不上自动换）、跟随分流规则、固定直连或固定节点／代理组／代理链，并可单独设密码（默认关闭，开启后拒绝 SOCKS4）。列表显示实时速率、累计流量和活动连接。局域网入口需要明确的客户端白名单。
- **[小工具](docs/QUICK_TOOLS.md)** 一个标签一个工具：端口占用、无线网络、IP 信息、域名解析、端口检测、网段计算、地址转换、编码、随机密码、时间戳和网速换算。
- **[端口占用与离线地址工具](docs/PORT_LOOKUP.md)** 支持按端口、范围、程序、PID、协议、状态和 IPv4/IPv6 地址查询，支持冻结、排序和复制。地址工具可离线计算 CIDR 和转换端点。
- **[无线网络](docs/WIFI.md)** 可为多张无线网卡配置已保存网络及优先级。按需启用，默认每 30 秒检查一次。
- **[IP 信息](docs/IP_INFO.md)** 支持公网地址归属和双栈出口查询，服务不可用时自动切换。服务器地址和节点实际出口分别缓存。支持[批量管理节点](docs/NODE_BATCH.md)及[规则和连接多选](docs/TABLE_BATCH.md)。
- **[IPv6](docs/IPV6_TUN.md)** 可用于显式代理、地址规则和应用分流。TUN 的系统级 IPv6 路由默认关闭，停止 TUN 后再调整。

## 三端引擎能力矩阵

所有透明接管模式均坚持**不注入第三方进程**（不使用 DLL 注入或 Winsock LSP）。主引擎之间不能同时运行，Mixed 端口和 WFP 防火墙规则可以叠加：

| 引擎模式 | 支持平台 | 权限与前置条件 | 能力说明 |
| :--- | :--- | :--- | :--- |
| **TUN 虚拟网卡** (`smoltcp 0.14`) | Windows / Linux / macOS | 管理员 / root；Win 需 WHQL 签名 `wintun.dll` | 按应用分流 TCP/UDP，IPv6 接管需要单独启用。详见平台前置条件和实测边界 |
| **WinDivert 透明拦截** | Windows | 管理员 + `WinDivert.dll` / `WinDivert64.sys` | 按 IPv4、IPv6 分开的判定位图和 TCP/UDP 中继。实机拦截仍待验证 |
| **WFP Callout 内核重定向** | Windows | 管理员 + 微软签名驱动 `proxyfilter_redirect.sys` | 内核网络栈直转回环端口并携带进程归属（不建虚拟网卡，驱动工程位于 `windows/wfp-redirect/`） |
| **nftables 按程序重定向** | Linux | root + `nft` + `iproute2` | 在独立 `inet proxyfilter` 表中接管 TCP/UDP，已有同名表时拒绝启动，停止时撤销本次添加的条目 |
| **eBPF 连接钩子** | Linux | root + cgroup v2 + Linux 5.14+ | 内核态挂载 cgroup socket 钩子改写目标地址，进程退出自动卸载，不碰防火墙 |
| **Network Extension 透明代理** | macOS | 签名应用包（系统扩展目录 `macos/NetworkExtension/`） | 苹果官方支持的按应用 TCP/UDP 透明代理，免 root（首次需在系统设置允许扩展） |
| **pf 防火墙重定向** | macOS | root | 使用独立 pf 锚点转发普通应用 TCP 连接并结合 `DIOCNATLOOK` 反查进程 |
| **Windows WFP 原生防火墙** | Windows | 管理员（免额外驱动） | 零驱动 BFE 动态会话，按应用/CIDR/端口执行阻断与防泄漏，退出/崩溃内核自动清除 |
| **指定网卡出站** (`DirectNIC`) | Windows / Linux / macOS | 管理员 / root | 零端口锁定物理网卡出口（`IP_UNICAST_IF` / `SO_BINDTODEVICE` / `IP_BOUND_IF`），支持缺失网卡自动回退或阻断 |
| **独立代理端口** | 全平台 | 普通回环端口无需管理员 | `HTTP` / `HTTP CONNECT` / `SOCKS5 TCP+UDP` / `SOCKS4(a)`，可设密码。选用某个回环端口作为系统代理须确认，停用或退出时尝试还原 |

---

## 下载与打包方案

### 获取版本与更新

每个系统该下载哪个文件、怎么安装，以及 macOS 未签名应用第一次打开被拦时怎么放行，见[下载与安装](docs/INSTALL.md)。

**设置 → 关于** 首次打开时从 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) 检查正式版。尚未发布时会提示等待。连接失败可填入本次会话的 HTTP(S) 正向代理后重试。发现更新会显示版本和说明，确认下载后可查看进度或取消。安装前再次核对 SHA-256，安装版打开系统向导，便携版保留旧程序并在下次启动生效。参见[更新与无障碍说明](docs/UPDATES_AND_ACCESSIBILITY.md)。

| 平台 | 构建入口 | 分发内容 |
| --- | --- | --- |
| Windows x64 / ARM64 便携版 | `powershell -File installer/build.ps1 -Arch <x64\|arm64> -PortableOnly` | 单 EXE 与含指南、许可的 ZIP。x64 默认内嵌经过校验的 Wintun 和 WinDivert，启用相应引擎时才释放所需文件；ARM64 附带 Wintun（WinDivert 没有 ARM64 版本） |
| Windows x64 / ARM64 安装版 | `powershell -File installer/build.ps1 -Arch <x64\|arm64>`，需 NSIS 3 | 另生成每用户安装向导 `-setup.exe`。普通 `cargo build` 和 `-SkipDrivers` 均不自动下载驱动 |
| Linux / macOS | [本机打包步骤](docs/UNIX_PACKAGING.md) | x64、arm64 便携包和更新用原始程序，另可生成 Linux `.deb`、`.rpm`、`.AppImage` 或 macOS `.pkg`、`.dmg`，macOS 便携包是 `.zip` 里的 `.app` |
| GitHub Actions | [工作流](.github/workflows/ci.yml) 的 `build` 或推送 `v*` 标签 | 检查通过后同时打包 Windows x64/ARM64、Linux x64/ARM64、macOS Intel/Apple Silicon 六个目标的安装版和便携版，共 24 个文件，附 `SHA256SUMS.txt`。推送版本标签时还会上传到草稿 Release，维护者确认后手动发布。不签名、不公证 |

### 键盘、读屏与命令行

用 Tab 和 Shift+Tab 移动焦点，Enter 或空格激活。`Ctrl+1` 到 `Ctrl+9` 换页，`Ctrl+F` 搜索当前页，`?` 或 `F1` 列出全部快捷键（macOS 用 Command）。读屏器可以读取导航、分段选项、状态和下载进度。跨平台读屏验收范围见[实窗记录](docs/R12_WINDOW_ACCEPTANCE.md)。

自动化工具先运行 `proxyfilter --help`，再读取随包的 [agent-readme.md](agent-readme.md)。CLI 可直接调用，无需 MCP 服务。空目录无窗口启动默认运行 TUN。已有独立端口、未启用主引擎自启且未选旧 Mixed 时只运行启用的端口。指南提供仅回环的隔离样例。

默认数据目录在 Windows 为 `%LOCALAPPDATA%\ProxyFilterGUI`，Linux 为 `$XDG_DATA_HOME/proxyfiltergui`（未设置则为 `~/.local/share/proxyfiltergui`），macOS 为 `~/Library/Application Support/ProxyFilterGUI`。安装版和便携版都写这里，不在程序旁边生成配置；Linux 和 macOS 首次启动会把旧版的 `~/ProxyFilterGUI` 整目录移过来。

| 参数 | 说明 |
| :--- | :--- |
| `--version` 或 `-V` | 打印 `ProxyFilterGUI 0.01` 后退出，不创建数据目录 |
| `--data-dir <PATH>` | 指定隔离数据目录（便于多开测试或便携运行） |
| `--minimized` | 启动后最小化至系统托盘 |
| `--headless` | 无窗口纯后台核心模式 |
| `--run-for <SECONDS>` | 无窗口模式运行指定秒数后自动退出 |
| `--strict-status` / `--strict-off` | Windows：查看 / 关闭严格模式（关闭需要管理员） |

---

## 从源码构建与测试

只核验平台元数据用 `python -I scripts/check-build-metadata.py`。Windows 可执行 `pwsh -NoProfile -File installer/build.ps1 -CheckOnly`。在 Linux 或 macOS 上用 `bash scripts/check-unix-desktop.sh` 编译并验证本机桌面程序、双栈回环与版本。依赖、glibc 下限和可选的旧版运行库验证见[Unix 构建指南](docs/UNIX_PACKAGING.md)。这些命令均不打包。

```powershell
# 代码格式与双模式静态检查（无桌面与全目标均零警告）
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --no-default-features -- -D warnings
cargo clippy --offline --locked --workspace --all-targets -- -D warnings

# 跨平台无桌面核心测试 + 完整桌面测试
cargo test --offline --locked --workspace --no-default-features
cargo test --offline --locked --workspace --all-targets

# 本地 Release 最小化编译
cargo build --offline --locked --release -p proxyfilter
```

---

## 项目结构与文档

```text
├── crates/
│   ├── proxyfilter-core/    # 配置模型、分流规则引擎、多格式交换、遥测与纯内存日志
│   ├── proxyfilter-engine/  # Mixed/系统代理、TUN/WinDivert/WFP/DirectNIC、三端无注入透明重定向与防环
│   └── proxyfilter/         # GPUI Kit 桌面壳、Windows/macOS/Linux 托盘与服务、14 种语言 JSON 包
├── installer/               # NSIS 安装脚本 (ProxyFilterGUI.nsi)、build.ps1 与 fetch_drivers.ps1
├── macos/NetworkExtension/  # macOS Network Extension 系统扩展与 Swift 启动器工程
├── windows/wfp-redirect/    # Windows WFP Callout 内核重定向驱动 C 源码工程
├── docs/                    # 架构、UI 规范、主题动效、三端验收截图与测试基线
└── .github/workflows/       # 手动触发的 test / build 工作流与 PR 检查
```

- [文档总索引](docs/INDEX.md) · [单进程架构](docs/ARCHITECTURE.md) · [引擎与分流规则](docs/ENGINES_AND_ROUTING.md)
- [界面设计系统](docs/UI_DESIGN_SYSTEM.md) · [多语言与诊断日志](docs/LOCALIZATION_AND_DIAGNOSTICS.md) · [构建与验收基线](docs/TESTING.md)

---

## 参考项目

- [InterceptSuite/ProxyBridge](https://github.com/InterceptSuite/ProxyBridge)：按程序把 TCP/UDP 交给代理的跨平台工具。Windows 的 WinDivert 拦截与本机中继、Linux 的 eBPF 连接钩子加 epoll 中继、端口判定位图和大量连接下的做法是本项目三端透明引擎的主要参考。
- [Ray-lea/Argus](https://github.com/Ray-lea/Argus)：同样基于 GPUI 的桌面应用，界面样式（紧凑表格、总览卡片、侧栏与磨砂层次）参考它，对照记录见[界面风格研究](docs/STYLE_STUDY_AND_REMAINING_WORK.md)。

更多对照资料见[代理工具对照与公开反馈](docs/REFERENCES.md)。

---

## 许可证

本项目采用 [MIT](LICENSE) 开源许可证发布。
