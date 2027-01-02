# 引擎、规则与出口选择

[文档索引](INDEX.md) · [防护边界](ADVANCED_PROTECTION.md) · [产品对照与协议依据](REFERENCES.md)

## 代理入口和系统接管

「代理端口」单独管理客户端主动使用的 HTTP 与 SOCKS5 入口。端口可以单独运行，也可以和接管引擎同时运行。每个端口可指定监听地址、客户端范围、路由和出口网卡。停止引擎会保留独立端口，停止端口也不会启动或停止接管引擎。本机主端口默认 `127.0.0.1:8765`。8765 被别的程序占用时，本次运行依次改用 8766–8770、8761–8764 里第一个空闲的端口，状态栏和端口页显示实际端口，配置不改，下次启动仍先试 8765；自己填过别的端口则不换，启动失败时在诊断里提示。主端口默认随主引擎一起开着，可以在端口页关掉，也可以加密码、限定只收 HTTP 或只收 SOCKS。旧配置里没改过的 `127.0.0.1:17890` 会迁到 8765，客户端里填了旧端口的要改过来。详见[代理端口](PROXY_PORTS.md)和[IPv6 接管](IPV6_TUN.md)。

## 叠加运行

主引擎一次选一个，能叠加的会随它一起启动，规则页的方案菜单里勾选组合，右下角状态显示引擎名和本机端口地址；防火墙规则叠加时显示为 `TUN + WFP …`。

| 叠加项 | 能和谁一起运行 | 说明 |
| --- | --- | --- |
| 本机端口（默认开） | 任何主引擎 | 只接主动连它的客户端，和接管流量不冲突。叠加时不另开内置 DNS。端口被占用时主引擎照常运行，诊断里提示 |
| WFP 防火墙规则（默认关） | TUN、WinDivert、NDIS 过滤驱动、Mixed | 只做拦截。叠加时不装默认阻断，只装阻断和防泄漏规则。启动失败时整个启动失败 |
| TUN、WinDivert、NDIS 过滤驱动、nftables、eBPF、pf、Network Extension、局域网网关 | 互相不能叠加 | 都在抢同一批连接，同时开会绕圈或漏掉。TUN 本身已能按规则指定出口网卡 |

## 引擎和平台支持

[注册表](../crates/proxyfilter-engine/src/registry.rs)统一注册了从应用层到内核层的流量引擎，并通过 [`os_compat`](../crates/proxyfilter-engine/src/os_compat.rs) 在运行时检测本机 OS 版本、CPU 架构、管理员权限、Secure Boot / HVCI 与外部签名驱动。详见 [多系统引擎兼容性与实现指南](ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md)。

| 层级 | 模式 | 状态 | 当前能力与系统兼容边界 |
| --- | --- | --- | --- |
| L1 | `MixedInbound` | 已实装 | 支持 HTTP、HTTP CONNECT、SOCKS5 CONNECT 与 UDP ASSOCIATE（代理出站支持 Full-Cone NAT EIM+EIF、`MAX_FLOWS = 64`、`QUEUED_PER_TARGET = 32`，直连出站仍保留每目标源地址校验）、SOCKS4/4a。密码默认关闭，开启后 HTTP 用 Basic、SOCKS5 用用户名密码认证，SOCKS4 一律拒绝（协议本身带不了密码）。历史模式限回环，独立端口还可选具体网卡地址和客户端白名单 |
| L2 | 可选系统代理 | 需明确确认 | 指向已启动的本机回环入口，目标停止或程序退出时尝试还原 |
| L5 | `Tun` | 已实装 | Layer-3 虚拟网卡 + 协议栈（Linux/macOS 使用内置 `smoltcp 0.14` 双栈 TCP/UDP；Windows 优先使用 System Stack——把 TCP NAT 到绑定在 Wintun 地址上的本机内核监听端口，由 Windows 内核协议栈终止 TCP，绑定失败回退 `smoltcp`，UDP 与回退路径共用 `smoltcp` 栈；默认 MTU 9000，Wintun 8 MiB 环、零拷贝回调、`SetIpInterfaceEntry` 同步 `NlMtu` 并仅在自身虚拟网卡启用 `WeakHostReceive`，含 TCP 上行背压、Full-Cone NAT（EIM+EIF，子流存活标记防止淘汰或首包满队后静默黑洞，代理 EIM 在物理出口切换或连续不可达时自动重建并在零回包时告警）、IPv4/IPv6 分片重组与有界 IPv6 扩展头跳过、基于物理出口 `NlMtu` 钳制的 UDP PMTUD（回注 ICMPv4 Type 3 Code 4 / ICMPv6 Type 2 Code 0）及 TCP/UDP 进程归属）；直连 UDP EIM 拆分为 `wan`（固定公网探测地址强绑物理出口）与 `bypass`（局域网/回环不强绑 WAN `IP_UNICAST_IF`）双槽套接字，避免先局域网/回环后公网时回环进 Wintun，并在出口代次变化、遇到 `WSAEADDRNOTAVAIL`（`10049`）或连续 3 次 `WSAENETUNREACH`（`10051`）/ `WSAEHOSTUNREACH`（`10065`）时自动重建 `wan` 套接字；Windows 动态 WFP 会话同时为本进程添加入站 UDP 自放行规则（`ALE_AUTH_RECV_ACCEPT` V4/V6，`smoltcp` 回退路径同样持有，退出/崩溃由 BFE 自动撤销）；Windows 先探测物理默认出口（硬件物理网卡优先于低 metric 的 Hyper-V/WSL/Docker/VPN 虚拟网卡）再装分裂路由，只给默认路由才覆盖的代理节点加 `/32`/`/128` 绕过（热重载 `replace_context` 时异步差量同步新增/移除节点的绕过路由，并由 `OWN_BYPASS_IPS` 避免 `routed_around_tunnel` 跳过本进程代理保护），用 `OutboundGuard::WindowsUnicastIf`（`IP_UNICAST_IF`/`IPV6_UNICAST_IF`）钉在物理网卡并绑定首选单播源 IP（避免与第三方 WFP 重定向驱动共存时触发 `10049`）；运行中通过 `NotifyRouteChange2`、`NotifyUnicastIpAddressChange` 与兜底刷新跟踪物理默认出口、源 IP 和网关变化（同网卡切换 SSID/网关时也会刷新 `/32`/`/128` 旁路），无需重启 TUN；默认路由在不理会出站指定的虚拟网卡（如 Clash/mihomo 的 TUN）上时拒绝启动（`PF3093`），运行中它后开起来时 TUN 停下让出网络，Clash 只开代理端口不受影响；Linux 用独立路由表 1898 加 `ip rule` 与 `SO_MARK 0x1898`（与宿主机冲突时按槽位自动探测空闲表和优先级），被强杀时单独的看守进程立即删掉规则（网卡和路由随进程一起由内核回收，看守没能运行时下次启动再清）；macOS 用分裂路由加 `IP_BOUND_IF`，macOS 26（Tahoe）起补装同前缀 `-ifscope` 作用域路由（运行中检测默认接口/网关变化并动态刷新 `-ifscope` 与活跃 `MacBoundInterfaces`，`try_recv_with` 复用缓冲避免每包堆分配，停止时配对删除）；Windows 动态加载微软签名 `wintun.dll`（兼容 Win7–11 x64/ARM64/x86、Secure Boot 与 HVCI），Linux `/dev/net/tun`，macOS `utun` |
| L7 | `WfpFirewall` | 已实装 | 零内核驱动 Windows BFE 动态会话（`FWPM_SESSION_FLAG_DYNAMIC`），将阻断规则与 QUIC/IPv6 防泄漏编译为 ALE 筛选器并支持事务热重载，兼容 Win7–11 (x64/ARM64) 与 HVCI，崩溃或退出由系统内核自动清理；伴随模式剔除重复的 `LEAK_WEIGHT` 硬封锁，且高优先级带域名 `Permit` 规则被跳过时会抑制低优先级重叠 `Block` 规则（待管理员实机验收） |
| — | `NftRedirect` | 已实装 | Linux nftables：TCP 走 `redirect`、UDP 走 `TPROXY`，按 `/proc` 找所属程序；启动前核对 `inet proxyfilter`、规则优先级和策略路由表 1897。已占用时拒绝写入，部分失败或停止时按逆序撤销本次成功添加的条目。被强杀（`SIGKILL`、崩溃）时，单独的看守进程会立即按同样的逆序撤销这些条目，整机不会断网；看守进程也没能运行时（例如整个进程组被强杀），下次启动会先清掉没有程序监听的残留表 |
| — | `EbpfRedirect` | 已实装 | Linux cgroup v2 `connect4/6`、`sendmsg4/6`、`recvmsg4/6` 钩子改写目的地址并记下进程号，用 bpf link 持有，进程退出时内核自动摘除；需要 Linux 5.14+。原生 IPv6 首选 `fd70:6672:6f78::7f00:0/104`（`dev lo src ::1 table local`）本地槽位路由，支持单未连接 UDPv6 socket 并发访问任意数量 IPv6 目的地址（区别于 ProxyBridge 的 `EPERM` 限制）；路由或 `IPV6_TRANSPARENT` 不可用时自动回退 `[::1]` + `socket_cookie` + 16-stripe（`UDP6_PORTS = 16`）方案 |
| — | `PfRedirect` | 实验 | macOS pf：只在 `com.apple/proxyfilter` 锚点里放 `rdr` 和 `route-to`，用 `DIOCNATLOOK` 取原目的地；只管 TCP，不接管 root 进程；停止时清空锚点并释放自己的启用令牌 |
| — | `NetworkExtension` | 实验 | macOS `NETransparentProxyProvider` 系统扩展把每条 TCP/UDP 流经回环桥接交给本程序并附进程号（直连域名改用内置 `resolve_direct` 避免 FakeIP 自解环，关闭时优雅排空已入队尾帧）；Swift 端与打包脚本见 [macos/NetworkExtension](../macos/NetworkExtension/README.md)，需要 Apple 开发者签名；无签名路径已验证：universal（x86_64+arm64）`.app` 组装成功，扩展 `SYSX` 包型、`NEProviderClasses` 映射、`LSMinimumSystemVersion 11.0` 与双语用途说明均校验通过，未签名二进制未出现在 bundle 时引擎如实报缺 |
| L8 | `WinDivert` | 已实装 | Windows 通过 WinDivert 处理 TCP 和 UDP：`WinDivertRecvEx`/`WinDivertSendEx` 批量收发（队列 16384/2000ms/32 MiB）、过滤器排除回环地址、出站 IPv4/IPv6 分片重组（不再跳过直连泄漏）、改写后的包整包重算校验和、原地重注入、多线程中继运行时。UDP 支持 Full-Cone NAT（EIM+EIF）、捕获快路径（`UdpFastPath` 命中已判定流免逐包查表）、超 MTU 回包分片切分、PMTUD ICMP 回注与被拒流量 ICMP Port Unreachable 回注。内部中继分别建立 IPv4、IPv6 套接字，按地址族隔离端口判定。引擎运行期间用 WFP 动态会话放行到中继端口及本进程的入站 UDP（`ALE_AUTH_RECV_ACCEPT` V4/V6），否则 Windows 防火墙会拦下入站连接与 EIF 回包。CI 的 Windows 机器上用真实驱动跑过（见[测试](TESTING.md)） |

**切换引擎时。** 透明接管的引擎共用路由、WFP 子层和驱动状态，切换时先停旧引擎再启动新引擎（新引擎启动失败则恢复旧引擎）。两者之间的短暂时间里流量不经过任何引擎，按系统原样直连。

**中继接收缓冲。** Windows 上本机中继（代理端口、TUN 系统协议栈、WinDivert 与 NDIS）接受的连接使用 1 MiB 接收缓冲。系统按测得的带宽延迟积扩大接收窗口，本机两个程序之间往往停在约 64 KiB，会卡住上传；其他系统沿用系统自动调节。

**大量连接时。** TUN、nftables、eBPF 和 pf 查发起程序时不阻塞收包或接受连接：查询交给后台线程按批完成（一批最多 512 个），Linux 上一次扫描 `/proc` 回答整批，最近见过的程序排在前面先查。Network Extension 由系统扩展直接给出进程号，不用查。WinDivert 由独立的判定线程处理查归属请求并调用后台 `resolver` 查询（不在收包线程里查），已判直连的 TCP 流由端口决策位图直接放行，已判定的 UDP 流也走捕获快路径（`UdpFastPath`）免除逐包 `GetExtendedUdpTable` 扫描，批量 UDP 查表减少系统调用次数。等待答案的连接最多缓存 8 个首包（WinDivert UDP 队列已扩容至 32），UDP 查不到程序或被拒的目标 10 秒内不再重查。独立端口转发（`PortForward`）复用防环 `OutboundGuard`、瞬态 UDP 错误容错及 256 槽单客户端 UDP 通道。每个引擎的并发连接数受[高级防护](ADVANCED_PROTECTION.md#并发连接上限)里的上限约束（默认 8192），启动时把打开文件数上限提到系统允许的最大值。实测数字见[Linux 数据面实测](TESTING.md#linux-数据面实测)。

## 客户端怎样接入

- **TCP** 客户端可用 SOCKS5 CONNECT、SOCKS4/4a、HTTP/1.0 / HTTP/1.1 `CONNECT host:port`，或明文绝对 URI HTTP 代理请求（`GET`/`POST`/`PUT`/`DELETE`/`HEAD`/`PATCH`/`OPTIONS http://host[:port]/path`）。IPv6 地址带方括号。明文代理自动重写为源形式、剥离 `Proxy-*` 跳段头并强制 `Connection: close`。中继与上游 TCP 流统一启用 OS 级 TCP Keepalive（空闲 30s、间隔 10s，Unix 重试 3 次），半关闭时忽略对端已断开的 `shutdown()` 错误以保留反方向尾包；`mixed/dial.rs` 对双栈候选交错拨号并设 4s 单地址超时，无物理 IPv6 时各协议均优先/降级到 IPv4 hop。
- **UDP** 客户端先通过 SOCKS5 TCP 控制连接建立 UDP ASSOCIATE，再向响应中的本机中继端口发送封装报文。仅允许控制连接对端的地址（或 `0.0.0.0`/`::`）和指定 UDP 源端口；端口为零时锁定首个合法报文的源端口。忽略分片及畸形报文。关闭控制连接、停止或空闲到期后释放资源。**Full-Cone NAT 与 SOCKS5 加固**：TUN（`smoltcp` 与 Windows System Stack）、WinDivert/NDIS 及 Mixed 代理出站均支持 Full-Cone NAT（EIM+EIF；Mixed `MAX_FLOWS = 64`、`QUEUED_PER_TARGET = 32`，直连 Mixed 出站仍保持每目标源地址校验）。出站发起 SOCKS5 `UDP ASSOCIATE` 统一发送 `0.0.0.0:0` / `[::]:0`，控制连接启用 TCP Keepalive，Windows 下所有 UDP 套接字关闭 `SIO_UDP_CONNRESET` / `SIO_UDP_NETRESET` 并按 `2 MiB → 1 MiB → 512 KiB` 阶梯扩大收发缓冲，单包瞬态错误（如 `10054`/`10052`/`10040`/`10035`/`10051`/`10065`）不再杀死会话。出站与入站统一对 IPv4-mapped IPv6（`ATYP=4 ::ffff:a.b.c.d`）做规范化（转 `ATYP=1` / canonical IP）。
- 选择**直连**或指定网卡直连时，由本进程连接目标。TCP 上游支持 SOCKS5（无认证或 RFC 1929 用户名/密码）、SOCKS4/4a（可选用户标识，不支持 IPv6 目标）、HTTP CONNECT（可选 Basic 认证）、HTTPS（`rustls` TLS + `webpki-roots` 与系统根证书校验 SNI，`tls_skip_verify` 默认关闭并附风险提示）与 Shadowsocks AEAD（`aes-128-gcm`、`aes-256-gcm`、`chacha20-ietf-poly1305`），并支持多协议混合代理链。明文 TCP 代理节点（SOCKS5 / SOCKS4a / HTTP）另提供默认关闭的 `tls_fragment` 选项：仅将该连接首个 TLS ClientHello 拆成 5 字节记录头与剩余部分两次写入，不改动协议字节，非加密也非拆分 TLS 记录；在多跳代理链中，前序明文节点开启后若紧随（或经由其他明文节点后到达）`HTTPS` 跳，也会在该 `HTTPS` 跳自身的 TLS 握手前分段。UDP 上游支持显式启用 UDP 且参数有效的 SOCKS5（含 RFC 1929 认证）与 Shadowsocks AEAD，以及每一跳都是这类节点的代理链（见 [代理链](PROXY_CHAIN.md) 第 4.3 节）。SOCKS5 返回的中继主机 `BND.ADDR` 在云 1:1 NAT / 容器场景下（公网代理返回未指定/私网/CGNAT/链路本地/回环地址，或私网代理返回回环地址）安全回退到已连接的 TCP 代理对端 IP，仍严格拒绝域名和跨公网第三方重定向（防范 SSRF）。节点缺失、凭据/加密/TLS 配置无效、协议不支持、绑定失败和代理握手失败均不能使选定代理退回直连。凭据仅保存在本地配置（或用户显式导出的 YAML/PPX/原生档案）中，`ProxyNode` 的 `Debug` 输出与错误消息均不打印密码或密钥。

## 首次启动

新桌面配置默认选中 TUN，保持停止，此时不开端口；启动后同时开本机端口 `127.0.0.1:8765`。可直接创建独立代理端口，或者在引擎页选择系统接管方式。`auto_start_listener` 只控制主引擎自启，独立入口各有自己的启用状态。旧 `MixedInbound` 配置继续保留原监听地址。历史 `SystemProxyPac` 配置不在当前引擎枚举中，解析时拒绝不兼容的模式。

## 各系统的不注入方案

“指定网卡”是规则的动作，接管流量的引擎和本机端口都支持。原来单独的“指定网卡出站”模式已删除；选着它保存的配置会改用 Windows x86/x64 的 WinDivert、Linux 的 nftables，其他系统的 TUN。

“不注入”指不往别的程序里塞 DLL 或改它的代码，只在网络层面接管（原 Windows/Linux 进程注入与 Windows WFP 内核重定向已于 2026-12 移除，详见[引擎清理记录](ENGINE_CLEANUP_2026-12.md)）。按系统整理如下，全部都会出现在引擎页。“实验”表示代码已完成并有单元测试，但还没在该系统的真机上跑过，切换时会多一句提醒：

| 系统 | 方案 | 状态 | 说明 |
| --- | --- | --- | --- |
| 三端 | TUN 虚拟网卡 | 已实装，默认 | 建一块虚拟网卡把流量收进来，再按规则直连或走代理；按进程分流靠连接表反查。需要管理员或 root |
| 三端 | 独立代理端口 | 已实装，可选 | 只处理主动接入的客户端流量 |
| Windows | WinDivert 数据包拦截 | 已实装 | 用户态改包，不建虚拟网卡；需要管理员和签名驱动文件；参考 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) 的 Windows 实现 |
| Windows | WFP 防火墙规则 | 已实装 | 只能拦截，不能转发。规则按顺序生效，排在阻断前面的直连或代理规则是它的例外；只写程序名或通配的规则，对引擎启动后见过的程序生效，新程序第一次启动后约 1 秒内补上；默认动作「阻断」只管 TCP 和 UDP，放行回环、DHCP 和代理核心；只写域名的规则不生效，因为系统在连接时只给地址 |
| Linux | nftables 按程序重定向 | 已实装 | 本机发出的 TCP 用 `redirect`、UDP 用 `TPROXY` 转到本地中转，再按连接所属程序执行规则；自己的上游连接、节点探测和 Mixed 出站都打标记绕开；思路参考 [cproxy](https://github.com/NOBLES5E/cproxy) 与 sing-box 的 `auto_redirect`。已在隔离网络命名空间实测 |
| Linux | eBPF cgroup 连接钩子 | 已实装 | 在 `connect4/6`、`sendmsg4/6` 钩子里把目标改成 `127.a.b.c` / `fd70:6672:6f78::7fab:cdef`（`src ::1` 本地路由）槽位并记下进程号，`recvmsg4/6` 还原回包来源（`BPF_PROG_TYPE_CGROUP_SOCK_ADDR`，见 [docs.ebpf.io](https://docs.ebpf.io/linux/program-type/BPF_PROG_TYPE_CGROUP_SOCK_ADDR/)）；字节码手写、无需 clang；路由不可用时回退 `[::1]` + `socket_cookie` 4-stripe。已在隔离网络命名空间实测（含单未连接 UDPv6 socket 访问 6 个不同目的地址） |
| macOS | Network Extension 透明代理 | 实验 | `NETransparentProxyProvider`（macOS 11+），TCP 与 UDP 按程序接管；需要打包成 `.app`、Apple 开发者签名、Network Extension 权限和公证 |
| macOS | pf 重定向 | 实验 | 系统自带包过滤做 `rdr`，不需要签名；按 libproc 反查程序，只管 TCP |

## Windows NDIS 过滤驱动与 Linux 局域网网关

这两个模式都是实验状态。原 Windows 与 Linux 的「进程注入」模式已移除，见[引擎清理记录](ENGINE_CLEANUP_2026-12.md)。

**NDIS 过滤驱动**（[ndis_engine](../crates/proxyfilter-engine/src/ndis_engine/mod.rs)）经 [WinpkFilter](https://www.ntkernel.com/windows-packet-filter/) 驱动在 IP 协议栈下面截取本机发出的以太网帧，复用 WinDivert 引擎的改包和路由判定。驱动截不到本机发给自己的包，所以转给本机中转的 TCP 会交换源和目的地址，让中转的回包从网卡发出；发出方向的校验和本来由网卡补，截下后由引擎自己算。

- Windows 安装包和便携包自带驱动：NT KERNEL 官方的 3.6.2 签名安装包，原样附带（校验值固定在 [fetch_drivers.ps1](../installer/fetch_drivers.ps1)，校验过的副本内置在 [installer/drivers](../installer/drivers) 仓库里，打包不联网）。驱动不是开源软件，不适用本项目的 MIT 许可证，仅限非商业使用，见 [WinpkFilter-NOTICE.txt](../installer/WinpkFilter-NOTICE.txt)。
- 电脑上没有该驱动时，切到本模式会先弹确认框，安装过程单独显示（`msiexec` 超过 3 分钟结束并报错），装好后自动切换。从开机自启或命令行启动时仍直接静默安装，安装包会把作者的代码签名证书加入“受信任的发布者”。已经装过的直接使用，不升级也不卸载。
- 卸载本软件时只移除本软件装的那份；便携版在“应用和功能”里卸载 Windows Packet Filter。
- Win7 需要系统支持 SHA-2 驱动签名（KB4474419、KB3033929）。
- 只接管已启动时和之后出现的 TCP/IP 网卡的发出方向；出站 IPv4/IPv6 分片经有界重组后再参与分流（不再跳过直连泄漏），超 MTU 的 UDP 回包按以太网帧上限（无 VLAN `1500` 字节 IP MTU，单层 802.1Q VLAN `1496` 字节）自动分片切分回注，单包发送失败仅丢弃该包并记节流日志而不杀死会话。
- 需要管理员权限。CI 在一次性的 Windows 机器上装驱动实跑分流、再卸载；Win7、ARM64 尚未实机验证。

**局域网网关**（[gateway](../crates/proxyfilter-engine/src/redirect/gateway.rs)）让局域网里的手机、电视或其他电脑经本机分流。在设备上把网关设成本机地址，DNS 设成公共 DNS。默认不启用，在引擎页选中并确认后才接管。

- 用 nftables `prerouting` 链加 `TPROXY`，只处理从别的接口进来、来源是内网地址、目的地不是本机的 TCP 和 UDP。本机自己的程序不受影响，不向网络开监听端口。
- 连接记录里的“程序名”是设备的 IP，所以规则的程序栏填设备地址就能按设备分流。
- 不改系统设置，也不需要打开 IP 转发。ICMP（ping）等其他协议不处理。IPv6 只服务本地地址（`fc00::/7`）来源。
- 设备把 DNS 指向本机地址时，查询不经过规则；本机没有 DNS 服务时会查不到域名。
- 本机防火墙要放行这些流量。能访问到本机可达的网络（含本机的 VPN 网段）。本机上的容器走桥接网段出网时也会按规则处理。
- 停止时删除整张 `inet proxyfilter_gw` 表和路由表 1896 的策略路由；被强杀时由看守进程撤销。

### macOS 方案选型（调研对比）

| 方案 | 层级 | 逐程序归属 | 转发能力 | 门槛 | 结论 |
| --- | --- | --- | --- | --- | --- |
| 手工 utun + smoltcp（本程序默认 TUN） | 包 | 连接表反查 | 全 TCP/UDP | 管理员（配路由） | **主路径**：无需 Apple 签名即可全系统接管，与 sing-box/ClashX 同路线 |
| `NETransparentProxyProvider` | 流 | 系统直接给出 | 逐流可选接管或放行 | 签名 + NE 权限 | **增强路径**：归属最准；`handleNewFlow` 返回 `false` 时系统直连放行而非拒绝（macOS 11+） |
| pf `rdr`/`route-to` | 包 | libproc 反查 | 仅 TCP | root | 受限辅助：pf 规则只能按 user/group 匹配、不能按 App；DNS 查询经 mDNSResponder 不在控制内；UDP 不接管 |
| `NEPacketTunnelProvider` | 包 | 按 `NEAppRule` 匹配 | 全 IP 包 | 签名 + NE 权限 | 未采用：与透明代理同为签名扩展却只给到包层，逐流决策需自行重建 TCP 状态；手工 utun 覆盖同等接管且免签名 |
| `NEFilterDataProvider`（内容过滤） | 流 | 系统直接给出 | 只能放行/丢弃，不能转发或修改流（Little Snitch 同类机制） | 签名 + NE 权限 | 未采用：无法执行代理动作；其归属能力可由 NE 透明代理等价获得 |
| `NEDNSProxyProvider` / DNS 设置 | DNS | 无（解析器层面） | 仅域名解析 | 签名 + NE 权限 | 未采用：只管域名不接管连接，分流粒度不足 |
| Mixed/SOCKS5 端口 + 系统代理 | 应用层 | 接入方自带 | TCP/UDP（SOCKS5 `UDP ASSOCIATE`） | 无 | 兜底常开：客户端主动接入即可 |

组合逻辑：无需签名时 TUN 全权接管；打包签名后 NE 透明代理提供更准的逐程序归属与逐流放行；pf 在仅 TCP 且可以 root 运行的场景免签名补充；端口模式始终可用。一次只选一种主引擎，Mixed 端口和防火墙规则可叠加（见[叠加运行](#叠加运行)）。

## 引擎页与端口页

- 引擎页上半部分只放开关，按在系统里的深度从浅到深编号（系统路由、系统过滤、虚拟网卡、内核连接层、内核数据包层）；下面按同样的编号说明每个模式做什么、何时用。每个开关都能关掉（含默认的 TUN），关掉后只用本机端口，不接管系统流量；端口在代理端口页启动和停止。
- 缺驱动、缺组件或当前系统不支持的模式，开关置灰。模式没能启动时报 PF1052，附加的防火墙规则没能启动时报 PF1053，两种都撤销这次改动；实时日志里只记事件码和 Windows 错误码。
- 引擎页和规则页快捷菜单共用[系统支持范围](../crates/proxyfilter/src/ui/views/engines/platform.rs)。Linux 和 macOS 分别提示所需的设备、系统工具或扩展。就绪标签只反映检测到的条件，实际运行以启动结果为准。停止和切换系统级引擎共用二次确认，后台处理启停。一次选一种主引擎，能叠加的随它一起运行。选择 TUN 时可在停止状态调整 IPv6 接管。
- 代理端口页独立管理各 Mixed 入口。系统代理只能指向运行中的回环地址。若端口被停用、删除或改为局域网入口，应用尝试恢复原系统代理。只想按应用设置时，在对应客户端填写本地端口即可。
- 主端口的出口测试经本地规则发明文 HTTP 请求：先问 `api.ipify.org:80`，它失败或 3 秒没回应时再同时问 `ipv4.icanhazip.com` 和 `checkip.amazonaws.com`，整次最长 12 秒。结果下面写明命中的规则和走向，引擎能判断原因时一并写出。新工具页可通过 HTTPS 分别查询两种地址族的本机和节点出口。见 [IP 信息](IP_INFO.md)。

## 驱动被系统拦截

WinDivert 被系统拒绝时（错误 577 或 1275）报 PF1054 或 PF1055，不再只报引擎启动失败。引擎页 WinDivert 那一行的“查看原因”按 [driver_policy.rs](../crates/proxyfilter-engine/src/driver_policy.rs) 的检测结果说明：

| 检测到 | 软件做什么 |
| --- | --- |
| Windows 驱动程序策略处于强制模式（`CiTool -lp -json`） | 只说明。移除它要删启动分区里的策略文件，无法在系统里恢复，本软件不做 |
| 内存完整性开着 | 确认后把 `HypervisorEnforcedCodeIntegrity\Enabled` 设为 0，重启生效；引擎页提供“恢复内存完整性” |
| 内存完整性由组策略或设备管理下发，或带 UEFI 锁 | 只说明，不修改 |

“内存完整性开着”只说明它可能是原因。WinDivert 2.2.2 驱动带微软的硬件兼容发布者签名，拦截原因要以那台电脑的错误码和“代码完整性”事件日志为准。

## TUN 下的 ping

TUN 的分半路由把回显请求也收进隧道，SOCKS 和 Shadowsocks 都带不了 ICMP。规则判直连（含指定网卡）的目标，由本机在隧道外发出真实 ping，有回应才回给应用；FakeIP 目标先解析出真实地址。走代理和被阻断的目标保持无响应：应答会声称一个没人测过的可达性，直连去 ping 又会让对方看到本机地址。规则里带端口的条件不匹配 ping。实现见 [icmp.rs](../crates/proxyfilter-engine/src/tun/icmp.rs)。Windows 与 macOS 上尚未实机验证。

## 内置 DNS 与 FakeIP

TUN 引擎启用内置 DNS 时，进入隧道的 UDP/TCP 53 由内置解析器应答（系统自己的查询要打开「接管系统 DNS」才一定交给它）；FakeIP 模式下，目的地址在池内的流量先还原为域名再评估规则，直连用上游解析器取得真实地址，代理节点收到域名。Mixed 引擎可额外提供回环 DNS 监听，并对 CONNECT/SOCKS5 目标中的 FakeIP 做同样还原。池内未映射的地址一律拒绝。详见[内置 DNS 与 FakeIP](ADVANCED_PROTECTION.md#内置-dns-与-fakeip)。

## 路由判定

[规则引擎](../crates/proxyfilter-core/src/rules.rs)按优先级从大到小选择首个符合条件的启用规则。同优先级沿用配置顺序。同一字段内任一值匹配即可，不同字段必须同时满足。未匹配时用 `default_action`，新配置默认为 `Direct`。预览和实际匹配共用判定，只有实际匹配累计命中。全局规则按目的地建了[索引](../crates/proxyfilter-core/src/rules/host_index.rs)：精确域名、域名后缀、按前缀长度分组的 IPv4/IPv6 网段各一张表，没有主机条件的规则单列。每次只检查可能命中的规则，再按优先级取第一条，结果与逐条扫描相同（随机对比测试固定了这一点）。十万到一百万条规则时单次判定仍在 1 微秒内（见 [TESTING.md](TESTING.md) 2026-12-20 实测：紧凑 `Box<[_]>` 索引与零分配三元组优化后，100 万条精确/后缀规则平均 411–499 ns，若为 100 万条独立 `RoutingRule` 对象则约占 785 MiB 私有内存；早先约 210 MB 为紧凑域名列表口径）。

| 条件 | 例子与边界 |
| --- | --- |
| 进程 | `editor.exe`、`edit*.exe`、`C:\Apps\?ditor.exe`。统一大小写和路径分隔符。未知进程不能命中要求进程信息的规则 |
| 域名 | `example.org` 精确匹配。`.example.org` 或 `*.example.org` 包含根域名和完整标签的子域，不匹配 `badexample.org`。`*example*` 为子串 |
| 地址 | IPv4/IPv6 CIDR、单个 IP、`起点-终点` 范围和 IPv4 尾段通配（如 `192.168.*.*`）需要已知目标 IP，展开上限为每条 512 个前缀、每规则 4096 个。客户端把域名交给代理时，本机不会为了匹配 CIDR 额外解析，此时不能判断远端实际解析出的 IP。域名与地址同时填写时由 `match_any_host` 决定取「任一命中」或旧配置的「两者同时满足」 |
| 端口与协议 | `443`、`8000-8099`，有效端口 1–65535。已标为 QUIC 的请求也能匹配 UDP。普通 UDP 443 不自动标为 QUIC。协议为「任意」的规则可用 `udp_action` 对 UDP/QUIC 单独指定动作，代理类的 UDP 动作还可用 `udp_egress` 单独指定出口网卡 |

例如，优先级 100 的 `editor.exe` + `.example.org` + TCP 443 阻断规则先于优先级 10 的同应用直连规则。访问 `files.example.org:443` 命中前者。客户端向 Mixed 端口只提交 IP 时，和透明引擎一样从头几个字节里读域名，见下一节。可用[离线预览](TESTING.md)比较两次结果。

### 透明引擎里的域名规则

TUN、nftables、eBPF、pf、Network Extension、WFP 重定向和 WinDivert 只看得到目标 IP；代理端口的 SOCKS5、HTTP CONNECT 客户端也可能先自己解析，只提交 IP。没有启用 FakeIP 时，它们从应用发出的头几个字节里读域名（[sniff.rs](../crates/proxyfilter-engine/src/sniff.rs)），再评估规则：

- **能读到**：TLS 的 SNI、明文 HTTP 的 `Host`、QUIC v1/v2 的 Initial 包（ClientHello 分在多个包里也能拼起来）。字节只读不改，原样转发。
- **只在需要时等**：只有当某条域名规则还可能胜过按 IP 得出的结果时才等这些字节，其余连接照旧立即判定。TCP 要先完成握手才能等到这些字节，所以被域名规则阻断的连接是先接通再重置。
- **等待时间**：80、443、8080、8443 等应用先开口；SSH、SMTP、MySQL 等服务器先开口的端口不等；其他端口最多等 100 毫秒，读不到就按 IP 判定。
- **发往代理的目标**：由域名规则决定走代理时，把域名交给代理，本机 DNS 被污染也不影响；其他情况仍用应用选的 IP。
- **代理端口**：客户端只提交 IP、又有域名规则可能改变结果时，先应答连接成功再读域名；之后被规则阻断或连不上时，客户端看到的是连接重置，不是 SOCKS5 或 HTTP 的错误码。SOCKS5 UDP 从 QUIC 首包读。
- **读不到**：加密的 ClientHello（ECH）只露出外层域名，其他协议没有域名。这些流量要按域名分流时，启用 [FakeIP](ADVANCED_PROTECTION.md#内置-dns-与-fakeip)。

**连接记录优先显示域名。** 上面不必等域名的连接，也会在转发时从应用发出的首个消息里读名字，读到后把记录的「目标」从 IP 换成域名；连接不多等，路由和发给代理的目标也不变，地址仍可在详情里看到、仍能搜到。下列情况保持显示 IP：服务器先开口或不带域名的协议、接管启动前就已建立的连接、被阻断或在应用开口前就失败的连接、发给 HTTP 代理的请求，以及 ECH 的通用外层名 `cloudflare-ech.com`。表格够宽时，「目标」列会先让速度和累计量列收起，再去截断域名。

被规则阻断的 TCP 在 TUN 和 WinDivert 里回 RST，应用立即失败，不再等到超时。上游中途重置时也以 RST 交给应用，避免把下载中断当成正常结束。

**窗口试算与实际接入已对齐 IPv4 映射地址。** [试算输入](../crates/proxyfilter/src/ui/views/rules/decision.rs)会剥离 IPv6 方括号并用 `IpAddr::to_canonical` 将 `::ffff:127.0.0.1` 等 IPv4 映射的 IPv6 地址规范化为 IPv4，与 [TCP 入口](../crates/proxyfilter-engine/src/mixed/protocol.rs) 及 [UDP 入口](../crates/proxyfilter-engine/src/mixed/udp/wire.rs) 判定一致。Mixed 接入仍只接受符合格式的 ASCII 主机名，试算只使用已保存策略，不发起实际网络连接。

对于直连域名，[TCP](../crates/proxyfilter-engine/src/mixed/dial.rs) 和 [UDP](../crates/proxyfilter-engine/src/mixed/udp/outbound/connect.rs) 先用系统解析目标，再用同一规则快照复核本地候选地址。复核保留进程与域名条件，考虑 IPv4 映射 IPv6 地址，且不重复增加命中数。只有复核后动作相同（包括相同接口 ID）的地址才能用于原定直连。没有合适地址时不转发。

`AdaptiveGroup` 按[候选策略](../crates/proxyfilter-core/src/rules/policy.rs)选择有成功探测记录、协议与引擎相兼容（TCP 支持五种上游协议且认证/加密/TLS 参数有效，UDP/QUIC 支持启用 UDP 且参数有效的 SOCKS5 或 Shadowsocks）、耗时不超过阈值且耗时最低的节点。[节点测速](#节点测速)的结果在会话内保留、没有自动过期机制，不能证明 UDP 可用。

若没有合格节点，仅在明确开启 `fallback_direct`、筛选后至少有一个候选记录了耗时且没有未知候选时允许直连。否则阻断。同一节点解析到多个地址时，前一地址 TCP 拒绝、下一地址在连接前被本地策略拒绝，整次结果记为未知。单纯 TCP 拒绝仍计为有耗时的失败。两者对允许直连回退的区别见[回归测试](../crates/proxyfilter/src/core/tests/probes.rs)。选择代理后实际握手失败仍返回失败。

规则另有五项扩展：`via_nic` 为代理跳指定出口网卡，优先于节点自身的 `bind_nic_id`，绑定失败即拒绝连接；`match_any_host` 让域名与地址条件取「或」，缺省（旧配置）为「与」且通常不会命中；`priority: i32` 支持在规则编辑器中显式输入整数权重或选用预设，保存与编辑通过 `sort_preserving_priorities` / `set_rule_priority` 保留自定义数值并按降序（同权重按存储顺序）评估，同时通过 `shadowed_by` 检测是否被更高优先级的启用规则完全遮蔽（拖动和工具栏置顶/置底仍按位置归一化）；逻辑代理组 [`ProxyGroup`](../crates/proxyfilter-core/src/model.rs)（支持手动 `Manual`、带防抖容差 `tolerance_ms` 的自动测速 `AutoFastest`、故障转移 `Failover`、负载均衡 `LoadBalance` 与随机 `Random`）与单节点共用 `RuleAction::Proxy(id)`，按组策略解析为具体可兼容节点；自动测速、故障转移、负载均衡与随机组的成员在有流量入口运行时每 30 秒自动复测一次（见[节点测速](#节点测速)），经某成员的连接在收到任何回复前失败时，10 秒内会立即重测该成员，失败的成员随即被跳过、恢复后自动回到原顺位；启用的规则或默认规则直接（或经手动组）使用的节点与链按同样节奏复查，节点页不会把正在转发流量的节点一直显示为「尚未探测」（[健康复查](../crates/proxyfilter/src/core/health.rs)）；健康探测通过共享原子观测槽原地更新 `healthy`/`latency_ms` 并做去抖——只有真实改变路由结果时才递增快照 `version` 并重新发布（`LocalCores` 仅跟踪 `lineage_id` 与 `endpoints_epoch`，不再每 30 秒重扫全机套接字表）；各引擎热重载均改为“单会话路由指纹复核”，只驱逐受影响的 UDP 会话（保留未受影响的游戏/WebRTC 会话、已嗅探 QUIC `host` 及仍健康的 `LoadBalance`/`Random` 粘性成员），消除每 30 秒清空全机 UDP 会话导致的断连；`notes` / `tags` 及配置级 `extensions` 供注释标签和向后/向前可扩展字段使用。编辑、校验、档案弹窗与验收边界见[规则页与配置档案](RULES_PAGE.md)。

### 节点测速

节点和代理链都用同一个测速地址，代理节点页的「测速地址」可改，缺省 `https://www.bing.com`（国内外都能访问）。测速会带节点自己的账号密码完成代理握手，在隧道里向该地址发两次 `HEAD`，只计第二次的往返时间，所以不同协议的数字可以直接比较；任何 HTTP 状态码都算访问成功。域名由代理解析，不在本机查询。自动代理组和规则用到的节点在运行时每 30 秒按同样方式复测，因此会定期经这些节点访问测速地址。

节点端口连不上时记为「已测、不可用」。端口能连上但握手或访问测速地址失败时，节点记为不可用且不记耗时，代理组不会因此改走直连，避免地址填错或站点打不开时流量直连出去。地址留空时只检查节点端口的 TCP 连接，不发握手。写法支持 `http://`、`https://` 和不带协议的域名（按 HTTPS），不接受带账号密码的地址。

## 三端的进程与接口

[进程查询](../crates/proxyfilter-engine/src/process.rs)区分回环入站与非回环透明捕获两条路径：Mixed 回环入站通过 `lookup_tcp_peer` 仅查回环 `ESTABLISHED` TCP 连接；TUN 与 WinDivert 通过 `lookup_tcp_owner` 与 `lookup_udp_owner` 反查发起进程及可执行文件路径。Windows 查 `GetExtendedTcpTable`（`lookup_tcp_owner` 接受非回环 `SYN_SENT | ESTABLISHED`，兼容 IPv4/IPv6 与映射地址规范化）与 `GetExtendedUdpTable`（精确 `(ip, port)` 优先，无精确项时仅在唯一 PID 匹配时回退同族通配绑定，多 PID 歧义返回未知）；Linux 读 `/proc/net/tcp{,6}`、`/proc/net/udp{,6}` 找到套接字 inode，再扫 `/proc/<pid>/fd` 找到进程（路径取 `/proc/<pid>/exe`，读不到时退回进程名），UDP 按“已连接且远端相符的套接字 > 同地址未连接 > 同端口通配绑定”取最匹配的一档，同一档出现多个进程时返回未知，不猜；macOS 用 libproc 逐个进程读套接字（[macos_libproc](../crates/proxyfilter-engine/src/process/macos_libproc.rs)），和 `lsof -i` 同一来源，TCP/UDP 规则同上（仅交叉编译检查）。Mixed 下的 SOCKS5 UDP 沿用控制连接归属。通过中间代理接入时只能看到直接相连的进程。权限、竞态或超时可能使归属未知。

[接口选择](../crates/proxyfilter-engine/src/nic.rs)在 Windows 上使用 `AdapterName` 标识并通过 `IP_UNICAST_IF`/`IPV6_UNICAST_IF` 绑定套接字，Linux 通过 `/sys/class/net` 与 `SO_BINDTODEVICE`，macOS 通过 `if_nametoindex` 与 `IP_BOUND_IF`/`IPV6_BOUND_IF`。在节点或规则编辑页点击 **选择网卡** 展开接口列表。旧 `if-<序号>`、演示 ID 或失效接口需要重新选择。`DirectNic(id)` 作用于直连，节点 `bind_nic_id` 作用于到上游的连接。绑定只针对本进程的套接字，不修改系统路由或其他应用，也不指定系统解析器的出口。实际双网卡出口仍须实机验收。
