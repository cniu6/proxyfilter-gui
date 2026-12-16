# 引擎、规则与出口选择

[文档索引](INDEX.md) · [防护边界](ADVANCED_PROTECTION.md) · [产品对照与协议依据](REFERENCES.md)

## 八种模式的边界

[注册表](../crates/proxyfilter-engine/src/registry.rs)统一注册了从应用层到内核层的 8 种流量引擎，并通过 [`os_compat`](../crates/proxyfilter-engine/src/os_compat.rs) 在运行时检测本机 OS 版本、CPU 架构、管理员权限、Secure Boot / HVCI 与外部签名驱动。详见 [多系统引擎兼容性与实现指南](ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md)。

| 层级 | 模式 | 状态 | 当前能力与系统兼容边界 |
| --- | --- | --- | --- |
| L1 | `MixedInbound` | 已实装 | 仅回环地址，支持明文 HTTP（RFC 9110）、HTTP CONNECT、SOCKS5 CONNECT 与 UDP ASSOCIATE；支持 Windows 7–11 / Linux / macOS |
| L2 | `SystemProxyPac` | 已实装 | 同端口并发提供 `/proxy.pac`；同时提供默认关闭的跨平台可选 OS 系统代理开关（Windows WinINet / macOS `networksetup` / Linux `gsettings`），停止或退出自动还原 |
| L3 | `WinsockHook` | 诚实预留 | Winsock LSP 自 Windows 8 起弃用，且现代沙箱/PPL/反作弊拦截 DLL 注入；绝不注入第三方进程 |
| L4 | `DirectNic` | 已实装 | 跨平台套接字级网卡绑定（Windows `IP_UNICAST_IF`/`IPV6_UNICAST_IF`、Linux `SO_BINDTODEVICE`、macOS `IP_BOUND_IF`/`IPV6_BOUND_IF`），校验活动网卡且不改系统路由 |
| L5 | `Tun` | 已实装 | Layer-3 虚拟网卡 + 内置 `smoltcp 0.14` 双栈 TCP/UDP 协议栈（含 TCP 上行背压、SOCKS5 `UDP ASSOCIATE` fail-closed 转发与 TCP/UDP 进程归属）；Windows 先探测物理默认出口再装分裂路由与 `/32` 代理绕过，并用 `OutboundGuard::WindowsUnicastIf`（`IP_UNICAST_IF`/`IPV6_UNICAST_IF`）把非回环出站钉在物理网卡（直连流量不绕回 Wintun，实机 `wintun.dll` 抓包待验）；Linux 用独立路由表 1898 加 `ip rule` 与 `SO_MARK 0x1898`；macOS 用分裂路由加 `IP_BOUND_IF`；Windows 动态加载微软签名 `wintun.dll`（兼容 Win7–11 x64/ARM64/x86、Secure Boot 与 HVCI），Linux `/dev/net/tun`，macOS `utun` |
| L6 | `WfpCalloutRedirect` | 诚实预留 | 内核 ALE 重定向需要 EV 证书 + WHQL/HLK 签名的独立 `.sys` 驱动；不加载未签名内核驱动 |
| L7 | `WfpFirewall` | 已实装 | 零内核驱动 Windows BFE 动态会话（`FWPM_SESSION_FLAG_DYNAMIC`），将阻断规则与 QUIC/IPv6 防泄漏编译为 ALE 筛选器并支持事务热重载，兼容 Win7–11 (x64/ARM64) 与 HVCI，崩溃或退出由系统内核自动清理（待管理员实机验收） |
| L8 | `WinDivert` | 已实装 | 参考 ProxyBridge 架构：动态加载签名 `WinDivert.dll` + `WinDivert64.sys`/`WinDivert32.sys`，内置 8 KB 无锁 65536 端口直连位图、`lookup_tcp_owner`/`lookup_udp_owner` 进程归属与 `self_pid` 豁免、IPv4 TCP 回环 NAT 中继；WinDivert UDP 中继与 IPv6 中继监听尚未实现，仅支持 Windows x64/x86 管理员环境（待实机验收） |

## 客户端怎样接入

- **TCP** 客户端可用无认证 SOCKS5 CONNECT、HTTP/1.0 / HTTP/1.1 `CONNECT host:port`，或明文绝对 URI HTTP 代理请求（`GET`/`POST`/`PUT`/`DELETE`/`HEAD`/`PATCH`/`OPTIONS http://host[:port]/path`）。IPv6 地址带方括号。明文代理自动重写为源形式、剥离 `Proxy-*` 跳段头并强制 `Connection: close`。
- **UDP** 客户端先通过 SOCKS5 TCP 控制连接建立 UDP ASSOCIATE，再向响应中的本机中继端口发送封装报文。仅允许控制连接对端的地址和指定 UDP 源端口。端口为零时锁定首个合法报文的源端口。忽略分片及畸形报文。关闭控制连接、停止或空闲到期后释放资源。
- 选择**直连**或指定网卡直连时，由本进程连接目标。TCP 代理只接受无认证的 HTTP CONNECT 或 SOCKS5 上游。UDP 代理只接受显式启用 UDP 且无认证的 SOCKS5 上游。返回的中继主机限同一个上游 IP、通配地址或配置的同名主机，跨主机中继会被拒绝。节点缺失、认证要求、协议不支持、绑定失败和代理握手失败均不能使选定代理退回直连。

## 手动使用 PAC

[脚本生成器](../crates/proxyfilter-core/src/pac.rs)只输出一个 `FindProxyForURL`，把客户端指向 `SOCKS5 回环地址:端口`。脚本不含凭据、路由表或 `DIRECT` 备用路径。最终仍由本地规则决定出口，可能直连。客户端必须支持 SOCKS5 PAC，改端口后需重新复制。

- **复制静态脚本**时，保持默认 Mixed 运行、手动 PAC 层关闭，在 **代理分流引擎 → 分流层** 的「本机代理 + 手动 PAC 地址」一行点 **复制本机 PAC**。可自行将文本保存为 `.pac` 文件，交给支持它的客户端。默认模式不提供 HTTP 下载地址。
- **使用本机 URL** 时，在 **代理分流引擎 → 分流层** 打开「本机代理 + 手动 PAC 地址」的开关并 **确认执行**。若此前已主动停止，另点上方的 **启动监听**。监听运行时这一行显示地址，点 **复制 PAC 地址**，把它填入目标应用的 PAC 地址栏。示例为 `http://127.0.0.1:17890/proxy.pac`，IPv6 格式为 `http://[::1]:17890/proxy.pac`。以实际复制的数值地址和端口为准。
- **停止提供 URL** 时，关掉手动 PAC 那一行的开关，即回到 Mixed 并清除 PAC 许可。只停止监听会暂时关闭服务，保留模式选择。桌面端默认在启动时关闭监听端口（`auto_start_listener = false`，保底规则 `default_action = Direct`），可在 **代理分流引擎** 页开启「启动软件时自动开启监听端口」。软件不会修改第三方客户端中的设置，需自行移除旧 URL。

[本机 PAC 服务](../crates/proxyfilter-engine/src/mixed/pac.rs)仅接受无正文的 `GET /proxy.pac HTTP/1.1`，`Host` 必须与实际数字地址和端口完全一致。该请求直接返回脚本，不进入代理转发。配置里的 `localhost` 会转为 `127.0.0.1`。请求头上限为 4 KiB，处理时限 3 秒。

无窗口模式沿用同一份配置。只有 `active_engine = "SystemProxyPac"` 和 `manual_pac_enabled = true` 同时满足才会启动该模式。旧配置若选择 PAC 但缺少许可，或启动时从配置备份恢复了 PAC 模式，需要在界面重新确认或改回 Mixed。未确认时无窗口模式报错退出。请先停止程序再手动编辑配置文件。

## 引擎页怎样排布

**监听端口**卡把一个端口的所有操作放在一处：运行状态和 **启动 / 停止监听**、回环地址输入框、**保存**（改了地址才可点，改动时另有 **放弃编辑**，保存仍要二次确认）、**测试**，以及「启动软件时自动开启监听端口」开关。

**宿主机兼容条与分流层**在顶部显示当前系统版本、架构、权限和可选驱动状态，下方按 L1 → L8 列出全部 8 层及其就绪徽章，每行右侧一个开关：

- **Mixed 端口分流代理（L1）** 与 **本机代理 + 手动 PAC 地址（L2）** 共用回环监听端口、标「可并行叠加」：处于 Mixed/PAC 模式时，Mixed 底座开关常亮随监听启停，PAC 开关确认后随时叠加或关闭。
- **DirectNIC（L4）、TUN（L5）、WFP 防火墙（L7）与 WinDivert（L8）** 为已实装的独立互斥引擎，可按当前宿主环境权限与签名驱动就绪情况互斥切换（切换回 Mixed 时再回到回环模式）。
- **WinsockHook（L3）** 与 **WFP Callout 重定向（L6）** 为诚实预留项，开关置灰，不能打开。

**测试**只在监听运行时可用。[出口检测](../crates/proxyfilter/src/core/exit_ip.rs)像普通客户端一样连本机 Mixed 端口，用 HTTP CONNECT 打开到 `api.ipify.org:80` 的隧道，再发一个不带 Cookie 和认证的 `GET /`，读回一个 IP 地址并显示耗时。请求走当前规则（未命中即直连），因此显示的是这类流量实际的出口地址。这次连接也会出现在连接记录里。时限 8 秒，回复上限 8 KiB。改了监听地址后，旧结果不再显示。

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

规则另有五项扩展：`via_nic` 为代理跳指定出口网卡，优先于节点自身的 `bind_nic_id`，绑定失败即拒绝连接；`match_any_host` 让域名与地址条件取「或」，缺省（旧配置）为「与」且通常不会命中；`priority: i32` 支持在规则编辑器中显式输入整数权重或选用预设，保存与编辑通过 `sort_preserving_priorities` / `set_rule_priority` 保留自定义数值并按降序（同权重按存储顺序）评估，同时通过 `shadowed_by` 检测是否被更高优先级的启用规则完全遮蔽（工具栏 ▲▼ 调序按钮仍按位置归一化）；逻辑代理组 [`ProxyGroup`](../crates/proxyfilter-core/src/model.rs)（支持手动 `Manual`、带防抖容差 `tolerance_ms` 的自动测速 `AutoFastest`、故障转移 `Failover` 与负载均衡 `LoadBalance`）与单节点共用 `RuleAction::Proxy(id)`，按组策略解析为具体可兼容节点；`notes` / `tags` 及配置级 `extensions` 供注释标签和向后/向前可扩展字段使用。编辑、校验、档案弹窗与验收边界见[规则页与配置档案](RULES_PAGE.md)。

## Windows 与 Linux 的进程与接口

[进程查询](../crates/proxyfilter-engine/src/process.rs)区分回环入站与非回环透明捕获两条路径：Mixed 回环入站通过 `lookup_tcp_peer` 仅查回环 `ESTABLISHED` TCP 连接；TUN 与 WinDivert 通过 `lookup_tcp_owner` 与 `lookup_udp_owner` 反查发起进程及可执行文件路径。Windows 查 `GetExtendedTcpTable`（`lookup_tcp_owner` 接受非回环 `SYN_SENT | ESTABLISHED`，兼容 IPv4/IPv6 与映射地址规范化）与 `GetExtendedUdpTable`（精确 `(ip, port)` 优先，无精确项时仅在唯一 PID 匹配时回退同族通配绑定，多 PID 歧义返回未知）；Linux 读 `/proc/net/tcp{,6}`、`/proc/net/udp{,6}` 找到套接字 inode，再扫 `/proc/<pid>/fd` 找到进程（路径取 `/proc/<pid>/exe`，读不到时退回进程名），UDP 采用与 Windows 一致的精确/唯一通配规则。macOS 暂不识别进程。Mixed 下的 SOCKS5 UDP 沿用控制连接归属。通过中间代理接入时只能看到直接相连的进程。权限、竞态或超时可能使归属未知。

[接口选择](../crates/proxyfilter-engine/src/nic.rs)在 Windows 上使用 `AdapterName` 标识并通过 `IP_UNICAST_IF`/`IPV6_UNICAST_IF` 绑定套接字，Linux 通过 `/sys/class/net` 与 `SO_BINDTODEVICE`，macOS 通过 `if_nametoindex` 与 `IP_BOUND_IF`/`IPV6_BOUND_IF`。在节点或规则编辑页点击 **选择网卡** 展开接口列表。旧 `if-<序号>`、演示 ID 或失效接口需要重新选择。`DirectNic(id)` 作用于直连，节点 `bind_nic_id` 作用于到上游的连接。绑定只针对本进程的套接字，不修改系统路由或其他应用，也不指定系统解析器的出口。实际双网卡出口仍须实机验收。
