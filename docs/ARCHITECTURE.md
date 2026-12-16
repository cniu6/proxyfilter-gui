# 单进程架构与状态管理

[文档索引](INDEX.md) · [开发规范](../CLAUDE.md) · [引擎与分流](ENGINES_AND_ROUTING.md)

## 从入口到转发

```mermaid
flowchart TD
    UI["GPUI 窗口或无窗口入口"] --> Core["UnifiedCore 配置与生命周期"]
    Core --> Store["PersistenceStore 配置与用量账本"]
    Core --> Registry["EngineRegistry 工厂"]
    Registry --> Mixed["Mixed 回环监听"]
    Client["显式配置代理的客户端"] --> Mixed
    Mixed --> PAC["手动 PAC 模式下的本机脚本响应"]
    Mixed --> Policy["规则快照与 LoopGuard"]
    Policy --> Route["直连、指定接口、上游代理或阻断"]
    Route --> Stats["TelemetryStore"]
    Core --> Stats
    Stats --> UI
```

| 工作区成员 | 负责的状态 | 重要入口 |
| --- | --- | --- |
| `proxyfilter-core` | 数据模型、规则、配置、统计 | [规则快照](../crates/proxyfilter-core/src/rules.rs) · [校验](../crates/proxyfilter-core/src/config/validate.rs) · [统计](../crates/proxyfilter-core/src/telemetry.rs) |
| `proxyfilter-engine` | 监听器、会话和平台调用 | [引擎接口](../crates/proxyfilter-engine/src/lib.rs) · [Mixed 生命周期](../crates/proxyfilter-engine/src/mixed/lifecycle.rs) · [TCP](../crates/proxyfilter-engine/src/mixed/tcp.rs) · [UDP](../crates/proxyfilter-engine/src/mixed/udp.rs) |
| `proxyfilter` | 单进程入口、运行时和窗口 | [启动](../crates/proxyfilter/src/main.rs) · [控制器](../crates/proxyfilter/src/core.rs) · [桌面导航](../crates/proxyfilter/src/ui/shell.rs) |

语言偏好保存在设备本地的 `preferences.toml`，与路由配置分离；结构化错误经 [Problem](../crates/proxyfilter/src/problem.rs) 按当前语言渲染，事件码写入 `logs/` 下的有限日志。详见[本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md)。

桌面由 GPUI 管理窗口（共 7 个侧栏页签，已移除独立「网卡出口」与「配置管理」页签，网卡选择保留在规则/节点编辑器，配置与文件管理合并在规则页弹窗）。Tokio 后台运行采样和节点探测，Mixed 独立工作线程管理监听器及会话，使停止时能等待端口释放。`--headless` / `--service` 经 `boot_process` 加载持久化账本并立即启动监听；桌面模式经 `boot_desktop` 启动，**仅按本次会话从 0 累计统计（不跨重启写回/恢复 `usage_ledger.json`）** 且默认不开启监听端口（`auto_start_listener = false`）。`--no-default-features` 构建时不包含 GPUI。

### 纯内存实时日志（10 MiB 环形缓存）与对端缓冲区复用

- [MemoryLogRing](../crates/proxyfilter-core/src/mem_log.rs) 嵌入 `TelemetryStore::mem_logs()`，**上限 10 MiB（达到即自动清空旧缓冲并累计清空次数），绝不写入磁盘**。Mixed TCP/UDP 分流、代理内核/DNS 防环绕过、引擎启停及 UI 错误实时写入该内存环，在「设置 → 实时内存日志」子页签支持关键词即时搜索与按分类筛选。
- 借鉴本地研习仓 `资料/ProxyBridge`（已 `.gitignore` 忽略）之 `g_pidtbl_buf` 策略，[windows_peer.rs](../crates/proxyfilter-engine/src/process/windows_peer.rs) 使用有界可复用全局静态缓存区（`TCP_TABLE_BUF` 与 `PATH_SCRATCH`），消除每次回环 TCP 握手时重复探测和堆分配开销。

## 变更如何生效

1. **启动时**，[命令行](../crates/proxyfilter/src/core/cli.rs)先解析参数。控制器锁定数据目录，加载配置和用量账本，恢复累计量后再尝试监听。目录冲突或不可恢复的存储错误不会创建可编辑的替代配置。端口冲突时桌面可修改设置，无窗口模式报告失败。
2. **准备变更时**，[配置应用](../crates/proxyfilter/src/core/lifecycle.rs)校验配置、引擎和节点引用，构造包含规则、DNS 与防护策略的候选上下文。运行中更换地址先预留新端口，保存失败则释放预留资源。用户主动停止后，编辑不会自行重启监听。
3. **配置保存成功后**，同地址的 Mixed 与手动 PAC 之间可就地替换模式和上下文，不先释放端口。换址则启动新监听再停止旧监听。激活失败时尝试恢复旧监听与磁盘配置，回滚不把被拒绝的候选轮换为备份。恢复失败会报告诊断。异常断电时，磁盘保存与进程内切换仍有时间差。
4. **转发时**，TCP 在接收连接时取快照，规则判定与节点查找使用同一版本。已建立的隧道不会因同端口规则更新而自动改道。UDP 在收到后续有效报文时检查上下文和策略版本，失效后丢弃旧目标缓存并重新选择。换址和停止会终止旧监听上的会话。
5. **退出时**，关闭新命令入口，等已受理的事务结束，再停止转发、取消探测和采样、结算用量并保存账本，最后释放数据目录锁。[最后一次写入](../crates/proxyfilter/src/core/usage.rs)失败时，核心可在仍持有目录锁时重试。桌面退出回调记录错误，事件循环返回后再次执行关闭流程。没有交互式重试窗口。强制退出或写入持续失败可能丢失尚未保存的用量。

[节点探测](../crates/proxyfilter/src/core/probes.rs)是用户触发的 DNS 与 TCP 建连检测，使用节点配置的接口。它不进行代理协议握手、UDP 验证或测速下载。运行时观测不随配置导出，节点端点或绑定改变后需要重测。

## 后台命令与版本

[运行时](../crates/proxyfilter/src/core.rs)在进程内维护两种版本。`config_snapshot()` 在同一读锁下取得配置副本与配置版本，草稿需保留当时的版本。配置版本从 1 开始，每次成功发布配置或切换模式递增一次，启停、探测、失败与回滚不递增。探测仍可能更新规则快照的版本。同步 `apply_config` 返回规则版本，不能把它当作下次提交的配置版本。

[命令入口](../crates/proxyfilter/src/core/commands.rs)接收 `Apply`、`Switch`、`Start` 和 `Stop`。同步调用与后台调用共用一个执行名额。`try_submit` 不等待会话、配置、监听或磁盘工作。忙碌或正在关闭时拒绝新提交。受理后在 Tokio 阻塞线程执行，进入事务锁后先检查预期配置版本，过期不写盘、不启停。等待返回的任务才能得到实际结果或错误。丢弃结果不会取消已受理的操作。

`command_state()` 可读取命令进度，不需要读取配置或监听锁。它不能替代实际监听状态。[监听页](../crates/proxyfilter/src/ui/views/engines/commands.rs)把启停、切换 Mixed 或手动 PAC、确认换址交给后台。检查地址时仍在前台复制和校验候选配置，不预占端口。停止、启用 PAC、换址须二次确认。换址确认绑定[输入框](../crates/proxyfilter/src/ui/fields.rs)、修改次数和含空格的原文，输入法合成期间不能沿用确认。

[窗口状态](../crates/proxyfilter/src/ui/gate.rs)同时检查核心进度和本窗口尚未收到结果的请求。点击监听或[复制 PAC](../crates/proxyfilter/src/ui/views/pac.rs)前核对页面、操作代次和配置版本。后台完成不等于窗口已更新。回填核对请求号与实际版本，切页后不覆盖当前提示，关闭时不更新窗口。切换成功导致配置版本改变时，旧试算与导入预览失效。

**并非所有页面都在后台保存。** 规则、节点、导入应用和防护更改仍经[同步入口](../crates/proxyfilter/src/ui/mod.rs)。拒绝忙时提交不等于已保护全部旧按钮回调。提交前读取和校验、探测入口、接口枚举、导入导出和剪贴板操作要逐项复核。

**关闭等待没有固定上限。** [关闭流程](../crates/proxyfilter/src/core/lifecycle.rs)进入 `Closing` 后，先在不持有会话锁的情况下等待已受理的排队或执行中命令。命令、解析等任务共享最多 16 个阻塞线程。探测超时不一定中止原生 DNS 解析，长期占满线程池可能拖延命令和退出。不会因超时丢弃已受理事务。最后一次账本写入失败时保留目录锁和关闭状态，可再次调用 `shutdown()`。

## 配置与备份

[默认数据目录](../crates/proxyfilter/src/core/cli.rs)在 Windows 取 `%LOCALAPPDATA%\ProxyFilterGUI`（未设置时退回 `HOME` 或当前目录）；Linux 遵守 XDG Base Directory，优先 `$XDG_DATA_HOME/proxyfiltergui`，否则 `~/.local/share/proxyfiltergui`，并从旧的 `~/ProxyFilterGUI` 与拼写错误目录非破坏迁移。`--data-dir` 直接指定目录。每个目录仅允许一个活动实例。

- `config.toml`（最多 8 MiB）保存运行设置，`usage_ledger.json`（最多 32 MiB）保存累计用量。两者均可能包含敏感元数据，如进程路径、节点标识和地址。使用个人可控目录，避免公开分享。
- [原生格式](../crates/proxyfilter-core/src/config/native.rs)当前 `schema_version` 为 **4**（含逻辑代理组 `proxy_groups` 与前向保留映射 `extensions`，向下兼容并可在内存中从 v3 及以下非破坏迁移）。未标版本和兼容旧版在内存中迁移，旧文件保留至显式保存。未来版本、未知字段、非法规则与不支持的凭据不会因存在备份而自动降级。
- [持久化](../crates/proxyfilter-core/src/config/storage.rs)通过同目录临时文件替换，正常保存前把可用原件备份为同名 `.bak`。主文件缺失或语法损坏时尝试读取有效备份并提示。只有主文件和备份均不存在时才用初始值。恢复前先保留原件，以便复核。
- [从备份启动](../crates/proxyfilter/src/core.rs)会撤销手动 PAC 授权，必须重新确认才能启用 URL。有效的 Mixed 备份仍会尝试启动监听。旧备份可能采用直连作为未匹配动作，或重新打开直连明细。看到恢复提示后，请先暂停客户端接入并核对监听、规则、默认动作和隐私设置。

## 配置交换

[导入导出](../crates/proxyfilter-core/src/exchange.rs)限制为 8 MiB。原生 TOML / JSON 替换完整配置，不包含用量账本。PPX 和 Clash YAML 只交换节点、按顺序排列的规则与默认动作。界面用当前配置作为外部路由的导入基准，保留本机监听、引擎、手动 PAC 许可、防护、自启动和网卡偏好。若原生导入会启用 PAC，须在预览时核对并确认。现有节点和规则会被整体替换。交换后应重新检查应用、域名和默认动作。

[配置校验](../crates/proxyfilter-core/src/config/validate.rs)拒绝节点用户名、密码以及含登录分隔符、查询参数或片段标记的 DNS 地址。它无法识别自由文本里所有敏感内容。分享前还应检查节点名称、进程路径、地址以及 DNS URL 路径中可能包含的私有标识。

| 路由格式 | 支持的范围 | 不可等价表示的例子 |
| --- | --- | --- |
| [Proxifier PPX](../crates/proxyfilter-core/src/exchange/ppx.rs) | v102 的 `ProxyList` 和 `RuleList` 子集支持 SOCKS5 或 `HTTPS`（此处指 HTTP CONNECT）。最后一条规则必须启用且无筛选条件 | 代理链、认证、UDP 节点、IP 段的连字符写法、混合域名与 IP 的同一目标列表、规则级出口网卡、TCP/UDP 分设动作、任一匹配与扩展地址写法（命中即整体拒绝导出） |
| [Clash / Mihomo YAML](../crates/proxyfilter-core/src/exchange/clash.rs) | 本机 `rule` 模式支持无认证 `http` / `socks5` 节点。每条选一种条件，包括进程名、域名、后缀、关键词、带 `no-resolve` 的 IPv4/IPv6 CIDR、目标端口或 TCP/UDP。以 `MATCH` 结束 | 监听与 TUN 设置、策略组、未知引用、禁用规则、多个字段同时要求匹配的复合条件、规则级出口网卡、TCP/UDP 分设动作、任一匹配与扩展地址写法（命中即整体拒绝导出） |

自适应分组和指定接口等无法保真的动作请使用原生格式。转换成功只说明通过本项目的解析与校验，不能替代在目标客户端的导入和路由实测。

### 配置档案

[档案库](../crates/proxyfilter-core/src/profiles.rs)把路由子集（代理节点、逻辑代理组 `proxy_groups`、有序规则、默认动作、描述 `description`、标签 `tags` 与扩展 `extensions`）统一标准化为 `<数据目录>/profiles/<id>.toml` 快照：上限 64 个、单文件 8 MiB、`profile_version` 当前为 **2**（兼容读取 v1）、名称 1–48 字符且大小写不敏感唯一。独立「配置管理」侧栏页签已移除，所有档案增删改查、原生 `.toml` 实时文本编辑（含校验与行列诊断）、剪贴板与 OS 文件对话框导入（外部 `.json`/`.yaml`/`.ppx` 自动转换并规范化为 TOML）均在「分流规则」页右上角 **配置与文件** 弹窗完成（`views/profiles/modal.rs`）。档案不含 `active_profile` 与本机设置；损坏、版本过新或含未支持字段的文件保留在列表中可删除。切换档案在单次提交中先同步当前档案文件、必要时自动创建「切换前备份」，失败保持原运行配置；活动档案的每次成功提交都会把最新路由写穿其文件。界面行为、限制与验收见[规则页与配置档案](RULES_PAGE.md)。

## 统计口径与资源上限

- [连接计量](../crates/proxyfilter-core/src/telemetry/flow.rs)按成功写出的 TCP 隧道字节及 UDP 有效载荷记账，并分别统计实时活跃 **TCP / UDP 连接数**（`active_tcp_connections` / `active_udp_connections`）与可视化路径摘要 `RouteFlowSummary`（用于总览底部的**可视化分流拓扑**：`应用 -> 规则/防护 -> 节点/代理组/网卡/直连 -> 互联网`）。应用、节点、出口是同一份流量的不同维度，不能相加。桌面 GUI 模式仅统计本次启动期数据，无窗口/服务模式保留 `usage_ledger.json` 读写。
- [采样](../crates/proxyfilter/src/core/usage.rs)每秒一次，按实际间隔计算速率。保留最多 60 个采样点，活动明细与终态事件各限 2,048 条。活动、结束、阻止和错误分别统计。界面读取的快照最多 2,048 条，优先显示活动连接。
- [累计量](../crates/proxyfilter-core/src/telemetry/ledger.rs)约每 30 秒及正常退出时检查，有变化才写入。启动失败或空闲时不应覆盖现有账本和备份。应用优先按完整路径归类，旧的仅文件名记录单列。应用及节点各最多 512 个统计键。总数超限或标识长度超过 768 字节时归并到“其他”。旧账本中无法区分直连与代理的历史差额计入未分类，不回放为实时速率。关闭直连明细只影响之后的新流量，既有记录、账本和备份中的路径不会自动删除。
- Mixed 同时管理的客户端任务最多 256 个。UDP 关联最多 64 个，每个最多缓存 16 个目标。UDP 默认空闲时间 180 秒，仅成功发出的客户端报文刷新空闲计时。容量、超时与[循环检测窗口](ADVANCED_PROTECTION.md)分别限制资源消耗。
