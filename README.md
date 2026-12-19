<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="80" height="80" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**轻量、现代、原生 Rust 打造的跨平台代理分流与透明接管桌面客户端**

*Lightweight, native Rust desktop proxy router and transparent per-app splitter — built with GPUI Kit & Tokio.*

<p>
  <a href="README.md"><img src="https://flagcdn.com/w20/cn.png" alt="CN" /> <b>简体中文</b></a> ·
  <a href="README.en.md"><img src="https://flagcdn.com/w20/us.png" alt="US" /> English</a> ·
  <a href="README.zh-TW.md"><img src="https://flagcdn.com/w20/tw.png" alt="TW" /> 繁體中文</a> ·
  <a href="README.ja.md"><img src="https://flagcdn.com/w20/jp.png" alt="JP" /> 日本語</a>
</p>

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%200.8-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT-blue)](LICENSE)

[界面预览](#界面预览) · [核心特性](#核心特性) · [三端引擎矩阵](#三端引擎能力矩阵) · [下载与打包方案](#下载与打包方案) · [从源码构建](#从源码构建与测试)

</div>

---

## 简介

**ProxyFilterGUI 0.01** 用单个原生程序提供桌面窗口和无窗口入口。运行 `proxyfilter --version` 可查看产品版本。版本 `0.01` 是当前源码的标识，当前工作区没有发布对应安装包。

- 新配置首次打开桌面时不监听端口，不改系统代理、DNS、路由或启动项。无窗口启动前先阅读[隔离运行说明](agent-readme.md)。
- 默认保底规则不可删除，初始动作为直连。要禁止未命中流量，可将默认动作改为阻断。
- 实时流量日志使用 10 MiB 内存缓冲。独立的本地诊断文件只记录时间、版本、构建类型和事件码，详见[诊断说明](docs/LOCALIZATION_AND_DIAGNOSTICS.md)。

---

## 界面预览

### Windows 端实机截图（含实时示例流量与分流数据）

#### 1. 流量总览（深色 / 浅色自适应 + 实时速率曲线 + 可视化分流拓扑）

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-dark.png" alt="Windows 流量总览（深色主题）" /><br />
      <sub><b>深色主题 · 流量总览</b>（实时下行/上行、双线速率曲线、应用/节点累计与分流拓扑）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/overview-light.png" alt="Windows 流量总览（浅色主题）" /><br />
      <sub><b>浅色主题 · 流量总览</b>（自适应日间图标、侧边栏迷你流量图与 Fluent 亮色卡片）</sub>
    </td>
  </tr>
</table>

#### 2. 连接记录与分流规则（实时连接追踪 + 拖拽优先级 + 命中统计）

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/connections-dark.png" alt="Windows 连接记录" /><br />
      <sub><b>连接记录</b>（紧凑表格视图、进程与目标匹配规则、实时上下行与延迟统计）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/rules-dark.png" alt="Windows 分流规则" /><br />
      <sub><b>分流规则</b>（整行拖拽排序、内置不可删默认保底规则、命中计数条与弹窗配置管理）</sub>
    </td>
  </tr>
</table>

#### 3. 代理节点、代理组与分流引擎

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/proxies-dark.png" alt="Windows 代理节点与代理组" /><br />
      <sub><b>代理节点与代理组</b>（HTTP CONNECT / SOCKS5 节点、自动选路策略与本次流量统计）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/engines-dark.png" alt="Windows 代理分流引擎" /><br />
      <sub><b>代理分流引擎</b>（<code>wintun.dll</code> / <code>WinDivert</code> 驱动就绪检测、端口状态与接管层级）</sub>
    </td>
  </tr>
</table>

#### 4. 高级防护与系统设置

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/protection-dark.png" alt="Windows 高级防护" /><br />
      <sub><b>高级防护</b>（循环连接/DNS 防环、代理核心自绕过与 UDP/QUIC 策略）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-dark.png" alt="Windows 设置与内存日志" /><br />
      <sub><b>常规设置</b>（三态主题涟漪切换、Windows 磨砂材质、多语言与 10 MiB 纯内存日志）</sub>
    </td>
  </tr>
</table>

### macOS 实窗截图（PR #2 托盘与双主题总览）

> 以下 5 张为 PR #2 在隔离目录 + 回环端口录制的 macOS 实窗截图；0.01 最新改动与系统扩展仍待 macOS 真机复验。

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-dark.png" alt="macOS 流量总览（深色主题）" /><br />
      <sub><b>深色总览</b>（原生彩色交通灯、自适应分流标志与底部迷你流量区）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/macos-tray/overview-light.png" alt="macOS 流量总览（浅色主题）" /><br />
      <sub><b>浅色总览</b>（顶部基线对齐横带与亮色侧栏）</sub>
    </td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-dark-menubar.png" alt="macOS 深色菜单栏托盘图标" /><br />
      <sub><b>深色菜单栏图标</b>（浅色底自适应）</sub>
    </td>
    <td width="33%" align="center">
      <img src="docs/acceptance/macos-tray/icon-light-menubar.png" alt="macOS 浅色菜单栏托盘图标" /><br />
      <sub><b>浅色菜单栏图标</b>（深色底自适应）</sub>
    </td>
    <td width="34%" align="center">
      <img src="docs/acceptance/macos-tray/tray-menu.png" alt="macOS 托盘中文菜单" /><br />
      <sub><b>托盘三项菜单</b>（打开 / 隐藏 / 退出）</sub>
    </td>
  </tr>
</table>

### Linux 桌面实窗截图

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-overview.png" alt="Linux KDE 流量总览" /><br />
      <sub><b>KDE Plasma 总览</b>（独立桌面会话渲染）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-wayland-gnome-mutter.png" alt="Linux Wayland GNOME（Mutter）" /><br />
      <sub><b>Wayland · GNOME（Mutter 46.2，嵌套）</b>（自绘标题栏与三键）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-002-x11-xfwm4-compositor.png" alt="Linux X11 Xfwm4 合成器窗口" /><br />
      <sub><b>X11 · Xfwm4（开启合成器）</b>（客户端边框与阴影）</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/acceptance/linux-kde-tray.png" alt="Linux KDE StatusNotifier 托盘菜单" /><br />
      <sub><b>KDE StatusNotifier 托盘</b>（图标与菜单）</sub>
    </td>
  </tr>
</table>

更多 0.01 独立 X11 虚拟屏幕验收图：[端口多选](docs/acceptance/linux-001-ports.png)、[窄窗深色端口页](docs/acceptance/linux-001-ports-compact.png)和[依赖检查](docs/acceptance/linux-001-requirements.png)。使用临时回环端口，未接管宿主网络。[实窗范围与限制](docs/R12_WINDOW_ACCEPTANCE.md#版本-001-实窗)。

---

## 核心特性

- **原生三端桌面体验**：
  - **Windows 11/10**：应用自绘标题栏与三个按钮，保留系统贴靠布局（Snap Layouts）和双击最大化、Fluent 磨砂材质（`Auto` / `Mica` / `Mica Alt` / `Acrylic` / 纯色）、系统强调色同步、工作集内存裁剪、UAC 提权与二次验证闭环，以及后台服务（`ProxyFilterService`）。
  - **macOS**：应用自绘标题行，系统红黄绿交通灯放在行内，启动自动前置、菜单栏明暗自适应托盘图标与 macOS 环回进程归因。
  - **Linux**：StatusNotifier（KDE/桌面）托盘、单实例 Unix Socket 窗口唤醒、XDG 标准数据目录、X11 HiDPI 自适应缩放；默认由应用自绘标题栏与三个按钮（X11 有无合成器、GNOME/KDE/Sway 等 Wayland 都一样），设置页可改用窗口管理器的系统外框，重启后生效。
- **三态主题与流畅动效**：支持 `Auto`（实时跟随系统）/ `Light` / `Dark` 及以按钮为圆心的圆形涟漪扩散切换、导航栏 2D 滑块与页面切换动画（可在设置关闭）。
- **四语种与外部 JSON 语言包**：内置 **简体中文 / 繁體中文 / English / 日本語**（首次启动匹配系统语言），支持外部 JSON 语言包热加载，缺失键自动回退英文；启动配置异常时弹出中英文双语诊断窗口（支持打开数据目录与复制错误码）。
- **紧凑型高效表格与规则引擎**：
  - 虚拟列表连续滚动不分页，原生提取 `.exe` 应用图标，支持整行 6 点拖拽手柄（`⋮⋮`）调整规则优先级；
  - 一次性进程快照（按瞬时速率优先排序，支持 Shift/Ctrl 多选导入）；
  - 弹窗集中管理配置档案与在线源码编辑器，支持 **TOML / JSON / Clash YAML / Proxifier PPX** 导入导出。

---

## 代理端口与小工具

- **[代理端口](docs/PROXY_PORTS.md)** 可独立运行最多 32 个 HTTP / SOCKS5 入口。每个入口分别选择监听网卡、出口网卡、跟随分流规则、固定直连或固定节点／代理组。列表显示实时速率、累计流量和活动连接。局域网入口需要明确的客户端白名单。
- **[端口占用与地址工具](docs/PORT_LOOKUP.md)** 支持按端口、范围、程序、PID、协议、状态和 IPv4/IPv6 地址查询，支持冻结、排序和复制。地址工具可离线计算 CIDR 和转换端点。
- **[无线网络](docs/WIFI.md)** 可为多张无线网卡配置已保存网络及优先级。按需启用，默认每 30 秒检查一次。
- **[IP 信息](docs/IP_INFO.md)** 支持公网地址归属和双栈出口查询，服务不可用时自动切换。服务器地址和节点实际出口分别缓存。支持[批量管理节点](docs/NODE_BATCH.md)及[规则和连接多选](docs/TABLE_BATCH.md)。
- **[IPv6](docs/IPV6_TUN.md)** 可用于显式代理、地址规则和应用分流。TUN 的系统级 IPv6 路由默认关闭，停止 TUN 后再调整。

## 三端引擎能力矩阵

所有透明接管模式均坚持**不注入第三方进程**（不使用 DLL 注入或 Winsock LSP）：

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
| **独立代理端口** | 全平台 | 普通回环端口无需管理员 | `HTTP` / `HTTP CONNECT` / `SOCKS5 TCP+UDP`。选用某个回环端口作为系统代理须确认，停用或退出时尝试还原 |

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

用 Tab 和 Shift+Tab 移动焦点，Enter 或空格激活。读屏器可以读取侧栏、分段选项、状态和下载进度。跨平台读屏验收范围见[实窗记录](docs/R12_WINDOW_ACCEPTANCE.md)。

自动化工具先运行 `proxyfilter --help`，再读取随包的 [agent-readme.md](agent-readme.md)。CLI 可直接调用，无需 MCP 服务。空目录无窗口启动默认运行 TUN。已有独立端口、未启用主引擎自启且未选旧 Mixed 时只运行启用的端口。指南提供仅回环的隔离样例。

默认数据目录在 Windows 为 `%LOCALAPPDATA%\ProxyFilterGUI`，Linux 为 `$XDG_DATA_HOME/proxyfiltergui`（未设置则为 `~/.local/share/proxyfiltergui`），macOS 为 `~/Library/Application Support/ProxyFilterGUI`。安装版和便携版都写这里，不在程序旁边生成配置；Linux 和 macOS 首次启动会把旧版的 `~/ProxyFilterGUI` 整目录移过来。

| 参数 | 说明 |
| :--- | :--- |
| `--version` 或 `-V` | 打印 `ProxyFilterGUI 0.01` 后退出，不创建数据目录 |
| `--data-dir <PATH>` | 指定隔离数据目录（便于多开测试或便携运行） |
| `--minimized` | 启动后最小化至系统托盘 |
| `--headless` | 无窗口纯后台核心模式 |
| `--run-for <SECONDS>` | 无窗口模式运行指定秒数后自动退出 |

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
│   └── proxyfilter/         # GPUI Kit 桌面壳、Windows/macOS/Linux 托盘与服务、4 语言 JSON 包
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
