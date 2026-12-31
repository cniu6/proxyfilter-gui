# Proxifier v4.14 静态分析记录与 WFP 驱动方案对照

[文档索引](../INDEX.md) · [一手资料](../REFERENCES.md) · [引擎清理记录](../ENGINE_CLEANUP_2026-12.md) · [引擎与分流](../ENGINES_AND_ROUTING.md)

记录日期：2027-01-01。本页留存对 Proxifier Windows v4.14 标准版流量接管机制的静态分析结果、与本仓库历史自研驱动 `proxyfilter_redirect.sys` 的逐项对比，以及未来若重启自研 WFP Callout 驱动时的参考方案。

## 分析对象与边界

| 文件 | 版本 | 架构与签名 | 说明 |
| --- | --- | --- | --- |
| `ProxifierSetup.exe` | 4.14.0.1 | x86 安装器，Inno Setup 6.1.0 (u)，VentoByte SL 有效数字签名 | 仅核对签名与封装格式，未执行安装 |
| `Proxifier.exe` | 4.14.0.1 | x64 (`0x8664`)，第三方汉化未签名副本 | 主要分析对象，PDB 路径含 `ProxifierWin4\Proxifier\x64\Release\Proxifier.pdb` |
| `ServiceManager.exe` | 1.2.0.2 | x86 (`0x14c`)，第三方汉化未签名副本 | 服务管理辅助程序，PDB 路径含 `ProxifierWin4\ServiceManager\Release\ServiceManager.pdb` |
| `ProxyChecker.exe` | 1.57.0.2 | 第三方汉化未签名副本 | 仅导入标准 `WS2_32.dll` 客户端调用 |

- **分析工具**：IDA Professional 9.5（`idat.exe` + Hex-Rays 反编译）与 `pefile` 导入/字符串核对。
- **未执行范围**：因 `CN` 目录下二进制为无签名修改版，且执行安装器会加载内核驱动并改动宿主机网络栈，未做动态调试、未运行任何目标文件、未触碰授权或注册相关逻辑。因本机无 Inno Setup 解包工具，未直接拆解 `ProxifierDrv.sys` 本体，驱动协议由用户态 `CNetFltEngineDrvApi` 与 IOCTL 封装反推得到。

## 结论：不是 TUN，而是 WFP Callout 驱动 + 用户态中继

静态分析未发现 `Wintun`、`TAP`、`WinDivert`、`NDIS LWF`、`WSC*`（Winsock LSP）或远程进程注入 API 调用；代码中仅有的 `SetWindowsHookExW` 调用全部来自 MFC 框架自身的界面钩子（`_AfxCbtFilterHook`、`_AfxMsgFilterHook`、`CMFCToolBar::ToolBarMouseHookProc`、`CDialogImpl::DialogMouseHookProc`）。

- **Windows 标准版 v4.14**：打开内核设备 `\\.\ProxifierDrv`（WFP Callout 驱动），由用户态类 `CNetFltEngineDrvApi` 通过重叠 `DeviceIoControl` 驱动事件队列与重定向决策。
- **Windows 便携版**：官方说明使用独立便携引擎（非内核驱动），见[一手资料](../REFERENCES.md)。
- **macOS 版**：官方基于苹果 `NETransparentProxyProvider`（Network Extension 流级透明代理），同样不是 `utun` 包级 TUN。容易与 TUN 混淆通常源于：把 Clash/mihomo、sing-box、v2rayN 等工具的 TUN 模式记串；把 macOS 系统扩展的 VPN 样式配置口语称为 TUN；或在本项目文档里与替代默认引擎 Wintun TUN 并列对照。

```mermaid
flowchart LR
    App["目标应用发起 TCP / UDP(DNS)"] --> WFP["ProxifierDrv.sys (WFP Callout 驱动)"]
    WFP -->|"IOCTL 0x120014 事件队列 (case 2: 连接)"| Loop["Proxifier.exe 事件线程 (CNetFltEngineDrvApi)"]
    Loop --> Handler["工作线程: 绑定回环监听 (127.0.0.1 / ::1)"]
    Handler -->|"IOCTL 0x12001C ProcessRedirect (目标 sockaddr)"| WFP
    WFP -->|"内核改写目的地至本地监听端口"| Accept["WSAAccept 接管连接"]
    Accept --> Upstream["按规则直连或转发上游代理"]
    WFP -->|"IOCTL 0x120014 事件队列 (case 3: DNS/UDP)"| Dns["用户态 DNS 处理 + ComposeIpPacket"]
    Dns -->|"IOCTL 0x120018 InjectUdp (原始 IP+UDP 包)"| WFP
```

## IOCTL 与事件协议（由 `Proxifier.exe` 反推）

所有控制码均经 `sub_140003CF0`（`DeviceIoControl` + `OVERLAPPED` + `GetOverlappedResult`）发出，符合 `CTL_CODE(0x12, func, METHOD_BUFFERED, FILE_ANY_ACCESS)` 编码规则：

| 控制码 | 对应函数 | 方向与载荷 | 用途 |
| --- | --- | --- | --- |
| `0x120004` | `sub_14007F060`、`sub_1400640A0` | 无输入输出 | 启动引擎（收到自动停止事件时会重发重启） |
| `0x120008` | `sub_14007DF60` | 无输入输出 | 进程退出时停止引擎 |
| `0x12000C` | `sub_14007F060` | 输出 4 字节 uint32 | `GetDriverVersion`，客户端硬编码校验 `== 120` |
| `0x120010` | `sub_14007ECE0` → `sub_1400045D0` | 输入 `0xC838`（51,256）字节 | `SetConfig`：头长、`GetCurrentProcessId()`（免拦截防死循环）、标志位（UDP 阻断：`8` 为 443 端口、`16` 为全部端口）及最多 10 组可选 pattern/mask（每组 ≤ 255 字节；该调用点传入空列表，具体用途未深追） |
| `0x120014` | `sub_1400041B0` | 输出变长（初始 304 字节） | 拉取 `CNfeEvent`；返回 `ERROR_INSUFFICIENT_BUFFER(122)` 时自动扩容重试 |
| `0x120018` | `sub_140065DB0` | 输入 56 字节头 + 原始 IP+UDP 包 | `InjectUdp`：回注用户态拼装的 IPv4+UDP（28B 头）或 IPv6+UDP（48B 头）包 |
| `0x12001C` | `sub_140065460` | 输入 304 字节结构 | `ProcessRedirect`：偏移 184 句柄、偏移 204 动作码（`1` 或 `2`）、偏移 276 目标 `sockaddr_in`/`sockaddr_in6` |
| `0x120020` | `sub_140003FE0` | 输出 12 字节 | `GetStat`：校验首字段 `== 12`，含 `activeFlowCount` 与 `activeRedirectCount` |

事件循环 `sub_1400640A0` 按 `CNfeEvent` 偏移 `+32` 的类型值分发：

- `case 1`：引擎状态与冲突告警，直接检查 `FWPS_PACKET_INJECTED_BY_OTHER`（提示检测到第三方 DNS 过滤驱动）和 `FWPS_PACKET_PREVIOUSLY_INJECTED_BY_SELF`；引擎被自动停止时重发 `0x120004` 重启。
- `case 2`：新连接事件（含协议 `6`/`17` 与源/目的 `sockaddr`）。为每条事件起工作线程 `sub_1400658B0` → `CConnectionHandler`（`sub_1400276F0`）；需要接管时 `sub_140029D10` 绑定回环监听口（`127.0.0.1`/`::1` 或指定接口地址）并 `listen(backlog=0x7FFFFFFF)`，`sub_140065460` 提交 `ProcessRedirect (0x12001C)`，`sub_14002B490` 用 `select` + `WSAAccept` 收下连接并设置 `SIO_KEEPALIVE_VALS`（`0x98000004`，30s/1s）。
- `case 3`：UDP/DNS 包事件（`sub_140065DB0`），载荷上限 5000 字节（`0x1388`）。用户态处理后调用 `sub_14005E160`（`ComposeIpPacket`）组包，再经 `0x120018` 回注内核。
- `case 4` / `case 5`：维护内部红黑树（`qword_1404126A0`）中的宽字符串关联项。

服务模式配套方面，`ServiceManager.exe` 将 `Proxifier.exe service-mode` 注册为依赖 `ProxifierDrv` 的 Windows 服务；GUI 与服务之间通过命名管道 `\\.\pipe\proxifier` 与互斥量 `Global\ProxifierServiceRunning` 协调。

## 与本仓库历史驱动 `proxyfilter_redirect.sys` 的对比

本仓库曾在提交 `406b26f4` 新增过完整的自研 Windows WFP Callout 重定向驱动 `windows/wfp-redirect/`（11 个文件，经 `44e9622c` 将 `FAST_MUTEX` 换为 `ERESOURCE` 并启用 `NonPagedPoolNx`、`d23cb425` 加固后，于 `3e91fdbf` 随 `ProcessHook` 一并删除，删前 1402 行，详见[引擎清理记录](../ENGINE_CLEANUP_2026-12.md)）。

| 维度 | 历史 `proxyfilter_redirect.sys` | Proxifier v4.14 `ProxifierDrv.sys` |
| --- | --- | --- |
| 核心层与机制 | WFP `FWPM_LAYER_ALE_CONNECT_REDIRECT_V4/V6` Callout + 动态会话 | WFP Callout 驱动（`\\.\ProxifierDrv`） |
| 防死循环 | 内核记录调用进程 PID，跳过 PID ≤ 4、本机/回环/链路本地/组播与已重定向连接 | 经 `0x120010` 下发 `GetCurrentProcessId()` 与配置标志位 |
| 决策与改道时机 | 内核先把全部非排除 TCP 连接改到固定回环端口，用户态用 `SIO_QUERY_WFP_CONNECTION_REDIRECT_CONTEXT` 取回 32 字节上下文后分流 | 内核先报 `case 2` 连接事件，用户态判定后按需绑定监听口，再经 `0x12001C` (`ProcessRedirect`) 放行或改道 |
| UDP / DNS | 不处理（UDP、QUIC、DNS 保持直连） | `case 3` + `0x120018` (`InjectUdp`) 处理并回注 UDP/DNS，且支持内核级阻断 UDP 443 / 全部端口 |
| 签名与落地 | 无 EV 证书与 WHQL/HLK，未真机编译验证，已移除 | 商业公司 VentoByte SL 正式签名随安装包分发 |

## 方案取舍与未来重启参考

当前仍维持[引擎清理记录](../ENGINE_CLEANUP_2026-12.md)的决定：**不重启自研 WFP 内核重定向驱动**。Windows 10/11 默认拒绝未签名驱动，微软认证/WHQL 签名需要公司或个体户 EV 代码签名证书、硬件开发者账号与 HLK/WHCP 测试，且 2026 年 4 月起的策略收紧了旧交叉签名信任。现阶段 Windows 侧继续以 `TUN`（WHQL 签名 `wintun.dll`；远端 `origin/main` 已合入 `system_stack.rs` 以绕开用户态 `smoltcp` TCP 瓶颈）、`WinDivert`（批量收发优化）与 `NDIS`（WinpkFilter，仅非商业）配合零驱动 `WfpFirewall`（仅拦截）覆盖主场景。

未来若具备 EV 签名、硬件开发者账号与 HLK 测试条件并决定重新立项 WFP Callout 驱动，参考方案要点如下：

- **改为按需重定向**：不再无条件把所有非排除 TCP 绕回固定回环端口，而是参考 Proxifier 先上送连接元数据、仅对命中代理或需中继的连接下发重定向地址，直连流量原地放行。
- **补齐 UDP / DNS 路径**：至少支持内核级 UDP 443（QUIC）/全端口阻断与 DNS UDP 包上送回注，并检测第三方注入标记（如 `FWPS_PACKET_INJECTED_BY_OTHER`）给出明确诊断。
- **保留历史驱动的安全约束**：继续采用动态 WFP 会话（句柄关闭或进程崩溃即自动清除过滤器）、`KeEnterCriticalRegion()` + `ERESOURCE` 保障 `PASSIVE_LEVEL` 调用 `Fwpm*`、`NonPagedPoolNx` 零化分配（兼容 HVCI），以及严格的自身 PID 与回环/链路本地/组播/已重定向免拦截。
- **准入门槛**：合入默认构建前必须在隔离 Windows 10/11（含开启 Secure Boot 与 HVCI）环境下完成编译、Driver Verifier、第三方杀软/DNS 过滤共存测试及 WHCP/HLK 签名验收。
