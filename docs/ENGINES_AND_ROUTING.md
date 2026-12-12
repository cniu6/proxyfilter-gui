# 引擎、规则与出口选择

[文档索引](INDEX.md) · [防护边界](ADVANCED_PROTECTION.md) · [产品对照与协议依据](REFERENCES.md)

## 八种模式的边界

[注册表](../crates/proxyfiter-engine/src/registry.rs)记录可用实现及扩展位置。只有 `MixedInbound` 能启动转发。选择未实现或缺少工厂的模式会被拒绝。没有任何模式保证应用兼容性或退出后连接继续存活。

| 模式 | 当前能力 | 使用限制 |
| --- | --- | --- |
| `MixedInbound` | 仅回环地址，HTTP CONNECT、SOCKS5 CONNECT 和 UDP ASSOCIATE | 客户端须显式配置，停止服务会结束中继会话 |
| `SystemProxyPac` | 系统代理写入预留 | 另有[静态 PAC 文本](../crates/proxyfiter-core/src/pac.rs)，必须由客户端自行采用 |
| `DirectNic` | 独立引擎预留 | Windows 下 Mixed 内的同名规则动作可为本程序的出站套接字选接口 |
| `WinDivert` | 预留 | 不装载驱动或透明改写流量 |
| `Tun` | 预留 | 不创建虚拟网卡，不接管路由或 DNS |
| `WfpCalloutRedirect` | 预留 | 无内核重定向驱动 |
| `WfpFirewall` | 预留 | 不修改系统防火墙规则 |
| `WinsockHook` | 预留 | 不向应用注入模块 |

## 客户端怎样接入

- **TCP** 客户端可用无认证 SOCKS5 CONNECT，或以 HTTP/1.0、HTTP/1.1 发送 `CONNECT host:port`。IPv6 地址带方括号。CONNECT 隧道可承载 HTTPS 访问。这里不提供普通 HTTP `GET` 转发，也不提供到代理服务器本身的 TLS 传输。
- **UDP** 客户端先通过 SOCKS5 TCP 控制连接建立 UDP ASSOCIATE，再向响应中的本机中继端口发送封装报文。仅允许控制连接对端的地址和指定 UDP 源端口。端口为零时锁定首个合法报文的源端口。忽略分片及畸形报文。关闭控制连接、停止或空闲到期后释放资源。
- 选择**直连**或指定网卡直连时，由本进程连接目标。TCP 代理只接受无认证的 HTTP CONNECT 或 SOCKS5 上游。UDP 代理只接受显式启用 UDP 且无认证的 SOCKS5 上游。返回的中继主机限同一个上游 IP、通配地址或配置的同名主机，跨主机中继会被拒绝。节点缺失、认证要求、协议不支持、绑定失败和代理握手失败均不能使选定代理退回直连。
- **PAC** 脚本中的 `FindProxyForURL` 对所有请求返回当前 Mixed 的 `SOCKS5 回环地址:端口`，不含凭据或 `DIRECT` 备用路径。仅适用于支持相应 PAC 返回值的客户端。更换端口后重新生成。文本本身不修改系统代理，也不阻止 Mixed 规则选中直连。

## 路由判定

[规则引擎](../crates/proxyfiter-core/src/rules.rs)按优先级从大到小选择首个符合条件的启用规则。同优先级沿用配置顺序。同一字段内任一值匹配即可，不同字段必须同时满足。未匹配时用 `default_action`，新配置默认为 `Direct`。预览和实际匹配共用判定，只有实际匹配累计命中。

| 条件 | 例子与边界 |
| --- | --- |
| 进程 | `editor.exe`、`edit*.exe`、`C:\Apps\?ditor.exe`。统一大小写和路径分隔符。未知进程不能命中要求进程信息的规则 |
| 域名 | `example.org` 精确匹配。`.example.org` 或 `*.example.org` 包含根域名和完整标签的子域，不匹配 `badexample.org`。`*example*` 为子串 |
| 地址 | IPv4/IPv6 CIDR 需要已知目标 IP。只收到 IP 时没有原始域名。客户端把域名交给代理时，本机不会为了匹配 CIDR 额外解析，此时不能判断远端实际解析出的 IP |
| 端口与协议 | `443`、`8000-8099`，有效端口 1–65535。已标为 QUIC 的请求也能匹配 UDP。普通 UDP 443 不自动标为 QUIC |

例如，优先级 100 的 `editor.exe` + `.example.org` + TCP 443 阻断规则先于优先级 10 的同应用直连规则。访问 `files.example.org:443` 命中前者。若客户端只提交一个 IP，域名条件不可见，可能命中后者。可用[离线预览](TESTING.md)比较两次结果。

对于直连域名，[TCP](../crates/proxyfiter-engine/src/mixed/dial.rs) 和 [UDP](../crates/proxyfiter-engine/src/mixed/udp/outbound/connect.rs) 先用系统解析目标，再用同一规则快照复核本地候选地址。复核保留进程与域名条件，考虑 IPv4 映射 IPv6 地址，且不重复增加命中数。只有复核后动作相同（包括相同接口 ID）的地址才能用于原定直连。没有合适地址时不转发。

`AdaptiveGroup` 选择符合协议、已测健康且延迟不超过阈值的最低延迟候选者。无合格节点时，仅在明确开启 `fallback_direct`、至少一个适用候选已测且没有适用候选状态未知时允许直连。否则阻断。选择成功后实际握手失败仍返回失败。

## Windows 进程与接口

[进程查询](../crates/proxyfiter-engine/src/process.rs)按回环 TCP 连接双方地址和端口查找客户端及可执行文件路径。UDP 沿用控制连接归属。通过中间代理接入时只能看到直接相连的进程。权限、竞态或超时可能使归属未知。

[接口选择](../crates/proxyfiter-engine/src/nic.rs)使用 Windows `AdapterName` 标识。旧 `if-<序号>`、演示 ID 或失效接口需要重新选择。`DirectNic(id)` 作用于直连，节点 `bind_nic_id` 作用于到上游的连接。绑定只针对本进程的套接字，不修改系统路由或其他应用，也不指定系统解析器的出口。非 Windows 平台不提供该绑定，实际双网卡出口须另行验收。
