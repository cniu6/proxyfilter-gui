# 第二阶段执行计划

[文档索引](INDEX.md) · [需求编号](REQUIREMENTS.md) · [唯一待办清单](ROADMAP_AND_ISSUES.md) · [验证方法与实测](TESTING.md)

**先改最常见的操作，再处理可能卡住界面的保存与导入。** 第一批集中在导航、状态和总览。第二批先让连接记录回答“谁、去哪里、走哪条规则”，再让用户编辑规则、节点时仍能参照列表。节点探测可能影响是否回退直连，相关修正独立提交和审核。新增系统接管能力另行立项。

本页说明顺序、分工和通过条件。完成状态只在[待办清单](ROADMAP_AND_ISSUES.md)勾选，实测数字只在[验证记录](TESTING.md)维护。下表记录第二阶段开始时的基线。实际合入和未验项见[当前进度](ROADMAP_AND_ISSUES.md)，任务名称不表示已实现或已授权。

## 一、现在能用到哪一步

| 证据 | 结论 | 不能据此推断 |
| --- | --- | --- |
| 历史验收 `8bb9fda` | Windows 本机桌面、无窗口、全特性引擎测试及 Release 已通过。回环转发、账本、迁移、端口回滚和 PAC 有实测 | 公网兼容性、实际双网卡出口、远程工作流或其他平台运行 |
| 本轮起点 `2951a14` | 与前者仅四份文档不同。已核对干净的主工作区、锁定依赖缓存、离线 `cargo metadata --locked --no-deps` 和原 Release 的 SHA-256 | 当前没有已证实的编译阻塞。尚未重编和重跑全套，不能把旧结果记给新提交 |
| 本轮新增，2026-12-13 | 审阅八页源码及旧版总览、规则窗口图。用同一旧版 Release 新测空配置热切页 40 次和工作集，方法见[测试记录](TESTING.md) | 只有两页切换的观测。编辑、导入、重载、非空负载和改版效果均需另测 |

新配置是 **Mixed + 空节点和规则 + 未匹配直连**。仅主动接入回环端口的客户端受管。未取得进程或目标 IP 时，依赖该信息的规则可能不命中，之后按其他规则或默认动作处理。已选代理但握手失败会报错。自适应组允许直连须单独授权，这三种情况在 UI 和测试中都要分开。

| 需求与状态 | 已有路径与可复核入口 | 缺口、风险和下一步 |
| --- | --- | --- |
| R1 启停，已实现基础路径 | [配置事务](../crates/proxyfiter/src/core/lifecycle.rs)校验候选、预留端口、落盘、切换，失败尝试恢复。[回滚用例](../crates/proxyfiter/src/core/tests/rollback.rs) | 编辑应保留主动停机状态。旧监听恢复或磁盘回滚失败要提示。先测慢存储、并发提交和退出竞争 |
| R2 规则，部分实现 | [快照与预览](../crates/proxyfiter-core/src/rules.rs)、[条件](../crates/proxyfiter-core/src/rules/filters.rs)、[用例](../crates/proxyfiter-core/src/rules/tests.rs)。稳定按优先级匹配，预览不加命中 | 代理域名不为 CIDR 额外本地解析，普通 UDP 443 不自动识别成 QUIC。自适应候选另见下文 |
| R3 转发，部分实现 | [Mixed](../crates/proxyfiter-engine/src/mixed.rs)支持 HTTP CONNECT、SOCKS5 TCP 及 UDP ASSOCIATE。见 [TCP](../crates/proxyfiter-engine/tests/mixed_tcp.rs)、[UDP](../crates/proxyfiter-engine/tests/udp_associate.rs) 回环测试 | 上游限无认证 HTTP CONNECT 或 SOCKS5，UDP 只走可用的 SOCKS5 上游或直连。普通 HTTP 转发、代理认证和到代理的 TLS 未实现 |
| R4 解析与防环，部分实现 | [防环](../crates/proxyfiter-engine/src/loop_guard.rs)和[用例](../crates/proxyfiter-engine/src/loop_guard/tests.rs)覆盖自连、目标频率、可见明文 TCP/UDP 53 重复问题。[UDP 策略](../crates/proxyfiter-engine/src/mixed/udp/policy.rs)叠加 443 限制 | 共享阈值可能误报或漏报。看不到 DoH、DoT 或上游内部解析。[地址池](../crates/proxyfiter-core/src/dns.rs)不提供 DNS 应答。需可控解析器和真实客户端 |
| R5 应用与网卡，部分实现，实机验证受限 | Windows [进程查询](../crates/proxyfiter-engine/src/process/windows_peer.rs)尽力识别直接相连的进程。[接口绑定](../crates/proxyfiter-engine/src/nic/windows_nic.rs)只作用于本进程新建套接字。[用例](../crates/proxyfiter-engine/src/nic/tests.rs) | 真实源地址需双网卡对端核对。退出时中继随进程停止。绑定动作不等于独立 `DirectNic` 引擎 |
| R6 统计，已有上限和恢复路径 | [统计](../crates/proxyfiter-core/src/telemetry.rs)、[边界测试](../crates/proxyfiter-core/src/telemetry/tests/limits.rs)、[账本](../crates/proxyfiter/src/core/usage.rs)。保留 60 个采样点，活动明细和结束事件各限 2,048 条，应用和节点各限 512 项含“其他” | 窗口每秒取 `snapshot(64)`。有变化时约每 30 秒写账本，退出再结算。关闭直连明细仍计路线总量。清历史和清累计仅有内存接口，需长跑、异常退出差额和隐私复核 |
| R7 配置，部分实现 | [原生存储](../crates/proxyfiter-core/src/config/storage.rs)及[测试](../crates/proxyfiter-core/src/config/tests.rs)、[交换测试](../crates/proxyfiter-core/src/exchange/tests.rs)。TOML、JSON 完整替换，PPX、Clash YAML 仅路由子集 | 加密配置和凭据存储未实现。真实第三方版本与剪贴板互操作待验。先把保护、隐私和回退变化列入确认摘要。原生导出无法保证任意自由文本已脱敏，分享前复查 DNS URL 路径、节点名称和进程路径 |
| R8 桌面，已有八页 | [窗口状态](../crates/proxyfiter/src/ui/mod.rs)、[入口](../crates/proxyfiter/src/main.rs)和[组件](../crates/proxyfiter/src/ui/components.rs)。已有草稿、校验、确认、主题和分页 | 关最后一窗即退出。没有托盘驻留、后台重开。优先信息层级、上下文与窄窗，键盘、高 DPI、多屏待测 |
| R9 性能，有离线证据 | [规则基准](../crates/proxyfiter-core/examples/rule_bench.rs)分测改动作、端口重建、查询。旧版另有启动、切页和回环握手记录 | 离线测量排除存储、窗口和网络。尚缺提交到实际生效耗时与长时间负载后的资源趋势 |
| R10 构建，本机可验，远程待授权 | [工作流](../.github/workflows/ci.yml)仅手动 `test` 或 `build`。只有后者在检查通过后打包 Windows 单文件 | 需同一候选版本远程运行两种模式、下载并验收。无自动发布，当前不推送、不分派工作流 |
| R11 PAC，手动接入已实现 | [端点](../crates/proxyfiter-engine/src/mixed/pac.rs)、[撤销测试](../crates/proxyfiter-engine/tests/mixed_tcp/manual_pac.rs)、[恢复测试](../crates/proxyfiter/src/core/tests/pac.rs)。Mixed 可复制脚本，明确授权后同端口提供 URL | 不改系统代理。客户端采用、缓存、换端口和撤销后的实际行为需逐版本验证 |

### 需要单独复核的风险

1. **节点探测能影响真实路由。** [手动探测](../crates/proxyfiter/src/core/probes.rs)限 8 个并发，每次最多 3 秒，只量到 TCP 建连，包含解析和接口绑定。结果在进程内没有过期机制。[候选选择](../crates/proxyfiter-core/src/rules/policy.rs)按 UDP 能力位过滤 UDP/QUIC，但 TCP 不核对 Mixed 实际支持的协议。基线曾把第一次 TCP 失败、下一地址被本地策略拒绝的组合误计为已测，可能触发已显式授权的直连回退。[探测回归](../crates/proxyfiter/src/core/tests/probes.rs)已区分本地拒绝与单纯 TCP 拒绝。协议适配和观测有效期仍须分别审查。
2. **保存有同步等待路径，尚无卡顿时长。** [桌面回调](../crates/proxyfiter/src/ui/mod.rs)同步进入运行时，会等会话锁、规则编译、端口准备、[备份与文件同步](../crates/proxyfiter-core/src/config/storage.rs)，必要时还要启停监听。[配置页](../crates/proxyfiter/src/ui/views/profiles.rs)导入导出与[接口读取](../crates/proxyfiter/src/ui/controls.rs)也在前台。先用受控慢写与大规则集分段计时，再分别迁移，保留同一套校验、授权和失败恢复。[进程枚举](../crates/proxyfiter/src/ui/views/rules/processes.rs)已经在后台，需要防止旧请求乱序回填或切页后覆盖新提示。
3. **恢复的设置可能比最近一次更宽松。** [配置备份](ARCHITECTURE.md)恢复后 PAC 需重新授权，Mixed 则可能按较旧的直连默认动作和明细偏好启动。配置验证者用损坏的主件与较宽的有效备份检查启动提示、实际监听和磁盘原件，再测最后一次账本写失败后的重试。运行时维护者据此评审是否应等待确认。关闭直连明细不会清除旧账本与备份。测试时核对首次启用、关闭后新连接和重启后的旧记录。

## 二、桌面改版设计与验收

保留[锁定的 GPUI 依赖](../Cargo.toml)。已有 Rust 单进程状态、输入实体、主题、分页、图表和可运行的 Windows 包。当前问题集中在布局和反馈，换框架会引入输入、打包和生命周期回归。先复用[现有组件与规范](UI_DESIGN_SYSTEM.md)。本机 `gpui-kit 0.8.1` 有 `Theme::change` 和 `Theme::update`、带 `accessibility_label` 的 `Button`、`Form` 与 `Field`、`Table` 与 `DataTable`。优先组合可聚焦按钮和页内双栏，复用 `InputState`，暂不引入会改变草稿与滚动管理的侧面板。本轮依据本地源码和旧版窗口图，受限的官网页面未访问，未进行官网样式比对。

**视觉目标是紧凑的桌面工作台。** 浅深主题共用灰蓝底色、分层表面与一个主强调色。页签选中、筛选和主要按钮须靠形状或文字区分，错误保留文字。尺寸、字号层级、间距和圆角集中到[尺寸与主题入口](../crates/proxyfiter/src/ui/tokens.rs)。页头持续显示监听状态、模式、地址、“仅代理接入流量”和真实未匹配动作，窄窗允许换行。按监控、分流、系统分组导航。沿用每秒一次的采样，只构建当前页与有限行，避免重复大卡片、重动画和假数据。

具体配色、紧凑布局和可复用控件见[桌面规范](UI_DESIGN_SYSTEM.md)。新页面建议按 4、8、12、16、20、24 逻辑像素组合间距，主要指标可用 24 逻辑像素。最终以两种尺寸的截图和实际操作为准。

下表是设计判断与验收目标。旧截图直接覆盖总览和规则，其余页以代码审阅为主。没有运行证据的项目不记为已复现故障。

| 页面 | 基线观察 | 改动与通过条件 |
| --- | --- | --- |
| [流量总览](../crates/proxyfiter/src/ui/views/overview.rs) | 空闲图和累计卡占高，空排行缺少说明 | 速率与累计量分组，缩减空闲占位。已停止、没有流量、关闭明细与真实零值可区分。排行与连接页统一显示未识别进程，首屏能找到监听和未匹配动作 |
| [连接记录](../crates/proxyfiter/src/ui/views/connections.rs) | 多行记录和日志逐条堆叠，长字段难核对 | 表头对齐应用、目标、策略和结果，按需查看详情。长文本可查看已记录内容，窄窗能区分状态和已有策略说明，缺失的错误原因不猜测 |
| [分流规则](../crates/proxyfiter/src/ui/views/rules.rs) | 编辑替换列表，条件和动作挤在同一表单 | 宽窗并排参照，窄窗有明确返回。分组条件和动作，保存、取消、试算容易找到。错误贴近输入，返回保留筛选、页码和未放弃的草稿。切页清理敏感进程缓存，丢弃过时结果 |
| [代理节点](../crates/proxyfiter/src/ui/views/proxies.rs) | 编辑时看不到其他节点，探测易误作代理可用 | 沿用规则编辑布局。区分未测、检测中、TCP 可达、本地拒绝和失败，不声称已验证上游协议或 UDP。引用中的节点删除失败要有修复提示 |
| [网卡出口](../crates/proxyfiter/src/ui/views/nic_binding.rs) | 未加载、无接口和读取失败需要区分 | 只在用户请求时读取。说明绑定范围，失效接口提示重选。切页不保留接口名称和地址展示 |
| [监听引擎](../crates/proxyfiter/src/ui/views/engines.rs) | 可运行模式与预留入口同权，确认离操作较远 | 分列当前监听、可用模式、预留能力。PAC 授权紧邻触发点，取消不切换，切回 Mixed 后不能复制有效 URL |
| [高级防护](../crates/proxyfiter/src/ui/views/protection.rs) | 多组说明同等突出，容易混淆已生效与偏好 | 按生效、仅保存、预留分组。明确可见 DNS 范围和 UDP 策略取交集，不能把预留 `dns_hijack` 画成系统 DNS 已接管 |
| [配置管理](../crates/proxyfiter/src/ui/views/profiles.rs) | 全量替换和路由导入影响不同，摘要缺少前后差异 | 格式旁标明范围，PAC 单独分区。预览显示未匹配动作、直连明细、防护和回退变化，不展示进程路径或节点地址。取消、切换格式、重读失败或切页不能使用旧候选 |

### 交付记录与下一批条件

| 批次 | 本地交付和核对结果 | 验收边界 |
| --- | --- | --- |
| B1a，至 `7017111` | 双主题、三组八页、作用范围和未命中动作已接入。修复危险按钮配色和跨页滚动串位。总览与监听分别保留位置，同页刷新保持草稿，取消 PAC 确认不改变监听 | Windows 调试版，96 DPI。Tab 有可见焦点，滚轮可用。焦点在按钮时定向 PageDown 未滚动，实体键盘及高 DPI 待测 |
| B1b，`72df68a` → `d82834c` | 实时指标、趋势与累计流量分组。两尺寸双主题通过真实回环和落盘核对，断开后活动数与速率归零。历史未分类、直连明细关闭、同名汇总与未识别进程均复核 | [分批验证](TESTING.md)记录具体负载和样本。只验调试版，不代表 Release 性能或其他页面均已改版 |
| B2a，`4d356f7` → `81a2bac` → `f2db264` | 连接表、按记录 ID 展开详情和按需日志已合入。修正直接网卡动作携带接口标识的问题，补空标识、长标识、代理绑定与相似规则名反例。代码检查和[显示测试](../crates/proxyfiter/src/ui/views/connections/tests.rs)通过 | **窗口待验。** 仅修改连接视图。双主题、宽窄布局、真实回环、隐私和换页后选中状态通过前，保留 B1 为实窗基线 |

**B1b 后续回归。** 空态先提示确认监听已启动，再通过 HTTP CONNECT 或 SOCKS5 接入。检查未授权 PAC、停机与端口冲突。[用量汇总](../crates/proxyfiter-core/src/telemetry/usage.rs)会把超长或超量标识归入 `<其他>`。[排行](../crates/proxyfiter/src/ui/views/overview/usage.rs)须优先识别合并统计，不能查找同名节点。保留同名未用节点和 769 字节实际节点 ID 的回归场景，核对总量及原有账本格式。

**B2a 连接记录通过以下检查后才开始规则编辑改版。**

1. 仅改[连接页](../crates/proxyfiter/src/ui/views/connections.rs)与必要的公共列表控件。每秒刷新，沿用活动优先、最多 64 条的当前快照，日志按需取筛选后前 30 条。保留 UTC、单行与 IPv6 方括号。表格与文本日志互斥。Mixed 只产生 TCP 和 UDP，不能从 UDP 443 推断 QUIC。不增加文件或网络读写，不改规则、用量或转发。
2. 对齐应用、目标、协议、动作、结果、流量与时长。窄窗能查看已记录的长字段。按[记录模型](../crates/proxyfiter-core/src/model.rs)区分持续时间与建连耗时。`rule_name` 可含策略说明，普通失败没有专用原因字段，缺失时明确提示，不把规则名当错误原因。未识别进程、无记录、筛选无匹配、明细关闭分别提示。
3. 展开活动记录 A，再插入记录 B，详情仍须指向 A。A 离开快照后又以终态出现时保持收起。切页或筛选也应收起。表格、详情和[日志](../crates/proxyfiter/src/ui/views/connections/display.rs)不展示进程路径、来源地址或指定网卡动作中的接口 ID。保留真实代理动作和规则原文，核对已知同名进程、空名与占位名称。汇总包含匿名流量，不能据此还原记录。
4. 先提交显示、筛选和隐私用例，独立复核后由集成维护者编译并运行应用测试、格式和严格 Clippy。用同一调试版本检查 1200×780、760×540 两种尺寸各自的深浅主题，保留仅测试窗口的空态与真实回环截图。核对筛选、详情、跨页滚动及 B1 总览不回退。失败先修复该页。

## 三、按依赖交付

桌面按 B0 确认基线 → B1 公共布局与总览 → B2a 连接记录 → B2 后续编辑器 → B3 设置和确认 → B4 事务接入 → B5 综合复验推进。运行时已独立修正多地址探测。B2a 期间只准备 B4 接口、退出语义和竞争测试方案，后端实现待确认。候选兼容与有效期策略另审。平台只读审计可并行，不阻塞本地桌面。小、中、大只表示相对工作量。

| 任务、规模、当前主责 | 文件范围与输入 | 可交付提交或记录 | 验收证据 | 受阻时处理 |
| --- | --- | --- | --- | --- |
| B0 基线，小，集成与文档 | 主工作区、`docs/`、README，输入为干净基线、原包和源码审计 | 执行计划与索引提交，校验值记录 | 引用能定位，结论标注版本、未验项 | 旧包不一致则不比较，重建同版再采样 |
| B1a 公共布局，中，桌面 | `ui/` 下 `tokens`、`palette`、`components`、`shell`、`mod`。依赖现有主题和真实状态 | 主题与导航提交，按钮三态测试 | 编译，宽窄浅深窗口图，默认动作切换后展示一致 | 新组件不兼容就先组合已有控件，不迁库 |
| B1b 总览，中，桌面 | `ui/views/overview` 与共享指标，依赖 B1a 验收和真实统计快照 | 指标、趋势与排行改版，空态和合并统计回归 | 无样本、单样本、空闲与真实曲线可区分，按上节复核 `<其他>` 与监听提示 | 无实流时使用测试样例，不向正式界面写假值 |
| B2a 连接记录，中，桌面，配置验证复核 | `ui/views/connections` 与必要列表组件，依赖 B1 与现有快照 | 连接列表、详情和按需日志独立提交 | 上节四项检查，双主题空态和真实回环证据 | 宽度不足使用详情，不扩大采样，不与规则改版一起合入 |
| B2 后续编辑器，大，桌面 | [视图目录](../crates/proxyfiter/src/ui/views/)、草稿与控件，依赖 B2a 验收 | 规则与节点编辑分别提交 | 输入错误、保存失败、取消、长文本、分页筛选和焦点返回可复验 | 窄屏改为单栏返回，保留草稿，不强塞双栏 |
| B3 设置与导入，中，桌面，配置验证复核 | `ui/views/` 中网卡、引擎、防护、配置和 PAC，依赖 B1 与现有候选模型 | 设置分组与导入摘要分别提交，附纯函数样例测试 | 默认动作、保护、隐私、PAC 前后差异正确。确认只应用预览对象，失败不覆盖，无敏感摘要 | 没有隔离剪贴板就只测样例，不宣称互操作 |
| 并行探测，中，运行时，规则维护者复核 | `core/probes.rs` 与测试，策略变更须先确定[规则层](../crates/proxyfiter-core/src/rules/policy.rs)维护者和回退约定 | 多地址回归与修正独立提交。协议兼容和有效期另审 | 注入候选与回环，覆盖首个连接失败后本地拒绝、仅不支持项、过期、未知、显式授权。未知或不适用不能单独成为直连依据 | 策略未审定先交复现，保留风险，界面不自行改规则 |
| B4 后台提交，大，运行时先行，桌面接入 | [运行时](../crates/proxyfiter/src/core/)、[退出](../crates/proxyfiter/src/main.rs)、`ui/mod.rs` 及调用点。先定提交版本、错误和退出约定 | 事务接口与竞争测试先交，再交窗口接入。导入导出与网卡枚举分开迁移 | 受控慢写期间窗口能交互。重复点击、过期提交、写失败、端口冲突、退出竞争均有断言，评估关窗前保留或放弃草稿 | 未证明安全退出或回滚就保留同步接口，交计时证据 |
| 平台审计，中，平台 | [注册表](../crates/proxyfiter-engine/src/registry.rs)、[平台状态](../crates/proxyfiter-engine/src/platform.rs)，依赖目标设备与权限清单 | 只读能力与恢复方案，文档维护者记录，不安装组件 | 逐项说明权限、失败行为、回退与独立实机用例 | 没有授权和设备就维持不可用，保留待验项 |
| B5 综合复验，中，集成、桌面验证、配置验证、文档 | 同一候选提交和 Release，输入为各批变更与自测结果 | 集成提交、隔离截图、命令结果与文档更新 | 逐项通过下节检查。复验人独立核对默认值、失败路径和隐私 | 定位最后通过的提交，拆出失败项重新验证，未过不打包交付 |

B4 拟通过 `try_submit(AppCommand, expected_config_revision)` 提交配置、切换模式、启动或停止监听。大配置使用 `Apply(Box<AppConfig>)`，一次只接受一个在途事务。复用现有 Tokio 阻塞任务运行原事务，配置版本与探测导致的规则版本分开。窗口展示处理中，使用上次快照，避免渲染时再次等待引擎状态锁。完成后仅更新仍存在且对应同一草稿的界面。失败保留输入，退出等待已接收的事务完成。上述是前后端约定，合入和复验前不作为现有 API 使用。

## 四、平台评估顺序

P0 当前仅有 [Mixed 和手动 PAC](ENGINES_AND_ROUTING.md) 共用的回环路径可运行。`DirectNic` 规则只为 Mixed 的出站套接字选择网卡。其余六种注册项的[预留实现](../crates/proxyfiter-engine/src/registry/reserved.rs)会拒绝启动。打开[构建特性](../crates/proxyfiter-engine/Cargo.toml) `engine-tun` 或 `engine-windivert` 不会启用驱动。以下是技术建议，尚未批准系统变更。

| 顺序与主责 | 前置条件和可交付物 | 验收与替代方案 |
| --- | --- | --- |
| P0 复核现有出口，平台与引擎 | Windows 双网卡与受控回显对端。验证 [TCP](../crates/proxyfiter-engine/src/mixed/dial.rs) 和 [UDP](../crates/proxyfiter-engine/src/mixed/udp/outbound/connect.rs) 的直连、上游及失效接口，报告源地址 | [指定网卡](../crates/proxyfiter-engine/src/nic.rs)仅绑定本进程套接字。没有实机只记录绑定测试。若目标是退出不断链，[独立路径](../crates/proxyfiter-engine/src/direct_nic.rs)须证明不依赖中继，另测正常退出、异常退出与断网 |
| P1 仅评审 Windows 按应用控制，平台 | 先评审 [WFP 过滤](../crates/proxyfiter-engine/src/wfp.rs)的应用归属、放行与阻止边界。列明隔离 Windows 11 设备、用户授权、服务、签名、冲突和回滚条件。此阶段只交评审材料 | 核对误拦截、启动失败、重启、卸载和策略还原。过滤本身不能让流量经过代理。透明重定向须另审驱动签名、兼容和恢复。未获批准继续显式接入 |
| P2 其他透明方案，网络后端 | [TUN](../crates/proxyfiter-engine/src/tun.rs)需明确虚拟网卡、签名、IPv4/IPv6、路由、UDP、DNS 与 FakeIP 责任。[WinDivert](../crates/proxyfiter-engine/src/windivert_engine.rs)独立评估来源、权限、签名和冲突 | 在独立测试机记录休眠、恢复、异常退出和卸载前后的系统差异。未通过前维持预留。[WinsockHook](../crates/proxyfiter-engine/src/hook.rs)不作为默认路线，不承诺所有应用兼容 |
| 桌面驻留与系统设置，平台与运行时 | [平台接口](../crates/proxyfiter-engine/src/platform.rs)在 Windows 只读检查当前用户启动项与提升状态。托盘先设计重开和真正退出，再考虑各自获准的登录自启、服务、系统代理 | 每项独立记录原值和所有权。拒绝授权、用户改值或卸载时不能覆盖后续更改。没有可恢复入口就保持关窗退出，按需选无窗口模式 |
| Linux 与 macOS，平台与集成 | 各自原生环境先做无窗口测试和启停，再决定桌面依赖、窗口验收和分发 | 非 Windows 不支持现有网卡绑定。没有原生环境只报告 Linux musl 交叉检查，不能标记原生可用 |

## 五、验收和外部条件

- **本地隔离。** 使用独立数据目录、回环、自建回显和虚构数据。按[命令表](TESTING.md)做格式、默认与无窗口工作区、全特性引擎、严格 Clippy 和 Windows Release。每批先测改动范围，合并后由集成维护者在主工作区重跑。无真实剪贴板、个人配置和系统设置操作。
- **窗口。** 同一 Release，1200×780 和 760×540 两种尺寸各验浅深主题。检查空闲、有效数据、长文本、错误、禁用原因、键盘顺序、滚动到底、确认取消与焦点返回。保存仅测试窗口截图，记录配置和 DPI。高 DPI、跨屏另需真实设备。
- **时间预算。** 规则离线 9 组 p99 目标各不超过 100 ms。热切页复用旧版测法，同机同场景对比 p50、p95、最大值和空采集成本，有明显回退须复测并解释。保存单测 1 万规则下点击到提交完成、存储与新请求生效的分段 p95。未建立端到端上限前只报告实测，不套用离线预算。
- **资源。** 空闲与持续回显分开。连续运行至少 1 小时，记录更新、断开、重启后活动数、用量差额、CPU、工作集与私有工作集趋势。托盘需同一进程关窗、驻留、重开并验证连接连续；独立无窗口进程只作对照。
- **设备与授权。** 双网卡、真实客户端、第三方配置、可控解析器、Linux/macOS 原生运行及多屏各需对应环境。认证、TLS、加密先确定凭据存储、撤销和迁移边界。以上事项不随桌面改版自动获得授权。

**每批收尾。** 作者提交单一范围的变更和复现步骤 → 独立验证者记录提交号、环境、样本、结果及未测项 → 集成维护者确认范围并复验 → 文档维护者按实际合入版本更新[测试记录](TESTING.md)、[待办清单](ROADMAP_AND_ISSUES.md)和受影响的使用说明。失败时写明最小复现、受影响版本和下一责任人。禁止用截图代替路由测试，或用本机构建代替远程验收。
