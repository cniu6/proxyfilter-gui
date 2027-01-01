# VPN 节点

节点类型除了代理协议，还可以是 VPN 服务器。应用自己完成整个协议（不调用系统 VPN、不建系统网卡、不改路由和 DNS），在隧道内用自带的用户态 TCP/IP 栈打开连接，所以它和其它节点一样用在规则、代理组和代理链里。

目前支持 **L2TP** 和 **L2TP/IPsec（预共享密钥）**。PPTP 尚未支持。

## L2TP

- L2TPv2（RFC 2661）+ PPP，认证支持 PAP、CHAP-MD5、MS-CHAP-V2，需要用户名和密码。默认端口 UDP 1701。
- 节点不填预共享密钥时是纯 L2TP，**流量本身不加密**；填了就走 L2TP/IPsec。
- 只有 IPv4：IPv6 目标经 L2TP 节点会失败，不会改走直连。
- 域名由服务器下发的 DNS 在隧道内解析（服务器没给时在隧道内问 1.1.1.1 / 8.8.8.8）；节点填了独立 DNS 时按节点设置。
- 同一服务器、同一账号的所有连接共用一条登录会话；空闲 10 分钟、停止引擎或退出应用时断开，断线后下一次连接重新登录。登录失败后 5 秒内的连接直接沿用这个结果。
- 节点测试按“能否登录”和“经隧道请求测试地址的时间”计算。

## IPsec

- IKEv1 主模式 + 快速模式，只支持预共享密钥（不支持证书）。命令行用 `--ipsec-psk-env` 或 `--ipsec-psk-file`。
- 阶段一按顺序提议 AES-256/128 或 3DES，SHA-256 或 SHA-1，DH 组 14 或 2；ESP 提议 AES-CBC 或 3DES，HMAC-SHA1-96 或 SHA-256-128。不支持 AES-GCM、椭圆曲线组和 IKEv2。
- 始终使用 NAT 穿越（UDP 500 协商，之后 UDP 4500 承载 ESP），服务器需支持 RFC 3947。只有 IPv4。
- 不做重新协商：提议的有效期是 8 小时。服务器提前结束安全关联时当前连接会断开，下一次连接重新登录。
- 预共享密钥和节点密码一样，以配置里的方式保存，日志里会被遮盖。

## 在链里

| 用法 | TCP | UDP |
| --- | --- | --- |
| 单独使用 | 支持 | 支持 |
| 链的第一跳，后接代理节点 | 支持 | 不支持（按阻断处理） |
| 链的第二跳及以后 | 不支持（保存时报 PF3094） | 不支持 |

## 导入导出

原生 TOML / JSON 配置保存 L2TP 节点。Clash 和 PPX 格式没有对应类型，导出含 L2TP 节点的配置时会报错而不是丢掉节点。旧版本读不了含 L2TP 节点的配置。

## 验证范围

对 SoftEther VPN Server 实测（L2TP 和 L2TP/IPsec）：登录、错误密码和错误密钥、TCP 大流量与并发、UDP（含超过链路 MTU 的数据报）、隧道内解析域名、单节点与链首跳。其它服务器实现（含 Windows RRAS、路由器、strongSwan + xl2tpd）、Windows / macOS 实机、经虚拟网卡和透明代理引擎的路径还没有实测。

需要真实服务器的测试默认跳过（设 `PROXYFILTER_L2TP_PSK` 即测 IPsec），运行方式见 `crates/proxyfilter-engine/src/vpn/server_tests.rs` 开头和 `chain_matrix_tests.rs` 里的 `a_vpn_node_works_alone_and_as_the_first_hop`。
