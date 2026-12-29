# ProxyFilterGUI 全层引擎技术调研与跨系统版本兼容矩阵

[文档索引](INDEX.md) · [引擎与分流规则](ENGINES_AND_ROUTING.md) · [高级防护与防环](ADVANCED_PROTECTION.md)

本文档汇总了 **ProxyFilterGUI** L1 → L8 八层流量引擎在 **Windows 7/8.1/10/11（x64 / ARM64 / x86）**、**Linux（内核 5.4+ / 6.x）** 与 **macOS（12–15 Intel / Apple Silicon）** 下的底层原理、开源参考（`InterceptSuite/ProxyBridge`、`WireGuard Wintun`、`WinDivert 2.2`、`smoltcp`、Windows BFE/WFP、WinINet）及版本兼容边界。

---

## 1. 跨操作系统与版本兼容总表

> 注：旧方案 `SystemProxyPac` 与 `WinsockHook` 均已从当前引擎枚举中移除；以下表格记录跨系统实现原理，Linux 现已实装 `NftRedirect` 与 `EbpfRedirect`（见下），macOS 实装 `PfRedirect` 与 `NetworkExtension`。

| 层级 | 引擎模式 | Win 7/8.1 (x64) | Win 10 (1809–22H2 x64) | Win 11 21H2–25H2 (x64) | Win 11 ARM64 | Linux (5.4+/6.x) | macOS (12–15) | 权限与驱动要求 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **L1** | `MixedInbound` | 完整支持 | 完整支持 | 完整支持 | 完整支持 | 完整支持 | 完整支持 | 标准用户、零驱动 |
| **L2** | 系统代理（直连本机端口） | 完整支持 (WinINet) | 完整支持 (WinINet) | 完整支持 (WinINet) | 完整支持 (WinINet) | GNOME/KDE 直写 | `networksetup` 直写 | 标准用户、零驱动 |
| **L3** | `WinsockHook`（已移除） | 已废弃 (LSP) | 受 UWP/反作弊拦截 | 受 PPL/ACG/HVCI 拦截 | 不可行 | `LD_PRELOAD` 局限 | SIP 禁止注入 | 已移除，推荐 `Tun` / `WinDivert` |
| **L5** | `Tun` (`smoltcp` + 虚拟网卡) | 需 `wintun.dll` | 需 `wintun.dll` (amd64) | 需 `wintun.dll` (amd64, WHQL) | 需 `wintun.dll` (arm64, WHQL) | `/dev/net/tun` 原生支持 | `utun` 原生支持 | 管理员/root；Windows 需官方签名 `wintun.dll` |
| **L6** | `WfpCalloutRedirect` | 需 EV 签名 `.sys` | 需 WHQL/HLK `.sys` | 需 WHQL+HVCI `.sys` | 需原生 ARM64 `.sys` | 对应 `EbpfRedirect` / `NftRedirect` | 对应 `NetworkExtension` | 需微软 HLK 认证内核驱动（源码见 `windows/wfp-redirect/`） |
| **L7** | `WfpFirewall` (用户态 BFE) | 完整支持 | 完整支持 | 完整支持 (Secure Boot/HVCI 兼容) | 完整支持 | `nft`/`iptables` 独立链 | `pf` 锚点规则 | 管理员/root、**零内核驱动** |
| **L8** | `WinDivert` (透明包改写) | 需 `WinDivert64.sys` | 需 `WinDivert.dll/sys` | 需签名驱动，**注意 24H2 HVCI/内存完整性拦截** | **无官方签名 ARM64 驱动** | 对应 `EbpfRedirect` / `NftRedirect` | 不适用 | 管理员 + 官方 `WinDivert.dll` & `.sys` |

---

## 2. 各引擎核心原理、版本坑点与修补方案

### L1：Mixed 混合本地代理（HTTP CONNECT / 明文 HTTP / SOCKS5 TCP & UDP）
- **核心能力**：回环单端口同时识别 SOCKS5（首字节 `0x05`）、`HTTP CONNECT` 隧道与 **RFC 9110 明文 HTTP 代理请求**（`GET/POST/PUT/DELETE/HEAD/PATCH/OPTIONS http://host[:port]/path`），统一走 `RuleEngine` + `LoopGuard` + `TelemetryStore`。
- **上游认证边界**：当前配置校验（`crates/proxyfilter-core/src/config/validate.rs`）与转发链路仅接受无认证 HTTP CONNECT / SOCKS5 上游节点，配置携带 `username`/`password` 会被显式拒绝（避免明文凭据落盘与未授权降级）；带认证上游与客户端到代理 TLS 留在[路线图 P2](ROADMAP_AND_ISSUES.md) 评审。
- **跨平台进程归属**：
  - Windows：Mixed 回环入站通过 `lookup_tcp_peer`（`GetExtendedTcpTable`，仅回环 `ESTABLISHED`）映射四元组；TUN 与 WinDivert 等非回环场景通过 `lookup_tcp_owner`（支持非回环 `SYN_SENT | ESTABLISHED`）与 `lookup_udp_owner`（`GetExtendedUdpTable`，精确端点优先、无精确项时仅在唯一 PID 匹配时回退同族通配绑定，多 PID 歧义返回未知）定位进程与完整路径；
  - Linux：解析 `/proc/net/tcp{,6}`、`/proc/net/udp{,6}` 与 `/proc/<pid>/fd` socket inode（UDP 沿用相同的精确/唯一通配归属逻辑）；
  - macOS：用 libproc 逐个进程读套接字（`proc_listallpids`、`PROC_PIDLISTFDS`、`PROC_PIDFDSOCKETINFO`，与 `lsof -i` 同一来源），TCP/UDP 归属规则同上。
  - 透明捕获的引擎（TUN、按程序重定向、WinDivert）不在收包或接受连接的线程里查进程表：查询交给后台线程按批完成，连接等待答案期间只缓存少量首包，查不到时按“程序未知”继续判定。

### L2：本机 PAC 与跨平台系统代理（`SystemProxyPac` + `SystemProxyManager`）
- **双模式协同**：默认继续只提供安全的回环 `/proxy.pac`（不静默改系统），同时提供显式可开关、**退出/崩溃安全恢复**的 `SystemProxyManager`：
  - **Windows 7 / 8.1 / 10 / 11**：先快照 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`（`ProxyEnable` / `ProxyServer` / `ProxyOverride` / `AutoConfigURL`），写入代理地址或 PAC URL 并包含回环与局域网绕过表（`<local>;localhost;127.*;10.*;172.16.*;192.168.*;::1`），最后调用 `wininet.dll` 的 `InternetSetOptionW(INTERNET_OPTION_SETTINGS_CHANGED)` + `INTERNET_OPTION_REFRESH` 立即通知全部浏览器与 WinINet 客户端；停止或 `Drop` 时按快照原样恢复。
  - **macOS 12–15**：通过 `networksetup -listallnetworkservices` 枚举启用服务，记录原状态并设置 `-setwebproxy` / `-setsecurewebproxy` / `-setsocksfirewallproxy` 或 `-setautoproxyurl`，停止时精准还原。
  - **Linux**：GNOME（`gsettings` `org.gnome.system.proxy`）。写 HTTP、HTTPS、SOCKS 三项（都指向 Mixed 端口）和 `ignore-hosts`（由 Windows 绕过表换算成 CIDR），写完读回模式核对；快照并还原上述各项。`gsettings` 在找不到桌面会话 D-Bus 时（常见于 sudo/root 或无桌面）会返回成功但不保存，现在会识别这种情况并报错。KDE Plasma 会话（`XDG_CURRENT_DESKTOP` 含 KDE 或 `KDE_FULL_SESSION=true`）改用 `kwriteconfig6`/`kwriteconfig5` 写 `kioslaverc` 的 `[Proxy Settings]`（`ProxyType`、HTTP/HTTPS/SOCKS、`NoProxyFor` 或 PAC 脚本），读回 `ProxyType` 核对并通知 KIO 重新读取；还原时原本没有的键会删除。

### L3：Winsock Hook / DLL 注入（兼容性分析与边界）
- **Windows 版本演进限制**：
  - Windows 8 起微软正式弃用 Winsock2 LSP，UWP/Store AppContainer 进程拒绝加载非签名 LSP；
  - Windows 10/11 启用 **ACG（任意代码防护）/ CFG / PPL（受保护进程）** 及反作弊（BattlEye、EAC、Vanguard）环境时，外部 DLL 注入会直接失败或触发安全拦截。
- **架构结论**：不向第三方进程注入未签名 DLL；本层保留实时系统安全策略探测，明确引导用户选用 **L5 TUN** 或 **L8 WinDivert** 实现零进程注入的透明分流。
- **后续增补**：应用户要求另有一个默认不启用的[进程注入](ENGINES_AND_ROUTING.md#windows-进程注入与-ndis-过滤驱动)模式，只装进规则点名的程序；上述受保护进程与反作弊限制对它同样适用，装不进时只记录日志。

### 指定网卡规则的套接字绑定
- **跨平台套接字出站绑定**：
  - **Windows 7–11**：`IP_UNICAST_IF`（IPv4 网络字节序）与 `IPV6_UNICAST_IF`（IPv6 主机字节序）+ 源地址 `bind()`，仅绑定已连接且存在首选源地址的适配器，绝不静默回退默认网卡。
  - **Linux**：`setsockopt(SO_BINDTODEVICE)` + `/sys/class/net` 枚举（不依赖额外 crate）。
  - **macOS**：`setsockopt(IP_BOUND_IF / IPV6_BOUND_IF)` + `if_nametoindex`。

### L5：跨平台 TUN 虚拟网卡引擎（Windows Wintun + 内核 System Stack / `smoltcp 0.14` 回退，Linux `/dev/net/tun` 与 macOS `utun` + `smoltcp 0.14`）
- **为什么选择 Wintun（Windows）**：WireGuard 官方发布的 `wintun.dll` 已通过 **Microsoft WHQL 签名**，在 **Windows 7/8.1/10/11（含 x64 与 ARM64、Secure Boot 开启、HVCI 开启）** 下均可直接运行，无需测试签名模式。
- **动态加载与架构自适应**：运行时通过 `LoadLibraryW` 按当前 CPU 架构自动检索：
  1. `<exe_dir>/wintun.dll`
  2. `<exe_dir>/drivers/<amd64|arm64|x86>/wintun.dll`
  3. `<data_dir>/drivers/<amd64|arm64|x86>/wintun.dll`
  4. `System32/wintun.dll`
- **路由接管与零断网回滚**：
  - Windows 使用 IP Helper API（`CreateUnicastIpAddressEntry`、`GetBestRoute2`、`ConvertInterfaceLuidToIndex`、`CreateIpForwardEntry2`、`DeleteIpForwardEntry2`）：在安装拆分默认路由 `0.0.0.0/1` 与 `128.0.0.0/1`（不删除系统原有 `0.0.0.0/0`）前，先探测物理默认 IPv4（及可选 IPv6）出口网卡索引，拒绝回环、零/Wintun 自身 LUID 或零索引（无可用物理默认 IPv4 出口时拒绝启动，避免无保护自环）；代理上游 IP 只有默认路由（或别的 VPN 的 `/1`）覆盖时才添加 `/32` 绕过路由；直连网段、静态路由或 VPN 上的节点本来就比两条 `/1` 更具体，不加路由（经默认网关的主机路由会让全机访问不到局域网里的节点）。并通过 `OutboundGuard::WindowsUnicastIf { v4, v6 }` 在协议栈所有非回环出站 TCP/UDP 套接字上设置 `IP_UNICAST_IF`（网络字节序）/`IPV6_UNICAST_IF`（主机字节序），使规则判为直连及热更新后新增代理节点的出站流量均绕过 Wintun 直出物理网卡；访问回环地址（如本机代理核），或系统本来就会绕开隧道的目标（直连网段、静态路由、VPN，可能在另一块网卡上）时自动跳过网卡钉选（macOS 对同样情况的 IPv4 目标跳过 `IP_BOUND_IF`），规则或节点已显式指定 `DirectNic`/`via_nic` 时不覆盖用户的物理网卡绑定；退出时删除拆分路由恢复原网络（Windows 管理员实机加载 `wintun.dll` 抓包尚未现场验证，当前已完成路由谓词与 `IP_UNICAST_IF` 套接字单测）；
  - Linux 打开 `/dev/net/tun`（`IFF_TUN | IFF_NO_PI`），在独立路由表 1898 放 `default dev <tun>`，再加两条规则：`pref 1898 lookup main suppress_prefixlength 0`（局域网等明细路由照常走主表）和 `pref 1899 not fwmark 0x1898 lookup 1898`。协议栈自己的上游 TCP/UDP 套接字打 `SO_MARK 0x1898`（与 `SO_BINDTODEVICE` 正交，显式 `DirectNic` 场景仍保留标记），跳过 1898 表、走原默认路由，不会绕回 TUN。启动前先清掉上次崩溃残留的同号规则和表，停止时删除。默认只接管 IPv4；在引擎页打开“接管 IPv6 流量”后，IPv6 按同样的表和规则接管，细节见 [IPv6 应用分流与 TUN 接管](IPV6_TUN.md)；
  - macOS 通过 `PF_SYSTEM` / `SYSPROTO_CONTROL` (`com.apple.net.utun_control`) 创建 `utunX`（处理 4 字节协议头）。加分裂路由前先用 `route -n get default` 记下物理出口网卡，协议栈上游套接字用 `IP_BOUND_IF` / `IPV6_BOUND_IF` 钉在该网卡上绕过 utun（回环与显式 `DirectNic` 跳过钉选）。macOS 26 起还要为物理网卡补同前缀的 `-ifscope` 路由，否则钉住网卡的出站会被判不可达；macOS 26.2 实机已验证 HTTP/HTTPS 直连与逐应用归属。
- **Windows System Stack TCP（默认优先）**：为避免用户态 TCP 协议栈的窗口与定时器瓶颈（默认 15.6ms 定时器粒度导致建连延迟约 31ms），Windows TUN 在绑定本机回环 `TcpListener`（监听在 Wintun 网卡 IPv4/IPv6 地址的临时端口）成功时用 `tun/system_stack.rs` 终止 TCP：非分片 TCP 在 Wintun 环形缓冲区中通过 `try_recv_with` / `send_with` 零拷贝原地改写（RFC 1624 增量校验和），把连接 NAT 到 Wintun 同网段合成对端地址（`/30` 的 `.253↔.254`、`/64` 的 `::1↔::2`）与本机中继端口。NAT 端口在 `10000..=65000` 单调分配，避开旧连接的 `TIME_WAIT`，重传 SYN 复用当前端口（`tun/nat_table.rs` 65536 槽无锁反查）。接受连接后经 `SlotCloser` 标记关闭、按原四元组在后台查归属与按需嗅探 SNI，再进入与 `smoltcp` 共用的 `decide_tcp`（含 FakeIP、DNS `serve_stream`、路由规则与 `LoopGuard`），上游 TCP 开启 `TCP_NODELAY`。通过 WFP 动态子层放行中继端口（每会话唯一子层 GUID）并注册到 `LoopGuard`；绑定失败自动回退下面的 `smoltcp` 栈。
- **用户态协议栈（`smoltcp 0.14`，用于非 Windows 平台、Windows 回退与全部 TUN UDP）**：在独立多线程 Tokio 运行时（4–8 worker）中实现 IPv4/IPv6 + TCP 透明终止与 UDP 数据报转发（上游连接与中继拆至 `tun/upstream.rs`），`step()` 按“收包 → 排空上行缓冲（释放接收窗口）→ 发包”顺序避免发出收缩/零窗口 ACK，停止时对全部 TCP 会话发 `RST`，被拒绝的 UDP 回 ICMP Port Unreachable，无 UDP 的节点自动走 DNS-over-TCP 回退。对同一规则快照执行判定并结合 `lookup_tcp_owner` / `lookup_udp_owner`（UDP 批量查表 `lookup_udp_batch`）反查源进程（Windows 连接表、Linux `/proc`、macOS libproc；UDP 按“已连接套接字 > 同地址未连接 > 通配绑定”取最匹配的一档，同一档出现多个进程时返回未知）后进入 `RuleEngine` + `LoopGuard`。TCP 上行具备背压控制（`pending_rx` + 通道余量检查，通道满时暂停 `recv_slice` 让 `smoltcp` 收缩接收窗口并置 `rx_stalled` 唤醒标记，客户端 FIN 后待接收缓冲排空再关闭上游写端，客户端 RST 时退出下行读避免泄漏）；Wintun 端 8 MiB 环、事件唤醒（Dekker `WakeControl` 门控消除每块 `SetEvent` 系统调用）、`SetIpInterfaceEntry` 同步网卡 `NlMtu`（默认 MTU 9000，Adaptive 预设 64 KiB 环）；UDP 命中代理规则时走无认证 SOCKS5 `UDP ASSOCIATE` 中继（校验中继主机、监控 TCP 控制连接 EOF、按空闲与关闭状态及时回收会话），对 HTTP 节点、未启用 UDP 或缺失节点严格 fail-closed 阻断而不降级直连。

### L6：Windows WFP Callout 重定向（内核驱动边界）
- `FWPM_LAYER_ALE_CONNECT_REDIRECT_V4/V6` 必须在内核态注册 Callout（`.sys` 驱动），Windows 10 1607+ 与 Windows 11 开启 Secure Boot/HVCI 时强制要求 **EV 证书 + 微软 Partner Center HLK 签名**。
- 本层提供真实签名环境探测（检测 Windows 版本、Secure Boot、HVCI、TestSigning 状态），不伪造未实装的重定向驱动；需要透明重定向请使用 **L5 TUN** 或 **L8 WinDivert**，需要内核级拦截与防泄漏请使用零驱动的 **L7 WFP 防火墙**。

### L7：Windows WFP 用户态防火墙与防泄漏引擎（`WfpFirewall`，零驱动）
- **核心优势**：直接调用系统原生 `fwpuclnt.dll`（Base Filtering Engine），**不需要任何内核驱动**，在 **Windows 7 / 8.1 / 10 / 11（x64 & ARM64、Secure Boot + HVCI 全开）** 下只需管理员权限即可真实生效。
- **崩溃安全设计**：使用 `FWPM_SESSION_FLAG_DYNAMIC` 打开动态会话——哪怕程序被任务管理器强杀或意外崩溃，Windows 内核 BFE 会在句柄释放瞬间**自动清除本程序添加的全部 SubLayer 与 Filter**，绝无残留断网风险。
- **实时规则映射**：
  - 最高权重放行本程序自身路径（`FwpmGetAppIdFromFileName0`）及回环地址（`127.0.0.0/8`、`::1`）；
  - 将启用的规则（按进程可执行路径、目标 IP/CIDR/范围/通配、目标端口、TCP/UDP 协议）按顺序编译为真实 `FWPM_LAYER_ALE_AUTH_CONNECT_V4/V6` 内核规则：`Block` 为阻断，排在阻断前面的其他动作为放行，64 位权重保证先后；防泄漏规则权重高于用户规则；
  - 按完整路径写的规则，程序还没安装（或正在被更新替换）时先等着，文件出现后约 1 秒内补上；网络共享上的程序要重新启动引擎或改动规则才会补上；
  - 联动高级防护开关：支持内核级阻断 UDP:443（强制 QUIC 降级 TCP）与 IPv6 防泄漏；
  - 支持在 BFE 事务（`FwpmTransactionBegin0/Commit0`）内热更新规则集。

### L8：WinDivert 2.2 透明分流引擎（参考 `InterceptSuite/ProxyBridge`）
- **核心设计（吸收 `ProxyBridge` 实战经验）**：
  - 运行时动态加载官方签名 `WinDivert.dll` + 同目录 `WinDivert64.sys`（x64）/ `WinDivert32.sys`（x86）；
  - 过滤表达式内置 `not impostor` 防止重注入回环，排除 `127.0.0.0/8` 与 `::1` 回环流量，显式放行 DHCP（UDP 67/68/546/547）与本程序自身中继/上游连接；
  - **批量收发与零拷贝原地改写**：`WinDivertRecvEx` / `WinDivertSendEx` 批量收发（单批最多 255 包，队列参数 16384 包 / 2000 ms / 32 MiB），按 `ip_packet_len` 拆批，全原地包用 `send_batch_inplace` 重注入（被拒单包自动回退逐包发送）；改过的包整包重算校验和（驱动的校验和有效标志不可靠：回环应答标着有效时字段其实只是部分和，增量更新会算错）；`orig_dst_and_touch` 用读锁与 `Copy` 地址替代写锁 + 流表克隆；中继使用多线程 Tokio 运行时；
  - **域名规则与每流一次判定**：可能命中域名规则的 TCP 先接到中继，读到域名再判定，与 nftables、eBPF 共用同一套中继；UDP 每条流只判定一次并记住，QUIC 后续包不会改走别处，命中数也不再按包累计；
  - **32 KiB 原子端口决策位图**：对已判定 `DIRECT` 的连接后续数据包 1 次原子读直接放行（IPv4/IPv6 × TCP/UDP 四张 `65536` bit 位图共 32 KiB），避免高频调用 `GetExtendedTcpTable` 吃满 CPU；
  - **进程归属与自进程豁免**：改用 `lookup_tcp_owner`（支持非回环 `SYN_SENT | ESTABLISHED`）与 `lookup_udp_owner` 反查源 PID，确保按进程规则命中与 `self_pid` 自身出站连接豁免生效；
  - **本机透明 TCP/UDP 中继 + Peer 校验**：改写命中 `PROXY` / `DirectNic` 规则的 TCP SYN 和 UDP 报文的目的端口到本机中继口并互换源/目的地址（重算校验和），中继收到后校验对端与原始流表一致再交由 `RuleEngine` 上游转发。IPv4 与 IPv6 各有一组中继套接字，共用同一端口号，按地址族还原原始来源。UDP 命中不支持 UDP 的节点时直接丢弃，不降级直连。实机管理员驱动抓包仍待验证；
  - **精准 Windows 错误诊断**：区分 `ERROR_FILE_NOT_FOUND(2)`（驱动缺失/被杀软隔离）、`ERROR_ACCESS_DENIED(5)`（缺管理员权限）、`ERROR_INVALID_IMAGE_HASH(577)`（签名校验失败）、`ERROR_SERVICE_DISABLED(1058)`（残留服务被禁用）、`ERROR_DRIVER_BLOCKED(1275)`（被 Windows 11 24H2 HVCI/内存完整性拦截）以及 ARM64 无官方签名驱动。

### Linux `EbpfRedirect` 与 `NftRedirect`
- **`NftRedirect`**：仅操作独立 `proxyfilter` 表（停止时整表删除，不 flush 他人规则），TCP `redirect` + UDP `TPROXY`。
- **`EbpfRedirect`**：cgroup v2 `connect`/`sendmsg`/`recvmsg` 钩子；IPv6 采用 `/104` `src ::1` 槽位路由以解决 RFC 6724 源地址不匹配问题，并保留 `[::1]` + `socket_cookie` 四条纹回退。两模式均已在 `scripts/netns/run-all.sh` 临时命名空间中实测通过。

---

## 3. 可选外部签名驱动放置路径

由于 `wintun.dll` 与 `WinDivert.dll` / `WinDivert64.sys` 属于第三方微软签名二进制组件，ProxyFilterGUI 不强行内嵌未审核二进制，而在启动对应引擎时自动按以下顺序检索：

1. 程序同目录：`./wintun.dll` 或 `./WinDivert.dll` + `./WinDivert64.sys`
2. 程序架构子目录：`./drivers/<amd64|arm64|x86>/`
3. 用户数据目录：`%LOCALAPPDATA%\ProxyFilterGUI\drivers\<amd64|arm64|x86>\`
4. 系统目录（仅 `wintun.dll`）：`%SystemRoot%\System32\wintun.dll`
