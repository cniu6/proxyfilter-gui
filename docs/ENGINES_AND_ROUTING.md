# 引擎、规则与出口选择

[文档索引](INDEX.md) · [防护边界](ADVANCED_PROTECTION.md) · [产品对照与协议依据](REFERENCES.md)

## 十二种模式的边界

[注册表](../crates/proxyfilter-engine/src/registry.rs)统一注册了从应用层到内核层的 12 种流量引擎，并通过 [`os_compat`](../crates/proxyfilter-engine/src/os_compat.rs) 在运行时检测本机 OS 版本、CPU 架构、管理员权限、Secure Boot / HVCI 与外部签名驱动。详见 [多系统引擎兼容性与实现指南](ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md)。

| 层级 | 模式 | 状态 | 当前能力与系统兼容边界 |
| --- | --- | --- | --- |
| L1 | `MixedInbound` | 已实装 | 仅回环地址，支持明文 HTTP（RFC 9110）、HTTP CONNECT、SOCKS5 CONNECT 与 UDP ASSOCIATE；支持 Windows 7–11 / Linux / macOS |
| L2 | `SystemProxyPac` | 已实装 | 同端口并发提供 `/proxy.pac`；同时提供默认关闭的跨平台可选 OS 系统代理开关（Windows WinINet / macOS `networksetup` / Linux `gsettings`），停止或退出自动还原 |
| L3 | `WinsockHook` | 诚实预留 | Winsock LSP 自 Windows 8 起弃用，且现代沙箱/PPL/反作弊拦截 DLL 注入；绝不注入第三方进程 |
| L4 | `DirectNic` | 已实装 | 跨平台套接字级网卡绑定（Windows `IP_UNICAST_IF`/`IPV6_UNICAST_IF`、Linux `SO_BINDTODEVICE`、macOS `IP_BOUND_IF`/`IPV6_BOUND_IF`），校验活动网卡且不改系统路由 |
| L5 | `Tun` | 已实装 | Layer-3 虚拟网卡 + 内置 `smoltcp 0.14` 双栈 TCP/UDP 协议栈（含 TCP 上行背压、SOCKS5 `UDP ASSOCIATE` fail-closed 转发与 TCP/UDP 进程归属）；Windows 先探测物理默认出口再装分裂路由与 `/32` 代理绕过，并用 `OutboundGuard::WindowsUnicastIf`（`IP_UNICAST_IF`/`IPV6_UNICAST_IF`）把非回环出站钉在物理网卡（直连流量不绕回 Wintun，实机 `wintun.dll` 抓包待验）；Linux 用独立路由表 1898 加 `ip rule` 与 `SO_MARK 0x1898`；macOS 用分裂路由加 `IP_BOUND_IF`；Windows 动态加载微软签名 `wintun.dll`（兼容 Win7–11 x64/ARM64/x86、Secure Boot 与 HVCI），Linux `/dev/net/tun`，macOS `utun` |
| L6 | `WfpCalloutRedirect` | 实验 | 内核驱动 [`proxyfilter_redirect.sys`](../windows/wfp-redirect/README.md) 在 `ALE_CONNECT_REDIRECT_V4/V6` 层把 TCP 连接改送本机回环监听，附上原目的地和发起进程号；用户态见 [wfp_redirect](../crates/proxyfilter-engine/src/redirect/wfp_redirect.rs)。需要管理员和微软签名的驱动，只管 TCP，尚未实机运行 |
| L7 | `WfpFirewall` | 已实装 | 零内核驱动 Windows BFE 动态会话（`FWPM_SESSION_FLAG_DYNAMIC`），将阻断规则与 QUIC/IPv6 防泄漏编译为 ALE 筛选器并支持事务热重载，兼容 Win7–11 (x64/ARM64) 与 HVCI，崩溃或退出由系统内核自动清理（待管理员实机验收） |
| — | `NftRedirect` | 已实装 | Linux nftables：TCP 走 `redirect`、UDP 走 `TPROXY`，按 `/proc` 找所属程序；只动 `inet proxyfilter` 表和表号 1897 的策略路由，停止时整体删除 |
| — | `EbpfRedirect` | 已实装 | Linux cgroup v2 `connect4/6`、`sendmsg4/6`、`recvmsg4/6` 钩子改写目的地址并记下进程号，用 bpf link 持有，进程退出时内核自动摘除；需要 Linux 5.14+ |
| — | `PfRedirect` | 实验 | macOS pf：只在 `com.apple/proxyfilter` 锚点里放 `rdr` 和 `route-to`，用 `DIOCNATLOOK` 取原目的地；只管 TCP，不接管 root 进程；停止时清空锚点并释放自己的启用令牌 |
| — | `NetworkExtension` | 实验 | macOS `NETransparentProxyProvider` 系统扩展把每条 TCP/UDP 流经回环桥接交给本程序并附进程号；Swift 端与打包脚本见 [macos/NetworkExtension](../macos/NetworkExtension/README.md)，需要 Apple 开发者签名 |
| L8 | `WinDivert` | 已实装 | 参考 ProxyBridge 架构：动态加载签名 `WinDivert.dll` + `WinDivert64.sys`/`WinDivert32.sys`，内置 8 KB 无锁 65536 端口直连位图、`lookup_tcp_owner`/`lookup_udp_owner` 进程归属与 `self_pid` 豁免、IPv4 TCP 回环 NAT 中继；WinDivert UDP 中继与 IPv6 中继监听尚未实现，仅支持 Windows x64/x86 管理员环境（待实机验收） |

## 客户端怎样接入

- **TCP** 客户端可用无认证 SOCKS5 CONNECT、HTTP/1.0 / HTTP/1.1 `CONNECT host:port`，或明文绝对 URI HTTP 代理请求（`GET`/`POST`/`PUT`/`DELETE`/`HEAD`/`PATCH`/`OPTIONS http://host[:port]/path`）。IPv6 地址带方括号。明文代理自动重写为源形式、剥离 `Proxy-*` 跳段头并强制 `Connection: close`。
- **UDP** 客户端先通过 SOCKS5 TCP 控制连接建立 UDP ASSOCIATE，再向响应中的本机中继端口发送封装报文。仅允许控制连接对端的地址和指定 UDP 源端口。端口为零时锁定首个合法报文的源端口。忽略分片及畸形报文。关闭控制连接、停止或空闲到期后释放资源。
- 选择**直连**或指定网卡直连时，由本进程连接目标。TCP 代理只接受无认证的 HTTP CONNECT 或 SOCKS5 上游。UDP 代理只接受显式启用 UDP 且无认证的 SOCKS5 上游。返回的中继主机限同一个上游 IP、通配地址或配置的同名主机，跨主机中继会被拒绝。节点缺失、认证要求、协议不支持、绑定失败和代理握手失败均不能使选定代理退回直连。

## 手动使用 PAC

[脚本生成器](../crates/proxyfilter-core/src/pac.rs)只输出一个 `FindProxyForURL`，把客户端指向 `SOCKS5 回环地址:端口`。脚本不含凭据、路由表或 `DIRECT` 备用路径。最终仍由本地规则决定出口，可能直连。客户端必须支持 SOCKS5 PAC，改端口后需重新复制。

- **复制静态脚本**时，先在 **代理分流引擎** 页打开「本地代理端口（HTTP / SOCKS5）」一行（切到 Mixed），再在「本地端口上的 PAC 脚本」一行点复制。可自行将文本保存为 `.pac` 文件，交给支持它的客户端。只开本地端口时不提供 HTTP 下载地址。
- **使用本机 URL** 时，打开「本地端口上的 PAC 脚本」一行的开关并 **确认执行**。若此前已主动停止，另点上方的 **启动**。运行时这一行显示地址，点复制 PAC 地址，填入目标应用的 PAC 地址栏。示例为 `http://127.0.0.1:17890/proxy.pac`，IPv6 格式为 `http://[::1]:17890/proxy.pac`。以实际复制的地址和端口为准。
- **停止提供 URL** 时，关掉 PAC 那一行的开关，即回到只开本地端口的 Mixed 并清除 PAC 许可；再关掉本地端口一行就回到默认的 TUN，不再开任何端口。只按 **停止** 会暂时停下当前模式，保留模式选择。新配置默认 `auto_start_listener = false`、保底规则 `default_action = Direct`，可在引擎页打开「打开软件时自动启动」。软件不会修改第三方客户端中的设置，需自行移除旧 URL。

[本机 PAC 服务](../crates/proxyfilter-engine/src/mixed/pac.rs)仅接受无正文的 `GET /proxy.pac HTTP/1.1`，`Host` 必须与实际数字地址和端口完全一致。该请求直接返回脚本，不进入代理转发。配置里的 `localhost` 会转为 `127.0.0.1`。请求头上限为 4 KiB，处理时限 3 秒。

无窗口模式沿用同一份配置。只有 `active_engine = "SystemProxyPac"` 和 `manual_pac_enabled = true` 同时满足才会启动该模式。旧配置若选择 PAC 但缺少许可，或启动时从配置备份恢复了 PAC 模式，需要在界面重新确认或改回 Mixed。未确认时无窗口模式报错退出。请先停止程序再手动编辑配置文件。

## 默认模式：不开端口

Clash、v2rayN 这类客户端已经把“本地开一个代理端口”做得很完整。ProxyFilter 的定位是端口之外的接管方式，所以**新配置默认使用 TUN**（[`DEFAULT_ENGINE`](../crates/proxyfilter-core/src/config.rs)），不开本地端口、不提供 PAC，也不在启动软件时自动接管（`auto_start_listener = false`）。本地端口（Mixed）和 PAC 改为可选项，要用时在引擎页手动打开。已经保存过的配置保留原来选的模式，不做迁移；配置文件缺少 `active_engine` 时按默认 TUN 读取。

## 各系统的不注入方案

“不注入”指不往别的程序里塞 DLL 或改它的代码，只在网络层面接管。按系统整理如下，全部都会出现在引擎页。“实验”表示代码已完成并有单元测试，但还没在该系统的真机上跑过，切换时会多一句提醒：

| 系统 | 方案 | 状态 | 说明 |
| --- | --- | --- | --- |
| 三端 | TUN 虚拟网卡 | 已实装，默认 | 建一块虚拟网卡把流量收进来，再按规则直连或走代理；按进程分流靠连接表反查。需要管理员或 root |
| 三端 | 指定网卡出站（DirectNIC） | 已实装 | 只决定从哪块物理网卡出去，会开回环端口 |
| 三端 | 本地代理端口 / PAC | 已实装，可选 | 只对设置了代理的应用生效，会开回环端口 |
| Windows | WinDivert 数据包拦截 | 已实装 | 用户态改包，不建虚拟网卡；需要管理员和签名驱动文件；参考 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) 的 Windows 实现 |
| Windows | WFP 防火墙规则 | 已实装 | 只能拦截，不能转发 |
| Windows | WFP 内核重定向 | 实验 | 按程序重定向 TCP，需要微软签名的内核驱动（编译与签名见 [windows/wfp-redirect](../windows/wfp-redirect/README.md)） |
| Linux | nftables 按程序重定向 | 已实装 | 本机发出的 TCP 用 `redirect`、UDP 用 `TPROXY` 转到本地中转，再按连接所属程序执行规则；自己的上游连接打 `0x1898` 标记绕开；思路参考 [cproxy](https://github.com/NOBLES5E/cproxy) 与 sing-box 的 `auto_redirect`。已在隔离网络命名空间实测 |
| Linux | eBPF cgroup 连接钩子 | 已实装 | 在 `connect4/6`、`sendmsg4/6` 钩子里把目标改成 `127.a.b.c` 槽位并记下进程号，`recvmsg4/6` 还原回包来源（`BPF_PROG_TYPE_CGROUP_SOCK_ADDR`，见 [docs.ebpf.io](https://docs.ebpf.io/linux/program-type/BPF_PROG_TYPE_CGROUP_SOCK_ADDR/)）；字节码手写、无需 clang。已在隔离网络命名空间实测 |
| macOS | Network Extension 透明代理 | 实验 | `NETransparentProxyProvider`（macOS 11+），TCP 与 UDP 按程序接管；需要打包成 `.app`、Apple 开发者签名、Network Extension 权限和公证 |
| macOS | pf 重定向 | 实验 | 系统自带包过滤做 `rdr`，不需要签名；按 libproc 反查程序，只管 TCP |

## 引擎页怎样排布

**当前模式**卡在最上面：显示模式名、运行状态和 **启动 / 停止**。TUN、WinDivert、WFP 这类不开端口的模式只显示一句“不开本地端口，也不提供 PAC”；只有本地端口、PAC、DirectNIC 这三种会开回环端口的模式才显示地址输入框、**保存**（改了地址才可点，另有 **放弃编辑**，保存仍要二次确认）、**测试** 和系统代理开关。下方是「打开软件时自动启动」开关，默认关闭。

**本系统可用的模式**只列出当前系统能用的模式（[platform.rs](../crates/proxyfilter/src/ui/views/engines/platform.rs)）：Windows 列出 TUN、WinDivert、WFP 内核重定向、WFP 防火墙、DirectNIC、本地端口、PAC 和 Winsock 钩子；Linux 列出 TUN、nftables、eBPF、DirectNIC、本地端口和 PAC；macOS 列出 TUN、Network Extension、pf、DirectNIC、本地端口和 PAC。导入自其他系统、本机不支持的已选模式也会保留显示。排序固定 TUN 第一，带「推荐」和「不开端口」徽章；其余行标明「不开端口」或「会开本地端口」、实现阶段与就绪情况，并附一段“什么时候用、需要什么权限”的说明。

- 同一时间只运行一种模式。打开某一行即切换过去；关掉当前模式会回到默认的 TUN（本机未构建 TUN 时回到本地端口）。当前就是默认模式时，这一行的开关保持打开。
- PAC 运行在本地端口上：PAC 打开时，本地端口一行保持打开；关掉 PAC 回到只开本地端口。
- 「实验」阶段的引擎（pf、Network Extension、WFP 内核重定向）可以切换，切换前的确认框会说明它还没在真机上完整测过；WinsockHook 是唯一的预留项，开关置灰。
- 切到任何系统级引擎（TUN、WinDivert、WFP、nftables、eBPF、pf、Network Extension）都要先确认。

页面底部的**选择指南**按当前系统逐条说明每种模式适合什么场景、是否需要管理员、是否开端口，实验阶段的引擎另带「实验」徽章。顶部标题栏和总览页只在开端口的模式下显示地址；不开端口时总览显示“本机所有应用”。

**测试**只在开端口的模式运行时可用。[出口检测](../crates/proxyfilter/src/core/exit_ip.rs)像普通客户端一样连本机 Mixed 端口，用 HTTP CONNECT 打开到 `api.ipify.org:80` 的隧道，再发一个不带 Cookie 和认证的 `GET /`，读回一个 IP 地址并显示耗时。请求走当前规则（未命中即直连），因此显示的是这类流量实际的出口地址。这次连接也会出现在连接记录里。时限 8 秒，回复上限 8 KiB。改了监听地址后，旧结果不再显示。

## 路由判定

[规则引擎](../crates/proxyfilter-core/src/rules.rs)按优先级从大到小选择首个符合条件的启用规则。同优先级沿用配置顺序。同一字段内任一值匹配即可，不同字段必须同时满足。未匹配时用 `default_action`，新配置默认为 `Direct`。预览和实际匹配共用判定，只有实际匹配累计命中。

| 条件 | 例子与边界 |
| --- | --- |
| 进程 | `editor.exe`、`edit*.exe`、`C:\Apps\?ditor.exe`。统一大小写和路径分隔符。未知进程不能命中要求进程信息的规则 |
| 域名 | `example.org` 精确匹配。`.example.org` 或 `*.example.org` 包含根域名和完整标签的子域，不匹配 `badexample.org`。`*example*` 为子串 |
| 地址 | IPv4/IPv6 CIDR、单个 IP、`起点-终点` 范围和 IPv4 尾段通配（如 `192.168.*.*`）需要已知目标 IP，展开上限为每条 512 个前缀、每规则 4096 个。只收到 IP 时没有原始域名。客户端把域名交给代理时，本机不会为了匹配 CIDR 额外解析，此时不能判断远端实际解析出的 IP。域名与地址同时填写时由 `match_any_host` 决定取「任一命中」或旧配置的「两者同时满足」 |
| 端口与协议 | `443`、`8000-8099`，有效端口 1–65535。已标为 QUIC 的请求也能匹配 UDP。普通 UDP 443 不自动标为 QUIC。协议为「任意」的规则可用 `udp_action` 对 UDP/QUIC 单独指定动作 |

例如，优先级 100 的 `editor.exe` + `.example.org` + TCP 443 阻断规则先于优先级 10 的同应用直连规则。访问 `files.example.org:443` 命中前者。若客户端只提交一个 IP，域名条件不可见，可能命中后者。可用[离线预览](TESTING.md)比较两次结果。

**窗口试算与实际接入已对齐 IPv4 映射地址。** [试算输入](../crates/proxyfilter/src/ui/views/rules/decision.rs)会剥离 IPv6 方括号并用 `IpAddr::to_canonical` 将 `::ffff:127.0.0.1` 等 IPv4 映射的 IPv6 地址规范化为 IPv4，与 [TCP 入口](../crates/proxyfilter-engine/src/mixed/protocol.rs) 及 [UDP 入口](../crates/proxyfilter-engine/src/mixed/udp/wire.rs) 判定一致。Mixed 接入仍只接受符合格式的 ASCII 主机名，试算只使用已保存策略，不发起实际网络连接。

对于直连域名，[TCP](../crates/proxyfilter-engine/src/mixed/dial.rs) 和 [UDP](../crates/proxyfilter-engine/src/mixed/udp/outbound/connect.rs) 先用系统解析目标，再用同一规则快照复核本地候选地址。复核保留进程与域名条件，考虑 IPv4 映射 IPv6 地址，且不重复增加命中数。只有复核后动作相同（包括相同接口 ID）的地址才能用于原定直连。没有合适地址时不转发。

`AdaptiveGroup` 按[候选策略](../crates/proxyfilter-core/src/rules/policy.rs)选择有成功探测记录、协议与 Mixed 相兼容（TCP 限无认证 HTTP CONNECT 或 SOCKS5，UDP/QUIC 限启用 UDP 且无认证的 SOCKS5）、耗时不超过阈值且耗时最低的节点。[手动探测](../crates/proxyfilter/src/core/probes.rs)只检查到节点的 TCP 连接，结果在会话内保留、没有自动过期机制，不能证明代理握手或 UDP 可用。

若没有合格节点，仅在明确开启 `fallback_direct`、筛选后至少有一个候选记录了耗时且没有未知候选时允许直连。否则阻断。同一节点解析到多个地址时，前一地址 TCP 拒绝、下一地址在连接前被本地策略拒绝，整次结果记为未知。单纯 TCP 拒绝仍计为有耗时的失败。两者对允许直连回退的区别见[回归测试](../crates/proxyfilter/src/core/tests/probes.rs)。选择代理后实际握手失败仍返回失败。

规则另有五项扩展：`via_nic` 为代理跳指定出口网卡，优先于节点自身的 `bind_nic_id`，绑定失败即拒绝连接；`match_any_host` 让域名与地址条件取「或」，缺省（旧配置）为「与」且通常不会命中；`priority: i32` 支持在规则编辑器中显式输入整数权重或选用预设，保存与编辑通过 `sort_preserving_priorities` / `set_rule_priority` 保留自定义数值并按降序（同权重按存储顺序）评估，同时通过 `shadowed_by` 检测是否被更高优先级的启用规则完全遮蔽（拖动和工具栏置顶/置底仍按位置归一化）；逻辑代理组 [`ProxyGroup`](../crates/proxyfilter-core/src/model.rs)（支持手动 `Manual`、带防抖容差 `tolerance_ms` 的自动测速 `AutoFastest`、故障转移 `Failover` 与负载均衡 `LoadBalance`）与单节点共用 `RuleAction::Proxy(id)`，按组策略解析为具体可兼容节点；`notes` / `tags` 及配置级 `extensions` 供注释标签和向后/向前可扩展字段使用。编辑、校验、档案弹窗与验收边界见[规则页与配置档案](RULES_PAGE.md)。

## 三端的进程与接口

[进程查询](../crates/proxyfilter-engine/src/process.rs)区分回环入站与非回环透明捕获两条路径：Mixed 回环入站通过 `lookup_tcp_peer` 仅查回环 `ESTABLISHED` TCP 连接；TUN 与 WinDivert 通过 `lookup_tcp_owner` 与 `lookup_udp_owner` 反查发起进程及可执行文件路径。Windows 查 `GetExtendedTcpTable`（`lookup_tcp_owner` 接受非回环 `SYN_SENT | ESTABLISHED`，兼容 IPv4/IPv6 与映射地址规范化）与 `GetExtendedUdpTable`（精确 `(ip, port)` 优先，无精确项时仅在唯一 PID 匹配时回退同族通配绑定，多 PID 歧义返回未知）；Linux 读 `/proc/net/tcp{,6}`、`/proc/net/udp{,6}` 找到套接字 inode，再扫 `/proc/<pid>/fd` 找到进程（路径取 `/proc/<pid>/exe`，读不到时退回进程名），UDP 按“已连接且远端相符的套接字 > 同地址未连接 > 同端口通配绑定”取最匹配的一档，同一档出现多个进程时返回未知，不猜；macOS 用 libproc 逐个进程读套接字（[macos_libproc](../crates/proxyfilter-engine/src/process/macos_libproc.rs)），和 `lsof -i` 同一来源，TCP/UDP 规则同上（仅交叉编译检查）。Mixed 下的 SOCKS5 UDP 沿用控制连接归属。通过中间代理接入时只能看到直接相连的进程。权限、竞态或超时可能使归属未知。

[接口选择](../crates/proxyfilter-engine/src/nic.rs)在 Windows 上使用 `AdapterName` 标识并通过 `IP_UNICAST_IF`/`IPV6_UNICAST_IF` 绑定套接字，Linux 通过 `/sys/class/net` 与 `SO_BINDTODEVICE`，macOS 通过 `if_nametoindex` 与 `IP_BOUND_IF`/`IPV6_BOUND_IF`。在节点或规则编辑页点击 **选择网卡** 展开接口列表。旧 `if-<序号>`、演示 ID 或失效接口需要重新选择。`DirectNic(id)` 作用于直连，节点 `bind_nic_id` 作用于到上游的连接。绑定只针对本进程的套接字，不修改系统路由或其他应用，也不指定系统解析器的出口。实际双网卡出口仍须实机验收。
