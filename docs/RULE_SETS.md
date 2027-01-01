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

## 生效范围和限制

- 没下载到的数据什么都匹配不到：规则不会因为缺数据而放宽，界面会提示。
- `geoip:` 只在知道目标地址时生效，本程序不会为了匹配规则去解析域名。
- Windows 防火墙（WFP）引擎只能把固定条件交给系统，用到数据集合的规则由它跳过。
- 网页控制台还不能下载数据（能写、能保存这类规则）。
- Clash 导入导出支持 `GEOSITE` 和 `GEOIP,…,no-resolve`；`list:` 规则和 PPX 导出会拒绝。
- 数据不会自动更新。
