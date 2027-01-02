# GeoSite、GeoIP 和订阅列表

规则的目标里除了域名和地址，还可以写“数据集合”：

| 写法 | 含义 |
| --- | --- |
| `geosite:cn`、`geosite:google@ads` | v2fly 域名清单里的一个分类，`@` 后面按标签筛选 |
| `geoip:cn`、`geoip:private` | 一个国家或分类的地址段 |
| `list:名称` | 你订阅的列表，域名和地址都算 |

## 下载

数据不随程序分发，只在你要求时下载：

- 界面：设置 → 规则数据。
- 命令行：`proxyfilter rule-data update [--proxy http://HOST:PORT]`。

GeoSite 来自 [v2fly/domain-list-community](https://github.com/v2fly/domain-list-community)（MIT），GeoIP 来自 [v2fly/geoip](https://github.com/v2fly/geoip)（CC-BY-SA-4.0，含 DB-IP 的 CC-BY-4.0 数据）。两者都核对发布方给出的 SHA-256，不符就不保留。下载的文件在数据目录的 `rule-sets/` 里。

订阅列表支持 Clash 规则集（`payload:` 写法）和一行一条的文本：`DOMAIN`、`DOMAIN-SUFFIX`、`DOMAIN-KEYWORD`、`DOMAIN-REGEX`、`IP-CIDR(6)`、`+.example.com`、裸域名、裸地址段。其他类型（进程名、端口等）会跳过并告诉你跳过了几行。地址必须是 `https://`。

## 只有域名时怎么查地址

FakeIP 和发到本机代理端口的连接只带域名。这时如果某条用到地址数据的规则可能改变结果，本程序先查一次地址再匹配：

- 问内置 DNS 或全局 DNS 里设置的服务器；两者都没开时问系统 DNS。
- FakeIP 模式在回答 DNS 请求时就查好；代理端口在匹配前查。最多等 2 秒，查不到就按没匹配处理，30 秒内不再重试。
- 查到的地址按域名记住 1 小时，最多 4096 个；改 DNS 设置或重启引擎会清空。匹配结果和选中的节点不缓存，改规则、更新数据、切换节点立即生效。
- 开着地区规则时，被查过的域名会让回答的 DNS 看到（没开内置和全局 DNS 时就是系统 DNS，通常是路由器或运营商），包括之后走代理的那些。不想这样就打开内置 DNS 或全局 DNS 并用 DoH 上游，或不用 `geoip:`。

## 性能

用 2027 年 1 月下载的官方数据在 Linux x86-64 上实测（release 编译）：一条新连接过五条数据规则约 0.4 到 1 微秒，`geoip:cn` 查一个地址约 0.06 微秒；首次读入这五条规则的数据约 0.1 秒、内存约增加 11 MB。匹配只在建立连接时做一次，之后的数据包不再匹配。

## 生效范围和限制

- 没下载到的数据什么都匹配不到：规则不会因为缺数据而放宽，界面会提示。
- `geoip:`（和订阅列表里的地址段）要知道目标地址。连接只带域名时的处理见下一节；手写的 CIDR 仍只匹配连接自带的地址。
- Windows 防火墙（WFP）引擎只能把固定条件交给系统，用到数据集合的规则由它跳过。
- 网页控制台还不能下载数据（能写、能保存这类规则）。
- Clash 导入导出支持 `GEOSITE` 和 `GEOIP,…,no-resolve`；`list:` 规则和 PPX 导出会拒绝。
- 数据不会自动更新。
