# 代理工具对照与公开反馈

[文档索引](INDEX.md) · [引擎与分流](ENGINES_AND_ROUTING.md) · [防护边界](ADVANCED_PROTECTION.md)

对照限定在下列产品、版本或文档页。官方资料说明设计，用户工单反映特定环境的现象。二者都不能证明本项目已经具备相同能力。

## 官方资料与设计取舍

| 来源 | 可核对的事实 | 对本项目的影响 |
| --- | --- | --- |
| Proxifier Windows v4 的[标准版驱动](https://www.proxifier.com/docs/win-v4/install.html)、[便携版引擎](https://www.proxifier.com/docs/win-v4/engines.html)、[分流规则](https://www.proxifier.com/docs/win-v4/rules.html) | 标准版明确使用 WFP callout 驱动，便携版单独说明引擎。规则包含应用、目标和端口条件；v4.14 静态分析与本仓库历史 WFP 驱动对比见[Proxifier WFP 分析记录](archive/PROXIFIER_WFP_ANALYSIS.md) | 区分系统级接管和显式代理。按多个条件联合预览路由 |
| Proxifier v4 的[连接循环](https://www.proxifier.com/docs/win-v4/loop.html)、[名称解析](https://www.proxifier.com/docs/win-v4/dns.html) | 官方区分连接循环与名称解析循环，并说明经代理解析和本地解析的切换 | 分开记录两类诊断，不把所有重复请求都归因于解析器 |
| [ProxyBridge 官方仓库](https://github.com/InterceptSuite/ProxyBridge) | 项目说明按进程路由、TCP/UDP 和系统级接管。Windows 实现注明 WinDivert | 单独保留 WinDivert 入口，不能将本机代理端口描述为透明接管 |
| [Mihomo TUN 文档](https://wiki.metacubex.one/config/inbound/tun/)与 [sing-box TUN 文档](https://sing-box.sagernet.org/configuration/inbound/tun/) | 两者把 TUN、路由和 DNS 分开配置，并列出平台相关行为。Mihomo 还说明多出口和局域网 DNS 的限制 | 将网卡选择、DNS、虚拟网卡按不同场景验收。不将某个内核的选项推广到所有 Clash 客户端 |
| [Xray 内置 DNS](https://xtls.github.io/config/dns.html) | 不同 DNS 服务器配置下，请求是否通过路由组件有所不同 | 排查时核对上游解析路径。不能仅凭进程名判定 DNS 循环或授予直连例外 |
| [ForceBindIP 作者说明](https://r1ch.net/projects/forcebindip) | 通过影响目标应用的套接字调用选择接口。作者明确提到应用兼容性和 DNS 限制 | 本项目只在自身新建的出站套接字上选择接口，不向目标应用注入代码 |

## 公开用户工单

- [v2rayN #9599](https://github.com/2dust/v2rayN/issues/9599) 请求按优先级组合进程和目标条件。可让同一进程访问两个目标，核对试算和实际命中是否都按优先级区分。
- [Mihomo #1167](https://github.com/MetaCubeX/mihomo/issues/1167) 的用户在 Windows 开启 TUN 后报告内置 DNS 查询路径与预期路由不同。验收时分别检查目标连接、上游节点和域名解析使用的出口。
- [ProxyBridge #264](https://github.com/InterceptSuite/ProxyBridge/issues/264) 的用户报告 macOS 上 4.1.0 与另一款 VPN 同时使用时 DNS 超时。多代理共存应单独测试，不能从这一现象推断 Windows 上也普遍存在同一问题。

上述工单查阅时均已关闭。工单状态不说明问题发生频率、根因或当前版本是否受影响。没有一手依据的兼容性评级、特定软件故障率与跨产品内存排名不列入结论。

## 协议依据

[HTTP CONNECT，RFC 9110 §9.3.6](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6) 描述建立隧道的请求和成功响应。[SOCKS5，RFC 1928 §§3–7](https://www.rfc-editor.org/rfc/rfc1928.html) 描述方法协商、地址类型、应答和 UDP 关联。实现只支持其中的子集，详见[引擎矩阵](ENGINES_AND_ROUTING.md)。
