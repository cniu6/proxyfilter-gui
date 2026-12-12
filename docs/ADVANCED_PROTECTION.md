# 03 · 高级防护、DNS 防循环与自启动机制

> 返回总索引：[docs/INDEX.md](./INDEX.md)

---

## 1. 对照 Proxifier「高级」菜单的完整功能映射

对应截图中 Proxifier 的「配置文件 -> 高级(A)」菜单，本项目已在 [protection.rs](../crates/proxyfiter-core/src/protection.rs) 与 [loop_guard.rs](../crates/proxyfiter-engine/src/loop_guard.rs) 逐项建模并接入控制面（部分已接入 `MixedInbound` 真实转发）：

| 菜单项 | 本项目字段 / 函数 | 实现状态 | 说明 |
| :--- | :--- | :--- | :--- |
| **密码加密(P)...** | `ProfileEncryptionConfig` (`argon2id-v1`) | 预留 Schema | 非破坏性预留加密元数据、盐与校验哈希，方便后续加解密模块叠加 |
| **服务及其他用户(S)...** | `ServiceScopeConfig` | 预留 Schema | 配置 `handle_system_services` / `handle_other_users` 与服务名 |
| **HTTP 代理服务器(H)...** | `HttpProxyCompatConfig` | 预留 Schema | 控制 `CONNECT` Keep-Alive、Host 头规范化与自定义 `Proxy-Agent` |
| **DNS 与 IP 泄防护模式** | `dns_ip_leak_protection` + `Ipv6LeakPolicy` | **已接入 Mixed** | 代理仅支持 IPv4 且目的为 IPv6 时直接拦截（记录 `IPv6 防泄漏拦截`） |
| **处理直接连接(D)** | `handle_direct_connections` | **已接入 Mixed** | 开启时直连流量纳入连接日志与用量统计；关闭时放行并跳过流表写入 |
| **UDP 4 项策略** | `UdpPolicy` (`BypassUdp` / `BlockQuic443OnRuleMatch` / `BlockAllUdpOnRuleMatch` / `ProxyUdpViaSocks5`) | 配置已全备；UDP 转发待 Phase 2 | 涵盖绕过 UDP、阻断 QUIC 443 逼回 TCP、阻断全部 UDP 及 SOCKS5 UDP 代理 |
| **通过代理时阻止非 A/AAAA 查询** | `block_non_a_aaaa_dns_over_proxy` + `is_allowed_dns_qtype_over_proxy` | 函数已实装 + 单测通过 | 放行 `A(1)` 与 `AAAA(28)`，拦截 `HTTPS/SVCB(65)`、`TXT(16)`、`SRV(33)` 防 DoH/ECH 逃逸 |
| **无限连接循环检测(C)** | `LoopGuard::check_connection_loop` | **已接入 Mixed + 集成测试** | 拦截自连本机监听端口 (`self-listen-port-loop`) 与时间窗爆发建连 (`connection-burst-loop`) |
| **无限名称解析循环检测(N)** | `LoopGuard::inspect_flow` + `DnsResolutionMode` | 逻辑实装 + 单测通过；待 WinDivert/TUN 接管 UDP:53 | 与 Xray/Mihomo 并存时优先自动豁免内核而非强制禁用远程解析 |

---

## 2. 彻底根治 Xray / Clash 共存时的 DNS 无限循环

### 问题根因
1. 应用向系统或代理端口发起域名解析；
2. 本地 `xray.exe` / `mihomo.exe` / `sing-box.exe` 或 Windows `svchost.exe` (Dnscache) 为解析该域名向 `8.8.8.8:53` 或 DoH 发起出站连接；
3. 传统拦截器再次截获 `xray.exe` 的请求并将其送回本地代理，形成无限递归，最终导致 Proxifier 弹窗禁用远程解析。

### ProxyFiterGUI 的五重防环机制
1. **Self-PID 免疫**：`LoopGuard` 永远跳过当前进程 PID。
2. **上游代理内核白名单**：自动识别并绕过 `xray.exe`、`v2ray.exe`、`sing-box.exe`、`mihomo.exe`、`clash*.exe` 等进程（`BypassSelfOrProxyCore`）。
3. **Dnscache 防环回**：`CoexistWithUpstreamCore` 模式下将 `svchost.exe:53` 标记为 `UseBootstrapDnsDirect`。
4. **上游 FakeIP 透传 + 内置 `FakeIpPool`**：`198.18.0.0/15` 网段在共存模式下直接透传，独立模式下由内置双向映射表在纳秒级返回虚拟 IP。
5. **自监听回环 + 爆发阈值检测**：`check_connection_loop` 在时间窗 `burst_window_secs` 内拦截回跳自监听端口及超过 `burst_max_conns_per_target` 的循环建连风暴。

---

## 3. 开机自启动与多系统平台预留 (`PlatformHooks`)

通过 [platform.rs](../crates/proxyfiter-engine/src/platform.rs) 与 `AutostartConfig` 统一抽象跨平台生命周期能力：
- **Windows**：预留 `HKCU\...\Run` / Task Scheduler（高权限免 UAC）及 SCM 系统服务。
- **macOS**：预留 `LaunchAgents` / `SMAppService` 及 `launchd`。
- **Linux**：预留 XDG `~/.config/autostart/*.desktop` 及 `systemd`。
