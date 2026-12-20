# 防护开关与 DNS 循环排查

[文档索引](INDEX.md) · [分流规则](ENGINES_AND_ROUTING.md) · [配置字段](../crates/proxyfilter-core/src/protection.rs)

**作用范围是所有经本程序转发的流量**：Mixed、TUN、Linux nftables 与 eBPF 按程序重定向、macOS pf 与 Network Extension、Windows WinDivert（手动 PAC 入口已移除，改由直连本机端口的系统代理替代）。下文的 DNS 检查、IPv6 防泄漏、UDP/QUIC 策略和本机代理内核自动绕过在这些引擎里行为相同。WFP 防火墙只执行阻断规则、不转发流量，这些设置对它不适用。重复 TCP 连接检测只统计指向本机的连接，透明接管不会把这类连接交给本程序，所以实际只在 Mixed 中起作用。程序不读取加密 DNS 内容，不承诺消除所有循环或泄漏。

## 如何识别循环

[LoopGuard](../crates/proxyfilter-engine/src/loop_guard.rs)将端点自连、重复 TCP 目标和重复 DNS 问题分别判断。下列为拒绝原因标识及处理方向。

| 现象或原因 | 触发条件 | 排查建议 |
| --- | --- | --- |
| `self-listen-port-loop` | 请求或下一跳回到本机监听端口，包含可识别的回环别名和 IPv4 映射 IPv6 地址 | 比对实际监听端口和所有上游地址。这项检查始终生效 |
| `upstream-socket-loop` | 目标与所选上游指向同一可识别端点 | 核对节点地址和请求目标，避免让上游连接自己 |
| `connection-burst-loop` | 启用连接循环检测后，指向本机（回环地址或本机网卡地址）的同一主机和端口在滑动窗口内收到过多 TCP 建连请求。域名目标解析出本机地址时同样计数。访问外部网站不计数，网页并发再高也不会被拒 | 检查是否有代理把流量转回本机端口，或两个本机代理相互转发 |
| `dns-question-loop` | 启用名称解析循环检测后，重复出现同一域名、查询类型和类别。忽略域名大小写和事务 ID | 检查上游解析器请求是否被重复送回 Mixed |
| `dns-type-blocked` | 启用非 A/AAAA 过滤且经代理转发的 DNS 问题类型不在允许列表 | 核对应用是否需要 TXT、SRV、SVCB、HTTPS 等记录 |
| `invalid-dns-question` | DNS 检查开启时不符合普通单问题查询格式 | 确认目标 53 端口确实承载常规 DNS，检查报文是否截断 |

两个频率开关相互独立。默认都启用，使用同一组参数 `burst_window_secs = 5` 和 `burst_max_conns_per_target = 40`。各自按键接受窗口内前 40 次，超限尝试不延长窗口。计数跨客户端共享，同一 DNS 问题还跨 TCP/UDP 共享。每个窗口最多 4,096 个键、65,536 个已接受事件，优先移除最旧事件。本机网卡地址每 30 秒重新读取一次。本机服务的合法高并发可能误报，低频或跨多跳循环可能漏报。

## 并发连接上限

`max_concurrent_flows` 是每个引擎同时转发的连接数上限，TCP 和 UDP 分开计，默认 8192，可设 256 到 65,536（超出范围为 `PF3090`）。高级防护页提供 2048、8192、32768 三档。达到上限后新连接被拒绝，诊断区的“连接数达上限”计数加一，内存日志每 10 秒最多记一条。实际上限还受本进程打开文件数约束，而每条连接占的句柄数因引擎而异：Mixed、nftables、eBPF、pf、Network Extension、WinDivert 要接受客户端连接再拨上游，每条占 **2 个**句柄；TUN 的客户端一侧在用户态协议栈里，每条只占上游 **1 个**句柄，所以同样的句柄预算下 TUN 能承载两倍的连接（UDP 会话同理）。TUN 每个 TCP 连接另有约 128 KB 协议栈缓冲，所以 TUN 的 TCP 连接仍有 4096 的内存硬上限。程序启动时把本进程的打开文件数上限提到系统允许的最大值，实际可用数量还受这个值约束。

## DNS 与本地上游共存

1. 画出真实路径。例如，应用 → 本程序 → 本机 Xray 或 Mihomo → 目标。先检查两处监听端口不同，再核实上游的出口和解析器是否又指回本程序。开启 **自动绕过本机代理内核**（`auto_exempt_proxy_cores = true`）后，以下来源的连接在评估用户规则前直接放行（记为 `RuleSource::LoopGuard` 并写入纯内存实时日志）：
   - 内置的常见代理内核名单（`mihomo`、`clash`、`verge-mihomo`、`xray`、`v2ray`、`sing-box`、`hysteria`、`tuic-client`、`sslocal`、`gost`、`nekobox_core` 等三十余个，名字有无 `.exe` 后缀、大小写如何都能匹配），加上用户在 `exempt_process_names` 里补充的名字；
   - 不在名单里的内核：配置里地址是本机的节点，其端口由哪个进程监听，那个进程发出的连接就放行。监听者在首次使用时同步查一次，之后每 15 秒在后台刷新，节点列表变化时立即重查；
   - 透明接管的引擎（TUN、按程序重定向、WinDivert）还会放行本程序自己发出的连接。

   开启 **防止系统 DNS 客户端回环**（`prevent_dnscache_loop = true`）时，Windows DNS 客户端 `svchost.exe` 发往 53 端口的查询同样放行。进程归属查不到时不放行，按普通流量走规则。
2. 区分域名交给代理解析和真正传入 53 端口的 DNS 请求。直连域名和上游主机名可能使用系统解析。经代理传递目标域名时，远端 DNS 行为取决于上游配置。
3. 各转发引擎都检查发往 **目标端口 53** 的请求。TCP 按长度前缀读取完整查询，再决定是否转发该帧。UDP 按数据报检查。`block_non_a_aaaa_dns_over_proxy` 默认开启，仅对经代理的查询允许 A 和 AAAA。关闭此过滤后，独立的循环检测仍可拒绝重复或不合规问题。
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
- HTTP 高级兼容选项与节点凭据仍为预留/拒绝项；FakeIP 虚拟池尚未启用。`config.toml` 及 `profiles/*.toml`（含 `.bak` 备份）现已支持基于 Argon2id + XChaCha20-Poly1305 的静态加密存储（详见[设置 → 静态加密](../crates/proxyfilter-core/src/config/crypto.rs) 与 [agent-readme](../agent-readme.md#静态加密与-proxyfilter_passphrase_file)）；`preferences.toml` 与 `ui_prefs.toml` 保持明文以供解锁前显示语言和主题。
