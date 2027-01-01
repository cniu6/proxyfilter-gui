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

`max_concurrent_flows` 是每个引擎同时转发的连接数上限，TCP 和 UDP 分开计，默认 8192，可设 256 到 65,536（超出范围为 `PF3090`）。高级防护页提供 2048、8192、32768 三档。达到上限后新连接被拒绝，诊断区的“连接数达上限”计数加一，内存日志每 10 秒最多记一条。实际上限还受本进程打开文件数约束，而每条连接占的句柄数因引擎而异：Mixed、nftables、eBPF、pf、Network Extension、WinDivert 要接受客户端连接再拨上游，每条占 **2 个**句柄；TUN 的 UDP 会话在用户态协议栈里、Linux/macOS 的 TCP 也在用户态 `smoltcp` 里，客户端一侧不占文件描述符，每条只占上游 **1 个**句柄（句柄预算不限制 TUN 的 TCP 条数）；Windows 优先由内核 System Stack 终止 TCP，客户端连接改由本机回环监听接收（实际占用 2 个套接字句柄；Windows 的 `file_budget_for` 不做 `RLIMIT_NOFILE` 限制返回 `usize::MAX`，实际并发只由 `max_concurrent_flows` 约束；已关闭、仍在 10 秒宽限期里的 NAT 项不占名额）。TUN 的 `smoltcp` 路径采用两层自适应 TCP 缓冲（可在引擎页「TUN 设置」模态框里切换，Windows 系统栈路径下这些数值仅作用于 UDP 与回退路径）：第一层 `smoltcp` 环形缓冲默认每方向 64 KiB（`Adaptive`，4096 条最坏 512 MiB，与旧版固定 128 KiB/流持平；`LowMemory` 档每方向 8 KiB，最坏 64 MiB；`HighThroughput` 档每方向 256 KiB，最坏 2 GiB），第二层弹性暂存缓冲闲置时占 0 字节、有突发时无损倍增并在闲置后自动收缩归零；`smoltcp` 路径的 TCP 连接仍保留 4096 的硬上限。程序启动时把本进程的打开文件数上限提到系统允许的最大值，实际可用数量还受这个值约束。

## DNS 与本地上游共存

1. 画出真实路径。例如，应用 → 本程序 → 本机 Xray 或 Mihomo → 目标。先检查两处监听端口不同，再核实上游的出口和解析器是否又指回本程序。开启 **自动绕过本机代理内核**（`auto_exempt_proxy_cores = true`）后，按如下优先级防止环路，同时保留对非上游内核的显式分流和物理网卡绑定能力：
   - **本程序自身连接**（TUN、按程序重定向、WinDivert）与 Windows DNS 客户端 `svchost.exe` 发往 53 端口的查询无条件直连（记为 `RuleSource::LoopGuard` 并写入纯内存实时日志）；
   - **替本机节点干活的进程**：如果配置的节点指向本机（字面量 IP、`localhost`，或解析到本机的域名），按系统套接字表和进程树找出是谁在提供它，与程序名无关：监听该端口的进程（TCP 无人监听时看 UDP）；它从自己目录里启动的插件和工作进程；同一套软件里其他在本机监听端口的进程（位于同一专用目录，或由同一个主程序从它自己的目录里启动），例如前置内核后面的第二个内核。这些进程**禁止再次走代理**（避免无限套娃），但用户显式配置的 `DirectNic` 物理网卡绑定、`Direct` 或 `Block` 仍会生效。进程按 PID 加可执行文件路径识别，PID 被别的程序复用时不沿用；
   - **查询时机**：向本机节点拨号之前先查一次（同一秒内复用结果），TUN、WinDivert、重定向、注入和 Mixed 端口都走这一步，新启动或重启的内核在它往外连接之前就已认出；另外每 15 秒后台刷新；
   - **内置常见代理内核名单**（`mihomo`、`clash`、`verge-mihomo`、`xray`、`v2ray`、`sing-box`、`hysteria`、`tuic-client`、`sslocal`、`gost`、`nekobox_core` 等三十余个，有无 `.exe` 后缀、大小写如何都能匹配）及 `exempt_process_names`：仅作为没有配成节点的常见内核的兜底；只要它不在上述进程之列，且用户显式写了针对该进程的规则（不含裸 `*`）或命中 `DirectNic` 物理网卡绑定规则，就按用户规则执行。

   认不出的情况：节点由另一台虚拟机或容器提供（端口属于转发进程），或两个分属不同软件、各自独立启动的内核串联。可把内核进程名加进 `exempt_process_names`，或把后一级端口也配成节点。
   进程归属查不到时不放行，按普通流量走规则。本程序和其他客户端的 TUN 不能同时开（会争抢默认路由与 DNS，本程序会提示 PF3093 并让开）；Windows 上对方开着 TUN 时可手动改用 WinDivert 模式。对方使用 fake-ip 时，本程序拿到的是假地址：发给远端节点（无域名规则时）和指定网卡的连接会失败，让对方改用 redir-host 或关掉它的 TUN。
2. 区分域名交给代理解析和真正传入 53 端口的 DNS 请求。直连域名和上游主机名可能使用系统解析。经代理传递目标域名时，远端 DNS 行为取决于上游配置。
3. 各转发引擎都检查发往 **目标端口 53** 的请求。TCP 按长度前缀读取完整查询，再决定是否转发该帧。UDP 按数据报检查。`block_non_a_aaaa_dns_over_proxy` 默认关闭（不拦截 SRV、HTTPS、TXT 等游戏与现代软件常用的正常 DNS 查询）；需要严格防泄漏时可手动开启，仅对经代理的查询允许 A 和 AAAA。关闭此过滤后，独立的循环检测仍可拒绝重复或不合规问题。
4. 结合诊断计数与应用实际重试记录复核。DoH、DoT、非标准端口及上游内部查询不在上述检查范围内。内置 DNS 与 FakeIP 见下文[内置 DNS 与 FakeIP](#内置-dns-与-fakeip)：它只回答被明确指向它的客户端，不提供系统级 DNS 服务，也不会修改系统 DNS 设置。

## UDP 与 IPv6

UDP 策略同样适用于默认动作。先按规则确定出口，再与下表和 UDP 443 策略取交集。`Block` 始终阻断，冲突时不重选出口。

| `udp_policy` | 允许的范围 |
| --- | --- |
| `FollowRules`（默认） | 跟随命中规则放行直连或支持 UDP 且参数有效的 SOCKS5 / Shadowsocks 代理，不强制全局拦截 |
| `BypassUdp` | 只允许已经选中 `Direct` 或 `DirectNic` 的 UDP |
| `ProxyUdpViaSocks5` | 只允许选中支持 UDP 且参数有效的 SOCKS5 / Shadowsocks 节点 |
| `BlockQuic443OnRuleMatch` | 拒绝 UDP 443，其他端口遵循规则 |
| `BlockAllUdpOnRuleMatch` | 拒绝所有 UDP |

`quic_policy` 对 UDP 443 生效，默认同样为 `FollowRules`（跟随规则放行，不再默认阻止 QUIC）；可选切换为 `DirectUdp`（仅直连）、`ProxyOverSocks5Udp`（仅代理）或 `DropUdp443ToForceTcp`（丢弃 UDP:443 上的 QUIC 流量以诱导应用回退 TCP）。从 schema 7 及更早版本加载配置时，历史默认残留的 `DropUdp443ToForceTcp` 与 `block_non_a_aaaa_dns_over_proxy = true` 会自动迁移为 `FollowRules` 与 `false`；在 schema 8 及之后手动重新开启的选项会原样保留。高级防护页使用统一样式下拉触发器切换这两项策略。

> [!NOTE]
> 数据面转发引擎（TUN、WinDivert、NDIS、Mixed 及 Transparent）现已检查 UDP:443 首包是否符合 QUIC 长包头（`(first & 0xC0) == 0xC0` 且长度 ≥ 5 字节），因此 `DropUdp443ToForceTcp` 与 `BlockQuic443OnRuleMatch` 仅拦截 QUIC，不再误杀同走 UDP:443 的非 QUIC 流量（如 WebRTC TURN/STUN、DTLS、QQ 及 Minecraft Bedrock NetherNet / Realms）；策略阻断统一归因为 `RuleSource::UdpPolicy`。独立 WFP 防火墙工作在 ALE 连接层、无法查看载荷，仍按端口 `443` 拦截。游戏与实时音视频场景仍建议保持 `FollowRules`。

`dns_ip_leak_protection` 与 `BlockIpv6WhenProxyIsV4` 同时开启时，对已知 IPv6 目标经 IPv4 上游的请求作限制。远端解析域名所得地址可能不可见。`DualStack` 与 `DirectIpv6` 均不强制将代理请求改为直连。

在 Windows WFP 伴随模式下，编译器会剔除与主数据面重复的 `LEAK_WEIGHT` 硬封锁（由主引擎按流判定），避免误杀直连 IPv6 与非 QUIC 的 UDP:443；更高优先级的带域名 `Permit` 规则（`Direct`/`Proxy`/`DirectNic`）因 WFP 连接层看不到域名而被跳过时，伴随模式还会抑制与其重叠的低优先级 `Block` 规则及默认阻断，由主引擎按域名判定。单独使用 WFP 模式时不抑制：它是唯一的拦截层，宁可误拦也不因读不到的规则放开阻断。

## 异常退出后的清理

默认就会清理，没有开关。强制结束、崩溃、注销、关机和重启后，都不应该留下让电脑断网的设置。

| 留下的东西 | 处理方式 |
| --- | --- |
| WinDivert、动态 WFP 过滤器、Wintun 虚拟网卡、eBPF 链接、Linux TUN 设备 | 进程一结束系统自己撤掉 |
| 临时路由、pf 和 nftables 条目、系统代理 | 一个单独的看守进程在本程序消失时立即撤销（[exit_guard](../crates/proxyfilter/src/core/exit_guard.rs)） |
| 看守进程也没能运行（整棵进程树被结束、断电） | 下次打开本程序时先清理 |
| 重启或断电后系统代理仍指向本机 | 系统代理生效期间登记一个下次登录只运行一次的清理项（Windows 当前用户 `RunOnce`，Linux XDG autostart，macOS LaunchAgent），还原后自动删除 |

临时路由和防火墙条目本来就不跨重启保留。

## 严格模式（Windows）

用在一点未经分流的流量都不能放出去的网络，例如带流量监控的校园网。默认关闭，在「高级防护」页打开，需要管理员权限，两步确认。

- 打开后，Windows 里装上持久的和开机阶段的 WFP 过滤器：从开机起阻断对外连接。重启、崩溃、强制结束本程序之后仍然阻断。
- 以管理员身份打开本程序后自动启动分流，并临时放行。放行属于动态会话，进程一结束系统立刻收回。
- 放行范围随引擎而定：TUN 只放行进入虚拟网卡的流量，以及内网和多播地址段（`10/8`、`172.16/12`、`192.168/16`、链路本地、`224/4`，IPv6 为 `fc00::/7`、`fe80::/10`、`ff00::/8`）；只开 Mixed 端口时只多放行本程序和系统 DNS 解析（用来查代理节点的域名）；WinDivert 等在真实网卡上工作的引擎会放行全部。要做到不泄露，请用 TUN。校园网的内网服务器和内网 DNS 通常就在这些地址段里，发给它们的流量不会被严格模式拦下。
- 只拦对外发起的连接。回环、DHCP、IPv6 邻居发现和本程序自己一直放行，所以任何时候都能打开软件关掉它。别的电脑连进来的连接不在拦截范围。
- 开机阶段过滤器不能按程序放行，本程序也要等系统的过滤服务起来后才能联网。

**关掉严格模式（三种办法，任选一种，都需要管理员）**

1. 打开软件，在「高级防护」页关掉开关。
2. 在管理员终端运行 `proxyfilter --strict-off`（`--strict-status` 查看状态）。
3. 软件打不开或被删掉时，双击数据目录里的 `strict-recovery.cmd`（打开严格模式时写好的，不依赖本程序）。

卸载程序会先关闭严格模式，关不掉时中止卸载。Linux 和 macOS 目前没有严格模式。

## 只读与预留

- `handle_direct_connections` 控制直连记录和应用归因。关闭后仍计入匿名总量。既有记录不会因此消失。
- [平台接口](../crates/proxyfilter-engine/src/platform.rs)在 Windows 上可只读查询进程提升状态和当前用户 Run 中指向本程序的同名注册值。托盘常驻（`tray.rs`）、当前用户开机自启（`--minimized`）与 Windows 后台服务（`service.rs` `--service`）已实现并严格遵守系统权限边界；系统代理自动写入及其他用户会话接管仍未实现。
- 上游代理凭据、TLS 与多协议已支持并仅存于本地配置（与用户显式导出的配置文件），`Debug` 输出和错误日志会脱敏；`config.toml` 及 `profiles/*.toml`（含 `.bak` 备份）现已支持基于 Argon2id + XChaCha20-Poly1305 的静态加密存储（详见[设置 → 静态加密](../crates/proxyfilter-core/src/config/crypto.rs) 与 [agent-readme](../agent-readme.md#静态加密与-proxyfilter_passphrase_file)）；`preferences.toml` 与 `ui_prefs.toml` 保持明文以供解锁前显示语言和主题；FakeIP 与内置 DNS 默认关闭，需在防护页手动启用；HTTP 高级兼容选项为预留字段。

## 内置 DNS 与 FakeIP

配置位于 `dns_and_leak.server`（旧配置缺省为关闭，无需迁移），在防护页的“内置 DNS · FakeIP”卡片中编辑。实现见 [dns.rs](../crates/proxyfilter-engine/src/dns.rs)。

- **应答范围**：UDP 与 TCP；A/AAAA 按模式处理，HTTPS/SVCB 一律返回 NODATA，其余类型转发给上游。格式错误的报文返回 FORMERR 或直接丢弃，不 panic；压缩指针必须向前、最多 16 跳。
- **FakeIP 模式**：从保留地址池（默认 `198.18.0.0/15`；开启 TUN IPv6 时另有 ULA `fdfe:dcba:9876::/64`）为域名分配稳定地址，映射保存在内存，数量受限并采用真 LRU（反向查询命中也会刷新活跃顺序，保护游戏大厅/WebSocket/SSH 等长连接映射不被挤出），闲置超过有效期即失效。池的第一个主机地址（如 `198.18.0.1`）保留为网关地址，发给它的 DNS 查询在本机应答。TUN 网卡自身默认用 `172.31.255.253/30`（被占用时换下一个备用地址），避开 Clash/mihomo 等程序虚拟网卡常用的 `198.18.0.0/15`。单标签名、`.local`、`.localhost`、`.lan`、`.internal`、`.arpa`、纯数字后缀，以及依赖真实 IP 的公共域名（`stun.*`、`turn.*`、`*.stun.*`、`*.turn.*`、`time.windows.com`、`time.apple.com`、`pool.ntp.org`、`*.pool.ntp.org`、`ntp.*`、`msftconnecttest.com`、`*.msftconnecttest.com`、`dns.msftncsi.com`、`captive.apple.com`）不伪造，照常转发真实解析。
- **规则与上游**：引擎在评估规则前把目的 FakeIP 还原为原域名，域名规则因此照常生效；转发给上游代理时传递的是域名而不是假地址。直连流量通过配置的上游解析器取得真实地址，不使用系统解析器（系统 DNS 可能正指向本服务）。多台真实上游时启用 `750ms` 交错对冲查询，首台挂死或快速失败会并发查询下一台，率先返回者胜出。代理节点自身的主机名同样经上游解析器解析。
- **失败即关闭**：目的地址落在池内却没有映射（从未分配、已过期或已淘汰）时，TUN 回应拒绝/丢弃，Mixed 拒绝连接，并计入“拒绝未映射”计数，绝不会把假地址当真地址拨出去。
- **转发（普通模式及非地址类型）**：向配置的上游发送普通 UDP 查询，响应被截断时改用 TCP。TUN 下上游套接字带有出站防回环保护（Linux `SO_MARK`、macOS `IP_BOUND_IF`、Windows `IP_UNICAST_IF`），查询不会回到 TUN。
- **接入方式**：TUN 引擎会自动应答被捕获的 UDP/TCP 53（豁免进程、自身进程与被规则阻止的 DNS 除外；直接发给网关地址的查询只有内置解析器能回答，一律应答）。Mixed 引擎可选在 `127.0.0.1:端口` 提供回环 DNS 监听（端口为 0 表示关闭），需要用户自行把应用或系统 DNS 指向它。**除下面的开关外，软件不会自动修改系统 DNS 或系统代理。**
- **接管系统 DNS**（`takeover_system_dns`，默认关闭，仅 TUN，需同时启用内置 DNS）：系统发给局域网路由器这类直连地址的查询不进隧道，FakeIP 和按域名分流主要靠嗅探。打开后系统的查询改由内置解析器应答，停止引擎时复原。Windows：TUN 网卡的 DNS 指向网关地址（`netsh`）并清一次解析缓存；动态 WFP 会话拦掉隧道以外的 53 端口（放行本程序、启动时已在运行的本机代理核心和回环）；DNS 客户端服务 `svchost.exe` 的查询也由内置解析器应答；进程崩溃时过滤器和网卡由 Windows 自动删除。Linux：用 `resolvectl` 把 systemd-resolved 的全部查询交给 TUN 网卡，设置随网卡消失；没有 systemd-resolved 时引擎启动失败。macOS：用 `scutil` 登记临时解析器，本进程退出时系统自动删除。代价与限制：路由器分配的设备名可能查不到；DoH/DoT 走 443/853，不受此开关约束；Windows 上启动后才运行的代理核心若自己绑定物理网卡查 DNS 会被拦，重启引擎即可。设置失败时引擎启动失败并报错。三个系统都还没有实机验证。做法参考 mihomo（sing-tun），代码独立实现。实现见 [system_dns.rs](../crates/proxyfilter-engine/src/tun/system_dns.rs)。
- **范围与限制**：配置项在引擎重启后生效；Mixed 的 UDP 通过 FakeIP 访问时，发往上游 SOCKS5/Shadowsocks 代理的请求头已还原为域名（直连应答携带真实源地址，代理应答保留上游返回的地址头）；上游支持普通 DNS 和 DoH（见下节），不支持 DoT、EDNS 选项、DNSSEC 与 EDNS 客户端子网；映射仅在内存，重启后全部失效。

## 全局 DNS、DoH 与节点 DNS

防护页的“全局 DNS”卡片，配置同样位于 `dns_and_leak.server`。四个新字段默认关闭，未改动时不写入文件。

- `app_lookups`：引擎自己的解析（节点服务器地址、按域名的直连）改用这里的服务器，不再问系统 DNS，保存后立即生效。单标签名和 `.local`、`.lan`、`.internal` 等本地名称仍交给系统。走代理的网站域名仍交给代理解析。内置 DNS 正在运行时，以它启动时的服务器为准。
- `doh` 与 `doh_urls`：DoH 默认关闭。开启后先问 DoH，失败退回 `upstreams`。地址可用数字 IP（默认 `https://1.1.1.1/dns-query`、`https://8.8.8.8/dns-query`），按证书中的 IP 校验。支持 HTTP/2 与 HTTP/1.1，证书总是校验。
- `doh_only`（强制 DoH）：绝不退回普通 DNS，地址必须写数字 IP，全部失败时解析失败。
- 节点的 `dns`（节点编辑“高级”，最多 4 项 `IP[:端口]` 或 `https://` 地址，留空跟随全局）：网站域名经过本节点向这些服务器查询，再按地址连接，查询失败则连接失败，不会把域名交给代理解析。节点服务器地址也先用它们从本机查询，本机连不上时退回全局 DNS。TCP 与 UDP 都适用，答案缓存 60 秒（上限 2048 条，满容量时先清过期项，仍满则按时间戳淘汰最旧 25% 批次，不再整表清空引发惊群）。代理链取出口节点的设置。HTTP 代理常拒绝连接 53 端口，请写 `https://` 地址。

DNS over TLS 未支持。HTTP/2 的 DoH 连接会保留复用：30 秒内的下一次查询不再握手；复用的连接 1.5 秒没回应或已关闭时换一条新的。HTTP/1.1 和经代理的节点 DNS 仍每次单独建立连接。

