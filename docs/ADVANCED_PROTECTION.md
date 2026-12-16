# 防护开关与 DNS 循环排查

[文档索引](INDEX.md) · [分流规则](ENGINES_AND_ROUTING.md) · [配置字段](../crates/proxyfilter-core/src/protection.rs)

**作用范围仅限客户端明确送到 Mixed 的请求。** 本地端口（Mixed）与手动 PAC 模式共用转发检查。新配置默认是 TUN，不开端口，见[默认模式](ENGINES_AND_ROUTING.md#默认模式不开端口)。本机系统解析、其他代理程序自行发出的查询和应用直连流量可能不经过这里。程序不读取加密 DNS 内容，不接管网卡，不承诺消除所有循环或泄漏。

## 如何识别循环

[LoopGuard](../crates/proxyfilter-engine/src/loop_guard.rs)将端点自连、重复 TCP 目标和重复 DNS 问题分别判断。下列为拒绝原因标识及处理方向。

| 现象或原因 | 触发条件 | 排查建议 |
| --- | --- | --- |
| `self-listen-port-loop` | 请求或下一跳回到本机监听端口，包含可识别的回环别名和 IPv4 映射 IPv6 地址 | 比对实际监听端口和所有上游地址。这项检查始终生效 |
| `upstream-socket-loop` | 目标与所选上游指向同一可识别端点 | 核对节点地址和请求目标，避免让上游连接自己 |
| `connection-burst-loop` | 启用连接循环检测后，同一主机和端口在滑动窗口内收到过多 TCP 建连请求 | 检查客户端并发、重试及代理间是否相互转发 |
| `dns-question-loop` | 启用名称解析循环检测后，重复出现同一域名、查询类型和类别。忽略域名大小写和事务 ID | 检查上游解析器请求是否被重复送回 Mixed |
| `dns-type-blocked` | 启用非 A/AAAA 过滤且经代理转发的 DNS 问题类型不在允许列表 | 核对应用是否需要 TXT、SRV、SVCB、HTTPS 等记录 |
| `invalid-dns-question` | DNS 检查开启时不符合普通单问题查询格式 | 确认目标 53 端口确实承载常规 DNS，检查报文是否截断 |

两个频率开关相互独立。默认都启用，使用同一组参数 `burst_window_secs = 5` 和 `burst_max_conns_per_target = 40`。各自按键接受窗口内前 40 次，超限尝试不延长窗口。计数跨客户端共享，同一 DNS 问题还跨 TCP/UDP 共享。每个窗口最多 4,096 个键、65,536 个已接受事件，优先移除最旧事件。合法高并发可能误报，低频或跨多跳循环可能漏报。

## DNS 与本地上游共存

1. 画出真实路径。例如，应用 → Mixed → 本机 Xray 或 Mihomo → 目标。先检查两处监听端口不同，再核实上游的出口和解析器是否又指回 Mixed。当开启 **自动绕过本机代理内核**（`auto_exempt_proxy_cores = true`）与 **防止系统 DNS 客户端回环**（`prevent_dnscache_loop = true`）时，Mixed 在经由本机回环内核对端归属明确识别为下游代理内核（`clash.exe`、`mihomo.exe`、`flclash.exe`、`v2rayn.exe`、`xray.exe`、`sing-box.exe`、`clash-verge.exe`、`clash-nyanpasu.exe` 等）或 Windows DNS 客户端 `svchost.exe:53` 时，会在评估用户规则前自动直连放行（记为 `RuleSource::LoopGuard` 并写入纯内存实时日志），防止代理循环与内置 DNS 死循环；对独立拦截后端的未认证标识仍不自动赋予直连例外（`LoopGuard::inspect_flow` 保持严格校验）。
2. 区分域名交给代理解析和真正传入 53 端口的 DNS 请求。直连域名和上游主机名可能使用系统解析。经代理传递目标域名时，远端 DNS 行为取决于上游配置。
3. Mixed 检查发往 **目标端口 53** 的请求。TCP 按长度前缀读取完整查询，再决定是否转发该帧。UDP 按数据报检查。`block_non_a_aaaa_dns_over_proxy` 默认开启，仅对经代理的查询允许 A 和 AAAA。关闭此过滤后，独立的循环检测仍可拒绝重复或不合规问题。
4. 结合诊断计数与应用实际重试记录复核。DoH、DoT、非标准端口及上游内部查询不在上述检查范围内。[FakeIP 地址池](../crates/proxyfilter-core/src/dns.rs)、引导解析及 DNS 模式字段不提供系统级 DNS 服务。

## UDP 与 IPv6

UDP 策略同样适用于默认动作。先按规则确定出口，再与下表和 UDP 443 策略取交集。`Block` 始终阻断，冲突时不重选出口。

| `udp_policy` | 允许的范围 |
| --- | --- |
| `FollowRules`（默认） | 跟随命中规则放行直连或支持 UDP 的无认证 SOCKS5 代理，不强制全局拦截 |
| `BypassUdp` | 只允许已经选中 `Direct` 或 `DirectNic` 的 UDP |
| `ProxyUdpViaSocks5` | 只允许选中支持 UDP 的无认证 SOCKS5 节点 |
| `BlockQuic443OnRuleMatch` | 拒绝 UDP 443，其他端口遵循规则 |
| `BlockAllUdpOnRuleMatch` | 拒绝所有 UDP |

`quic_policy` 对 UDP 443 生效，不解析 QUIC 内容，默认同样为 `FollowRules`（跟随规则放行，不再默认阻止 QUIC）；可选切换为 `DirectUdp`（仅直连）、`ProxyOverSocks5Udp`（仅代理）或 `DropUdp443ToForceTcp`（丢弃 UDP:443 以诱导应用回退 TCP）。高级防护页使用统一样式下拉触发器切换这两项策略。

`dns_ip_leak_protection` 与 `BlockIpv6WhenProxyIsV4` 同时开启时，对已知 IPv6 目标经 IPv4 上游的请求作限制。远端解析域名所得地址可能不可见。`DualStack` 与 `DirectIpv6` 均不强制将代理请求改为直连。

## 只读与预留

- `handle_direct_connections` 控制直连记录和应用归因。关闭后仍计入匿名总量。既有记录不会因此消失。
- [平台接口](../crates/proxyfilter-engine/src/platform.rs)在 Windows 上可只读查询进程提升状态和当前用户 Run 中指向本程序的同名注册值。托盘常驻（`tray.rs`）、当前用户开机自启（`--minimized`）与 Windows 后台服务（`service.rs` `--service`）已实现并严格遵守系统权限边界；系统代理自动写入及其他用户会话接管仍未实现。
- 加密配置与 HTTP 高级兼容选项为预留字段，当前版本拒绝启用配置加密或携带节点凭据的配置；FakeIP 虚拟池与透明驱动接管尚未启用，`auto_exempt_proxy_cores` 与 `prevent_dnscache_loop` 已在 Mixed 接入层生效。
