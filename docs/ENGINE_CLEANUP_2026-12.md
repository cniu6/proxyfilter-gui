# 引擎清理记录（2026-12）：移除 WFP 内核重定向与进程注入

[文档索引](INDEX.md) · [引擎与分流](ENGINES_AND_ROUTING.md) · [项目说明](../README.md)

本次清理移除了两个长期难以开箱即用、或协议与兼容性受限的分流模式：**`WfpCalloutRedirect`（WFP 内核重定向）** 与 **`ProcessHook`（Windows / Linux 进程注入，含 `proxyfilter-hook` 与 `proxyfilter run`）**，并补充了连接列表的断开/停止/重启控制与缺失菜单图标。

## 清理范围

- 删除 Windows WFP 内核驱动目录 `windows/wfp-redirect/` 与 Rust 侧用户态模块 `crates/proxyfilter-engine/src/redirect/wfp_redirect*`。
- 删除注入库 crate `crates/proxyfilter-hook/`、发动机侧实现 `crates/proxyfilter-engine/src/redirect/inject/`、集成测试 `crates/proxyfilter-engine/tests/process_hook.rs` 与 `preload_hook.rs`、`crates/proxyfilter/src/core/run_program.rs`。
- 删除模式图标 `callout.svg` 与 `inject.svg`，从 `EngineMode`、`EngineRegistry`、`os_compat`、`elevation`、`cli_cmd`、引擎页及 14 种语言的 `engines.json` / `cli.json` 中移除对应条目。
- 移除 `Cargo.toml` 中的 `proxyfilter-hook` 成员，`crates/proxyfilter-engine/build.rs`、`installer/build.ps1`、`.github/workflows/ci.yml`、`.github/workflows/pr-full.yml`、`scripts/netns/run-all.sh` 中的注入库构建逻辑，`scripts/check-build-metadata.py` 中的 `proxyfilter_redirect.inf` 版本校验，以及 `third-party/components.toml` 与 `third-party/texts/minhook.txt` 中的 MinHook 记录。

## 清理原因

### 1. `WfpCalloutRedirect`（WFP 内核重定向）

- **缺少可直接复用的已签名驱动**：开源生态中未找到同时满足“把 TCP 连接重定向到任意本地代理 + 已有微软签名 + 许可与本项目 MIT 兼容”的驱动。WinDivert 与 WinpkFilter 均走包/帧层而非 ALE connect-redirect；Portmaster 与 Mullvad 为 GPL-3.0 且协议/用途不匹配；NetFilter SDK 为商业授权且标准二进制本身未签名；微软示例与社区仓库仅提供源码。
- **签名门槛持续抬高**：普通 Windows 10/11 默认拒绝未经过微软签名的内核驱动。向 Partner Center 提交认证签名或 WHQL 必须持有公司/个体户 EV 代码签名证书并绑定硬件开发者账号；2026 年 4 月起的 Windows 驱动策略又收紧了对旧交叉签名驱动的默认信任，长期分发需走完整 HLK/WHCP 测试。
- **自身尚未编译验证且仅管 TCP**：原源码未在真机完成编译、加载与 Driver Verifier 验证，且按设计只转发 TCP，UDP/QUIC/DNS 仍直连，无法替代 TUN、WinDivert 与 NDIS。
- **与成熟商业实现的对比与未来参考**：对 Proxifier v4.14 WFP Callout 架构的静态分析、与已移除 `proxyfilter_redirect.sys` 的差异对照及重启方案要点见 [Proxifier WFP 分析记录](archive/PROXIFIER_WFP_ANALYSIS.md)。

### 2. `ProcessHook`（进程注入）

- **协议不完整**：Windows 端只钩 `connect` / `WSAConnect` / `ConnectEx`，Linux 端 `LD_PRELOAD` 也只接管 libc `connect`，两者均不支持 UDP、QUIC 与 DNS。
- **覆盖面与兼容性差**：Windows 端跳过应用商店（AppContainer）应用、不走 Winsock 的程序、只写通配符的规则及管理员权限高于自身的程序，容易触发杀毒与反作弊拦截；停止引擎后 DLL 仍留在目标进程里直到其退出。Linux 端无法注入静态链接、Go、setuid/setgid、带文件能力或直接发系统调用的程序。
- **轮询扫描与漏连接（原 `watcher.rs`）**：Windows 监视器每 200 ms 调用一次 `CreateToolhelp32Snapshot` 遍历进程列表。单次快照耗时和内存开销本身不高（每秒约 5 次），但在没有目标新进程时属于持续无效轮询；更关键的是新启动程序在前约 200 ms 内建立的连接以及注入前已经打开的旧连接都会漏掉，想稳妥接管往往仍需重开目标软件。移除 `ProcessHook` 后该后台轮询线程一并彻底移除。

## 旧配置兼容性

按仓库规范（拒绝不能安全解释的输入，禁止静默扩大拦截范围），`WfpCalloutRedirect` 与 `ProcessHook` 已从 `EngineMode` 移除，且不静默改写为 `Tun`（原 `ProcessHook` 为免管理员、仅 TCP、仅规则点名程序，若自动改写为 `Tun` 会显著扩大接管范围）。加载含这两个旧值的配置时，会返回 `Issue::InvalidFields` 与 `field: active_engine` 诊断（不回显原始值），并在单元测试中固定该行为。

## 清理后的各端引擎盘点

| 系统 | 保留的接管模式 | 协议与现状 | 说明 |
| --- | --- | --- | --- |
| Windows | `TUN`（默认）、`WinDivert`、`NDIS`、叠加 `WFP-FW` | 主力三种均支持 IPv4/IPv6 的 TCP 与 UDP（不含 ICMP）；`WFP-FW` 仅拦截 | 三套驱动已通过 `installer/fetch_drivers.ps1` 与校验逻辑管理；`NDIS` 不处理 IP 分片与超 MTU 的 UDP 回包且仅限非商业用途；`WinDivert` 不支持 ARM64 |
| Linux | `TUN`（默认）、`nftables`、`eBPF`、`Gateway` | 全部主力模式均支持 TCP 与 UDP | `nftables`、`eBPF` 与 `Gateway` 均已在隔离网络命名空间实测，不依赖注入或外部签名 |
| macOS | `TUN`（默认）、`pf`、`NetworkExtension` | `TUN`（`utun`）已支持 TCP/UDP 并在 macOS 26.2 实机验证 | 仅剩两项有边界：`pf` 为实验且仅 TCP（不接管 root）；`NetworkExtension` 与已删除的 `WfpCalloutRedirect` 类似，需要 Apple 开发者签名、权限审批与公证才能分发。暂保留待维护者决定是否隐藏或移除 |

说明：`MixedInbound` 早已从三端「代理分流引擎」页面的可选接管模式中隐藏（见 `crates/proxyfilter/src/ui/views/engines/platform.rs`），目前仅作为「代理端口」页面的底层监听实现保留在枚举里。

## 同步补充：连接控制与菜单图标

- **主动断开连接**：在 `FlowGuard` 上增加协作式取消信号 `AbortSignal`，由 `TelemetryStore::close_connection` / `close_connections` / `close_process_connections` 统一触发，并接入 `transparent.rs`、`tun/upstream.rs`（TCP/UDP）、`mixed/tcp.rs` 与 `mixed/udp/outbound.rs`（覆盖全部保留引擎）。
- **停止与重启程序**：在平台层 `crates/proxyfilter-engine/src/process_control.rs` 中实现进程校验与控制，拒绝 PID 0、自身进程及系统关键进程；Windows 通过同一个打开的进程句柄调用 `QueryFullProcessImageNameW` 复核身份后再终止，防止 PID 复用误杀；重启仅在存在绝对路径可执行文件时执行，经确认框明示不保留原启动参数且未保存内容可能丢失。重启出来的程序权限不高于原来的：本程序以管理员身份运行时，Windows 交给资源管理器按当前桌面用户启动，Linux 换回原进程的用户、组和环境变量，macOS 不代为重启。
- **界面与图标**：连接页右键菜单、详情面板与批量操作条补充断开/重启/停止入口；新增 `control::menu_item_icon` 与 `control::menu_item_danger`，补齐连接菜单、连接批量栏、规则快捷栏、进程选择弹窗菜单、日志菜单、表头列菜单、页栏「更多」菜单、节点导出菜单、网卡选择按钮及引擎启停按钮的图标。
