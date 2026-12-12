# 02 · 八大流量劫持与网卡直连方案深度对比

> 返回总索引：[docs/INDEX.md](./INDEX.md)

---

## 1. 社区主流软件真实痛点汇总

| 软件 / 路线 | 核心优点 | 社区高频差评与工程痛点 |
| :--- | :--- | :--- |
| **Proxifier v4** *(WFP Callout 内核)* | 单进程直观、可接管 UWP/服务/WSL | 与 Xray/v2rayN 并存时容易陷入 DNS 无限循环并自动禁用远程解析；HTTP 代理无法走 UDP；部分强内核反作弊阻断驱动；Win11 大版本更新偶发 `SocketException`；闭源收费 |
| **ProxyBridge** *(WinDivert 过滤)* | 开源、无 DLL 注入即可抓 TCP + UDP/QUIC，原生拿 PID | `WinDivert.sys` 为公开抓包驱动，遇到 EAC / BattlEye / Vanguard / ACE 反作弊容易被拦截 |
| **SocksCap64 / ForceBindIP** *(Win DLL 注入)* | 免驱动、免内核签名 | Chrome/Edge **CIG (Code Integrity Guard)** 沙箱直接拦截未签名注入 DLL 导致崩溃；Go 原生系统调用绕过 `WS2_32.dll`；游戏反作弊 100% 检测 |
| **Clash / sing-box** *(TUN 虚拟网卡)* | 跨平台强、全协议支持 | Windows 未开 `strict_route` 时易发生多网卡 DHCP DNS 泄漏；UDP NAT 超时设置不当引发游戏掉线；短连接 UDP 归属存在 Socket 表竞态；关闭 TUN 立即断链 |

---

## 2. 同一核心下的 8 种引擎模式与当前实装状态

> **概念澄清**：Proxifier v4 底层并不是 Wintun 虚拟网卡（TUN），而是 **WFP Callout 内核连接重定向**；Clash / sing-box 才是 **TUN 虚拟网卡**。ProxyFiterGUI 将这 8 种路线全部统一在同一套 `RuleEngine` 与 `LoopGuard` 下：

| `EngineMode` | 实现原理 / 对应路线 | 当前状态 (`ImplementationStage`) | TCP | UDP | 进程归属 | CIG 沙箱 | 反作弊安全 | 关软件不断链 |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **`MixedInbound`** | 本地 HTTP CONNECT / SOCKS5 入站监听 | **已实装 (`Real`)** | ✅ | ⏳ (TCP已实装) | ⚠️ 端口反查 | ✅ | ✅ | ❌ |
| **`SystemProxyPac`** | WinINET 系统代理 + PAC 脚本 | **实验 (`Experimental`)** *(复用 Mixed 转发，写注册表待接)* | ✅ | ❌ | ❌ | ✅ | ✅ | ❌ |
| **`WinDivert`** | ProxyBridge 路线 (`NETWORK` + `SOCKET/FLOW`) | **预留 (`PreRegisteredStub`)** | ✅ | ✅ | ⭐⭐⭐⭐⭐ | ✅ | ❌ 核反敏感 | ❌ |
| **`Tun`** | Clash/sing-box 路线 (`wintun` + `smoltcp` + `strict_route`) | **预留 (`PreRegisteredStub`)** | ✅ | ✅ | ⭐⭐⭐⭐ | ✅ | ⚠️ | ❌ |
| **`WfpCalloutRedirect`** | Proxifier v4 (`ALE_CONNECT/BIND_REDIRECT`) | **预留 (`PreRegisteredStub`)** | ✅ | ✅ | ⭐⭐⭐⭐⭐ | ✅ | ⚠️ 需 EV/WHQL | ✅ (Bind 模式) |
| **`WfpFirewall`** | Windows 原生 `Fwpm*` 防火墙/接口隔离 | **预留 (`PreRegisteredStub`)** | ✅ | ✅ | ⭐⭐⭐⭐⭐ | ✅ | ✅ **100%** | ✅ |
| **`DirectNic`** | **内核路由 / `IP_UNICAST_IF` 物理网卡直连** | **预留 (`PreRegisteredStub`)** *(网卡枚举已实装)* | ✅ | ✅ | ⭐⭐⭐⭐⭐ | ✅ | ✅ **100%** | ✅ **100%** |
| **`WinsockHook`** | ForceBindIP / SocksCap64 (`WS2_32.dll` 注入) | **预留 (`PreRegisteredStub`)** | ✅ | ✅ | ⭐⭐⭐⭐⭐ | ❌ CIG 崩溃 | ❌ 高危 | ✅ (`IP_UNICAST_IF`) |

---

## 3. 「关软件不断链」指定网卡设计原理

要做到指定某软件直接走物理网卡 A，且关闭 ProxyFiterGUI 后已建立的下载、游戏或 SSH 连接 **不中断**，核心原则是：**数据包绝对不经过任何用户态中继**。

1. **方案 A — 内核路由写表 (`CreateIpForwardEntry2` + `InterfaceLuid`)**：将特定目标网段的出站路由指向目标物理网卡 LUID，流量完全由 Windows 内核转发。
2. **方案 B — 建连期绑定 (`IP_UNICAST_IF` / `ALE_BIND_REDIRECT`)**：仅在 `socket()`/`connect()` 瞬间绑定接口索引，握手完成后数据面直接走物理网卡。
3. **方案 C — WFP 原生接口隔离 (`FWPM_CONDITION_IP_LOCAL_INTERFACE`)**：通过 Windows 原生防火墙允许目标 `.exe` 仅在指定物理网卡通信，零第三方驱动且反作弊安全。

---

## 4. 跨平台后端对应表（预留统一抽象）

| 能力 | Windows | macOS | Linux |
| :--- | :--- | :--- | :--- |
| **TUN 虚拟网卡** | `wintun.dll` + `smoltcp` | `utun` + `smoltcp` | `/dev/net/tun` + `smoltcp` |
| **透明拦截 / 重定向** | WinDivert / WFP Callout | `NETransparentProxyProvider` / `pf` | `eBPF cgroup/sock_ops` + `nftables TPROXY` |
| **轻量进程级 Hook** | `WS2_32.dll` Detours (`WinsockHook`) | `DYLD_INSERT_LIBRARIES` | `LD_PRELOAD` (`proxychains` 路线) |
| **系统自启动** | Registry Run / Task Scheduler | `LaunchAgents` / `SMAppService` | `~/.config/autostart/*.desktop` / `systemd` |
