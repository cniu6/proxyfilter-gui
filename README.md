<div align="center">

<img src="crates/proxyfilter/resources/icons/logo-128.png" width="76" height="76" alt="ProxyFilterGUI Logo" />

# ProxyFilterGUI

**轻量、现代、原生 Rust 打造的 Windows 代理分流与流量管理桌面客户端**

*Lightweight, native Rust desktop proxy router and traffic splitter for Windows — built with GPUI Kit & Tokio.*

[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%200.8-6f42c1)](https://gpui-kit.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2011%20%7C%2010-0078d4?logo=windows)](https://github.com/cniu6/proxyfilter-gui)
[![License](https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-blue)](Cargo.toml)

[快速开始](#快速开始) · [核心特性](#核心特性) · [引擎层级](#引擎能力与层级定位) · [构建与测试](#从源码构建与测试) · [文档索引](#文档与架构)

</div>

---

## 简介

**ProxyFilterGUI** 将桌面图形界面与异步转发核心集成于单一原生可执行文件 `proxyfilter.exe` 中，无需 Electron 或 WebView2 运行时。程序默认克制运行：

- **默认不自动开启监听端口**，不自动修改系统代理、DNS、路由表或开机启动项；
- **内置不可删除的「默认保底规则」（默认动作：直连）**，确保未命中规则的流量不会意外断网；
- **纯本地运行**，不收集遥测，不向磁盘写入凭据、域名清单或原始通信内容。

---

## 核心特性

### 桌面体验与视觉体系
- **Windows 11 Fluent 原生风格**：基于 `GPUI Kit` 与 `windows-rs`，支持自适应磨砂材质（`Auto` / `Mica` / `Mica Alt` / `Acrylic` / 纯色）、系统强调色同步与无边框玻璃标题栏。
- **三态主题与流畅动效**：支持 `Auto`（实时跟随 Windows 外观）/ `Light` / `Dark` 及点击原点圆形涟漪切换，全站导航与分段切换统一配备 2D 滑块过渡动画（可在设置中关闭）。
- **低内存与后台保活**：支持失去焦点后释放空闲工作集、关闭窗口最小化到托盘，以及以无窗口 Windows 后台服务（`ProxyFilterService`）持续运行。
- **可扩展多语言体系**：内置 **简体中文 / 繁體中文 / English / 日本語**，首次启动自动匹配系统语言；支持在 `locales/<tag>/` 放入外部 JSON 语言包，缺失键自动回退至英文。

### 分流规则、配置与节点
- **统一数据表格与多视图**：连接记录、分流规则与代理节点共用一套 Argus 式紧凑表格，虚拟列表连续滚动不分页，支持列排序、原生提取 Windows `.exe` 应用图标与单行等高 `… +N` 折叠。
- **拖拽排序优先级**：规则按从上到下的顺序匹配，每行左侧提供 6 点拖拽手柄（`⋮⋮`），支持跨页拖拽与置顶/上移/下移/置底，右侧提供一键启用开关。
- **一次性进程快照弹窗**：按需抓取当前系统进程列表（含图标、端口、网卡与瞬时速率优先排序），支持搜索、Shift/Ctrl 多选与一键导入规则。
- **集成式配置与文件管理**：在分流规则页直接弹窗管理多份配置档案，内置实时校验的源码编辑器，支持 **TOML / JSON / Clash YAML / Proxifier PPX** 导入与归一化。
- **代理节点与代理组**：支持无认证 `SOCKS5` 与 `HTTP CONNECT` 上游节点（含 IPv4 / IPv6），支持代理组（手动选择、故障转移、负载均衡）与 TCP 连通探测。

### 转发、防环与诊断
- **并发 Mixed 端口与本机 PAC**：支持 `HTTP CONNECT`、`SOCKS5 TCP` 及 `SOCKS5 UDP ASSOCIATE`（按规则对 UDP 分流或单独控制），可与本机 `/proxy.pac` 地址并发开启。
- **代理防环与 DNS 保护**：内置自循环与主流代理核心（Clash / FlClash / Mihomo / v2rayN / sing-box / Xray 及其内置 DNS）识别绕过机制，防止回环死循环。
- **可视化总览与纯内存日志**：首页按 TCP / UDP 分别统计活跃连接并展示会话内累计流量与分流路径；设置页提供 **10 MiB 纯内存实时日志流**（满额自动清空、永不落盘，支持分类过滤与关键词搜索）及「关于」页一键复制脱敏诊断信息。

---

## 引擎能力与层级定位

ProxyFilterGUI 在「代理分流引擎」页清晰划分上层应用代理到下层内核拦截的能力边界，当前状态严格区分「已实装可用」与「预留接口」：

| 层级 | 引擎模式 | 当前状态 | 适用场景与系统兼容边界 |
| :--- | :--- | :--- | :--- |
| **L1** | **Mixed 端口分流代理** (明文 `HTTP` / `HTTP CONNECT` / `SOCKS5` + UDP) | 已实装可用 | 仅监听回环地址（IPv4 / IPv6 / `localhost`），免管理员，跨 Windows 7–11 / Linux / macOS |
| **L2** | **本机 PAC + 可选系统代理** (`/proxy.pac` + `SystemProxyManager`) | 已实装可用 | 同端口并发提供 `/proxy.pac`，并支持可选一键写入 OS 系统代理（WinINet / macOS / Linux），停止或退出自动还原 |
| **L3** | **Winsock Hook 进程注入** | 诚实预留 | Winsock LSP 已弃用且现代 PPL/ACG 沙箱与反作弊拦截注入；绝不注入第三方进程 |
| **L4** | **套接字级直连网卡绑定** (`DirectNIC`) | 已实装可用 | Windows (`IP_UNICAST_IF`)、Linux (`SO_BINDTODEVICE`)、macOS (`IP_BOUND_IF`) 套接字级物理出口锁定，不改系统路由 |
| **L5** | **TUN 虚拟网卡** (`wintun.dll` / `/dev/net/tun` / `utun` + `smoltcp 0.14`) | 已实装可用 | 内置 `smoltcp` 双栈 TCP/UDP 协议栈与上游绕过路由；Windows 需管理员权限与签名 `wintun.dll`（兼容 Secure Boot & HVCI） |
| **L6** | **WFP Callout 内核重定向** | 诚实预留 | 需独立 EV/WHQL 签名 `.sys` 驱动；不加载未签名内核驱动 |
| **L7** | **Windows WFP 原生无驱动防火墙** (`BFE Dynamic Session`) | 已实装可用 | 零驱动内核态应用/CIDR/端口阻断与 QUIC/IPv6 防泄漏，兼容 Win7–11 (x64/ARM64) 与 HVCI，退出/崩溃自动清除 |
| **L8** | **Windows WinDivert 透明拦截** (ProxyBridge 架构) | 已实装可用 | 动态加载签名 `WinDivert.dll` + `WinDivert64.sys`，8 KB 无锁端口位图 + NAT 本地透明中继（Windows x64/x86，需管理员） |

> 完整的多系统版本兼容矩阵、Secure Boot / HVCI 约束及签名驱动放置路径详见 [docs/ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md](docs/ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md)。

---

## 快速开始

### 1. 构建并启动

Windows 环境需要 Rust stable（MSVC 工具链）、Visual Studio C++ 构建工具与 Windows SDK：

```powershell
cargo build --locked --release -p proxyfilter --bin proxyfilter
.\target\release\proxyfilter.exe
```

如需制作每用户 NSIS 安装包（需安装 [NSIS 3](https://nsis.sourceforge.io/)）：

```powershell
powershell -File installer\build.ps1
# 输出：dist\ProxyFilterGUI-Setup-0.1.0.exe
```

### 2. 基本使用流程

1. **启动监听**：进入 **代理分流引擎**，核对回环地址（默认 `127.0.0.1:17890`，支持 `[::1]:port` 或 `localhost:port`），点击 **启动监听**；按需开启「启动软件时自动开启监听端口」或并发的 **手动 PAC**。
2. **添加上游节点或代理组**：进入 **代理节点**，新增无认证 `SOCKS5` 或 `HTTP CONNECT` 上游节点（可选组合为代理组），并可点击 **探测** 检查 TCP 可达性；仅使用直连 / 网卡绑定 / 阻断规则时可不配置上游。
3. **配置分流规则**：进入 **分流规则**，可点击 **+ 添加**、**读取进程**（多选当前运行程序）或 **配置与文件**（切换档案 / 导入 TOML、JSON、Clash YAML、PPX）；拖拽左侧手柄调整顺序，通过 **规则试算** 验证命中结果。
4. **客户端接入与观测**：在目标应用中配置代理为本机监听地址（SOCKS5 或 HTTP CONNECT），随后在 **连接记录**、**流量总览** 与 **设置 → 实时内存日志** 中查看实时命中与流量去向。

### 3. 命令行参数与数据目录

默认数据目录为 `%LOCALAPPDATA%\ProxyFilterGUI`（同一目录采用单实例锁保护）：

| 参数 | 说明 |
| :--- | :--- |
| `--data-dir <PATH>` | 使用独立数据目录（便于多环境隔离或验收测试） |
| `--minimized` | 启动后最小化至系统托盘 |
| `--headless` | 无窗口模式运行核心转发服务（低内存占用） |
| `--run-for <SECONDS>` | 无窗口模式运行指定秒数后自动退出 |

---

## 从源码构建与测试

```powershell
# 代码格式与静态检查
cargo fmt --all -- --check
cargo clippy --locked --workspace --no-default-features -- -D warnings
cargo clippy --locked --workspace --all-targets -- -D warnings

# 跨平台核心测试与完整桌面测试
cargo test --locked --workspace --no-default-features
cargo test --locked --workspace --all-targets

# 规则匹配示例
cargo run --locked -p proxyfilter-core --example rule_preview
```

### GitHub Actions（仅手动触发）

[.github/workflows/ci.yml](.github/workflows/ci.yml) 仅配置了 `workflow_dispatch`，普通推送、PR 与标签**均不会**自动触发打包。需要云端验证或构建产物时，前往仓库 **Actions → ProxyFilterGUI → Run workflow**：

- `test`（默认）：在 Linux / macOS / Windows 上运行跨平台测试、格式检查与 Clippy；
- `build`：全部测试通过后构建 Windows x64 Release，并上传包含 `proxyfilter.exe` 与 `ProxyFilterGUI-Setup-*.exe` 的制品包 `proxyfilter-windows-x64-release`。

---

## 项目结构

```text
├── crates/
│   ├── proxyfilter-core/    # 配置模型、分流规则引擎、多格式交换、遥测与纯内存日志
│   ├── proxyfilter-engine/  # Mixed HTTP/SOCKS5/UDP 转发、本机 PAC、防环、进程与网卡接口
│   └── proxyfilter/         # GPUI Kit 桌面壳、托盘/Windows 服务集成、4 语言 JSON 包与诊断
├── installer/               # NSIS 安装脚本 (ProxyFilterGUI.nsi) 与构建脚本 (build.ps1)
├── docs/                    # 架构设计、UI 规范、主题材质、测试基线与路线图文档
└── .github/workflows/       # 手动触发的 test / build 工作流
```

## 文档与架构

- [文档总索引](docs/INDEX.md) · [单进程架构](docs/ARCHITECTURE.md) · [开发规范](CLAUDE.md)
- [引擎与分流规则](docs/ENGINES_AND_ROUTING.md) · [规则页与配置档案](docs/RULES_PAGE.md) · [高级防护与 DNS 防环](docs/ADVANCED_PROTECTION.md)
- [界面设计系统](docs/UI_DESIGN_SYSTEM.md) · [磨砂外观与主题动效](docs/APPEARANCE_AND_THEME.md) · [多语言与诊断日志](docs/LOCALIZATION_AND_DIAGNOSTICS.md)
- [安装、开机启动与内存优化](docs/INSTALL_STARTUP_AND_MEMORY.md) · [构建与验收基线](docs/TESTING.md) · [路线图与已知边界](docs/ROADMAP_AND_ISSUES.md)

---

## 许可证

本项目采用 [MIT](Cargo.toml) 与 [Apache-2.0](Cargo.toml) 双重开源许可证发布，您可任选其一遵守。
