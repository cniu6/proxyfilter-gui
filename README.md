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

**ProxyFilterGUI** 将桌面图形界面与异步网络分流核心集成于单一原生可执行文件中，无需 Electron 或 WebView2 运行时（Windows Release 可执行文件仅 **15.2 MiB**，静态闲置与后台内存极低）。程序坚持克制与透明原则：

- **默认不开启本地监听端口**，不私自修改系统代理、DNS、路由表或开机启动项；
- **内置不可删除的「默认保底规则」（默认动作：直连）**，且支持自由开关与拖拽调整优先级，确保未命中规则流量不会意外断网；
- **纯本地零遥测**，所有命中日志与 10 MiB 诊断日志流仅驻留内存，不向磁盘写入凭据、域名清单或原始通信内容。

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

### macOS / Linux 端实机截图（待补充）

> 当前仅在 **Windows** 本机完成实机构建与多页面示例流量截图采集；**macOS**（红绿灯拖拽标题栏、菜单栏自适应托盘、Network Extension / pf）与 **Linux**（KDE StatusNotifier 托盘、nftables / eBPF）的实机截图槽位暂空，待对应真机运行后补齐。
>
> 历史阶段性跨平台验收记录可参考 [docs/R12_WINDOW_ACCEPTANCE.md](docs/R12_WINDOW_ACCEPTANCE.md)。

---

## 核心特性

- **原生三端桌面体验**：
  - **Windows 11/10**：Fluent 磨砂材质（`Auto` / `Mica` / `Mica Alt` / `Acrylic` / 纯色）、系统强调色同步、工作集内存裁剪、UAC 提权与二次验证闭环，以及后台服务（`ProxyFilterService`）。
  - **macOS**：原生红黄绿交通灯拖拽标题栏、启动自动前置、菜单栏明暗自适应托盘图标与 macOS 环回进程归因。
  - **Linux**：StatusNotifier（KDE/桌面）托盘、单实例 Unix Socket 窗口唤醒、XDG 标准数据目录、X11 HiDPI 自适应缩放与无合成器 X Shape 裁边自绘边框。
- **三态主题与流畅动效**：支持 `Auto`（实时跟随系统）/ `Light` / `Dark` 及以按钮为圆心的圆形涟漪扩散切换、导航栏 2D 滑块与页面切换动画（可在设置关闭）。
- **四语种与外部 JSON 语言包**：内置 **简体中文 / 繁體中文 / English / 日本語**（首次启动匹配系统语言），支持外部 JSON 语言包热加载，缺失键自动回退英文；启动配置异常时弹出中英文双语诊断窗口（支持打开数据目录与复制错误码）。
- **紧凑型高效表格与规则引擎**：
  - 虚拟列表连续滚动不分页，原生提取 `.exe` 应用图标，支持整行 6 点拖拽手柄（`⋮⋮`）调整规则优先级；
  - 一次性进程快照（按瞬时速率优先排序，支持 Shift/Ctrl 多选导入）；
  - 弹窗集中管理配置档案与在线源码编辑器，支持 **TOML / JSON / Clash YAML / Proxifier PPX** 导入导出。

---

## 三端引擎能力矩阵

所有透明接管模式均坚持**不注入第三方进程**（不使用 DLL 注入或 Winsock LSP）：

| 引擎模式 | 支持平台 | 权限与前置条件 | 能力说明 |
| :--- | :--- | :--- | :--- |
| **TUN 虚拟网卡** (`smoltcp 0.14`) | Windows / Linux / macOS | 管理员 / root；Win 需 WHQL 签名 `wintun.dll` | **默认推荐**：双栈 TCP/UDP 全应用透明接管，内置上游绕过路由，支持安全启动与 HVCI |
| **WinDivert 透明拦截** | Windows | 管理员 + `WinDivert.dll` / `WinDivert64.sys` | 借鉴 ProxyBridge 架构，8 KB 无锁端口位图 + NAT 中继，适合虚拟网卡与 VPN 冲突场景 |
| **WFP Callout 内核重定向** | Windows | 管理员 + 微软签名驱动 `proxyfilter_redirect.sys` | 内核网络栈直转回环端口并携带进程归属（不建虚拟网卡，驱动工程位于 `windows/wfp-redirect/`） |
| **nftables 按程序重定向** | Linux | root + `nft` + cgroup v2 | 在独立 `inet proxyfilter` 表中接管 TCP/UDP，停止后自动清理整张表 |
| **eBPF 连接钩子** | Linux | root + cgroup v2 + Linux 5.14+ | 内核态挂载 cgroup socket 钩子改写目标地址，进程退出自动卸载，不碰防火墙 |
| **Network Extension 透明代理** | macOS | 签名应用包（系统扩展目录 `macos/NetworkExtension/`） | 苹果官方支持的按应用 TCP/UDP 透明代理，免 root（首次需在系统设置允许扩展） |
| **pf 防火墙重定向** | macOS | root | 使用独立 pf 锚点转发普通应用 TCP 连接并结合 `DIOCNATLOOK` 反查进程 |
| **Windows WFP 原生防火墙** | Windows | 管理员（免额外驱动） | 零驱动 BFE 动态会话，按应用/CIDR/端口执行阻断与防泄漏，退出/崩溃内核自动清除 |
| **指定网卡出站** (`DirectNIC`) | Windows / Linux / macOS | 管理员 / root | 零端口锁定物理网卡出口（`IP_UNICAST_IF` / `SO_BINDTODEVICE` / `IP_BOUND_IF`），支持缺失网卡自动回退或阻断 |
| **Mixed 本地端口 + 一键系统代理** | 全平台 | **免管理员权限** | 本机回环 `HTTP` / `HTTP CONNECT` / `SOCKS5 TCP+UDP`，支持 Clash 式一键直连写入系统代理并在停止/退出自动还原 |

---

## 下载与打包方案

### 获取版本与更新

**设置 → 关于** 首次打开时从 [GitHub Releases](https://github.com/cniu6/proxyfilter-gui/releases) 检查正式版。尚未发布时会提示等待。连接失败可填入本次会话的 HTTP(S) 正向代理后重试。发现更新会显示版本和说明，确认下载后可查看进度或取消。安装前再次核对 SHA-256，安装版打开系统向导，便携版保留旧程序并在下次启动生效。参见[更新与无障碍说明](docs/UPDATES_AND_ACCESSIBILITY.md)。

| 平台 | 构建入口 | 分发内容 |
| --- | --- | --- |
| Windows x64 便携版 | `powershell -File installer/build.ps1 -PortableOnly` | 单 EXE 与含指南、许可的 ZIP。默认内嵌经过校验的 Wintun 和 WinDivert，启用相应引擎时才释放所需文件 |
| Windows x64 安装版 | `powershell -File installer/build.ps1`，需 NSIS 3 | 另生成每用户安装向导。普通 `cargo build` 和 `-SkipDrivers` 均不自动下载驱动 |
| Linux / macOS | [本机打包步骤](docs/UNIX_PACKAGING.md) | x64、arm64 便携包和更新用原始程序，另可生成 Linux `.deb` 或 macOS `.pkg` |
| GitHub Actions | [手动工作流](.github/workflows/ci.yml) 的 `build` | 检查通过后上传 Windows 制品，需另行创建正式 Release |

### 键盘、读屏与命令行

用 Tab 和 Shift+Tab 移动焦点，Enter 或空格激活。读屏器可以读取侧栏、分段选项、状态和下载进度。跨平台读屏验收范围见[实窗记录](docs/R12_WINDOW_ACCEPTANCE.md)。

自动化工具先运行 `proxyfilter --help`，再读取随包的 [agent-readme.md](agent-readme.md)。CLI 可直接调用，无需 MCP 服务。无窗口启动会立即运行所选引擎，空目录默认 TUN。指南提供仅回环的隔离样例。

默认数据目录在 Windows 为 `%LOCALAPPDATA%\ProxyFilterGUI`，Linux 为 `$XDG_DATA_HOME/proxyfiltergui`（未设置则为 `~/.local/share/proxyfiltergui`），macOS 通常为 `~/ProxyFilterGUI`。

| 参数 | 说明 |
| :--- | :--- |
| `--data-dir <PATH>` | 指定隔离数据目录（便于多开测试或便携运行） |
| `--minimized` | 启动后最小化至系统托盘 |
| `--headless` | 无窗口纯后台核心模式 |
| `--run-for <SECONDS>` | 无窗口模式运行指定秒数后自动退出 |

---

## 从源码构建与测试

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

## 许可证

本项目采用 [MIT](LICENSE) 开源许可证发布。
