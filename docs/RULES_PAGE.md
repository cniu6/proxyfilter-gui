# 规则页与配置档案

[文档索引](INDEX.md) · [引擎与分流](ENGINES_AND_ROUTING.md) · [架构](ARCHITECTURE.md) · [测试与验收](TESTING.md)

本文说明「分流规则」页及其内嵌**配置与文件弹窗**、**进程快照弹窗**、规则显式优先级与**分协议 UDP 策略**的行为、限制与验收方法（原独立「配置管理」侧栏页签已移除，相关文档仍待同步之处会在对应条目注明）。只描述当前代码已实现的行为。

路径记法：`views/…`、`rule_draft/…`、`ui/…` 相对 `crates/proxyfilter/src/ui/`；`rules/…`、`config/…`、`exchange/…`、`profiles/…`、`model.rs` 等相对 `crates/proxyfilter-core/src/`；`mixed/…`、`connections.rs` 相对 `crates/proxyfilter-engine/src/`。形如 `文件:行号` 的引用指向上述基准目录内的源码位置。

## 范围与入口

「分流规则」页（`views/rules.rs`）自上而下由四部分组成：

- **快捷栏**（`views/rules/bar.rs`）：一张横向卡片，依次是配置档案切换组（`bar/profile.rs`）、核心引擎切换组（`bar/engine.rs`）、默认动作组（「未命中 →」动作胶囊 + 编辑按钮）。引擎组下方可出现停止提示条，档案「保存当前为新档案」的行内表单也渲染在栏内。编辑器打开时默认动作编辑按钮禁用。
- **工具栏**（`views/rules/toolbar.rs`）：添加规则、对选中规则的克隆/移除、置顶/置底、模板菜单、规则试算、读取进程入口、搜索框与筛选条件 chips。编辑在每一行上，顺序靠拖动行首握把调整，行内不再有上移/下移按钮。排序与行操作的可用性由 `nav_state.rs` 统一判定：未选中、已在首/末位、存在草稿、**存在筛选或搜索**时给出原因并禁用（`nav_state.rs:48-59`，原因文案如「请清除筛选与搜索后调序」「请先选中一条规则」「已是第一条」）。
- **规则列表**（`list/table.rs`）：一张紧凑表格，全部规则按判定顺序在一个虚拟列表里连续滚动，不分页。底部固定一行「未命中的连接 → 默认动作」。每一行（包括默认规则行）都有编辑笔图标，普通规则还有行首握把（拖动排序）和启用开关。拖动样式见[设计规范](UI_DESIGN_SYSTEM.md#有顺序的列表一律拖动排序)。选中规则后在表格下方显示详情条。
- **编辑器**：选中规则或点击「添加规则」后在列表右侧打开（窄窗口下占据可用空间，具体折行未实窗验证）。保存走 `rule_draft` 校验，成功后经 `UnifiedCore` 提交并即时生效。

旧版的四种排版样式（经典、卡片、紧凑、流程）和分页已移除。旧 `ui_prefs.toml` 里的 `rule_style`、`rule_page_size` 键读取时忽略，下次保存时不再写入。列表快捷栏提供 **配置与文件** 按钮打开完整档案与 `.toml` 文本管理弹窗；拖动行首握把按位置调序，而规则编辑器「基本」节支持显式整数 `priority` 权重编辑与实时遮蔽检测（见下节）。

## 规则怎样生效

### 评估顺序、显式优先级与遮蔽检测

- 引擎评估顺序 = **优先级权重（`priority: i32`）从大到小**，同优先级按**配置中的存储顺序**打破平局（`crates/proxyfilter-core/src/rules/order.rs`，`evaluation_order`）。列表自上而下显示的顺序就是评估顺序。
- **两套协同排序机制**：
  1. 拖动、工具栏置顶 / 置底调用 `move_entry_to` / `move_entry`，重排后将可见列表的 `priority` 统一归一化为 `(总数 − 位置) × 10`（`normalized_priority`）。
  2. 规则编辑器「基本」节支持显式输入整数 **`priority` 权重** 或选用快捷预设（`高优 +100` / `默认 0` / `兜底 -100`），通过 `sort_preserving_priorities` 与 `set_rule_priority` 保存并重排，**不覆盖其他规则的自定义数值**；新建未改权重的新规则沿用 `insert_rule` 与插入位置 `PlaceChoice`。
- **遮蔽警告（`shadowed_by`）**：对于已启用的规则，若评估序在先且启用的规则覆盖其所有协议/进程/端口/主机维度，将在规则列表四套样式与编辑器内高亮显示「`被 #K 遮蔽`」预警提示；在编辑器内实时调高权重即可即时消警。
- **新建规则**默认插入位置为置顶（`PlaceChoice::Top`，`rule_draft/draft.rs`；模板与选择器填入同此默认，`templates.rs:50`、`pickers/conn_data/mod.rs:79`）。**克隆**默认紧随原规则（`PlaceChoice::After(id)`）。
- 存在筛选或搜索时工具栏排序入口禁用（原因「请清除筛选与搜索后调序」），因为此时可见顺序不等于真实评估顺序（`nav_state.rs:59`）。

### 匹配语义

首条满足全部条件的**启用**规则胜出；都不满足时使用 `default_action`（默认 `Direct`）。停用的规则保留位置但不参与匹配（`rules/index.rs`）。预览与实际匹配共用同一判定逻辑，只有实际转发累计命中数（`rules.rs`；`hit_count` 为内存字段，`#[serde(skip)]` 不写入配置）。

条件字段之间是 **AND**，同一字段内多项是 **OR**（`rules/filters.rs`）：

- **应用程序**（`processes`）：进程名或完整路径，`;` 分隔。统一小写并把 `\` 归一为 `/`；`*` 可跨目录、`?` 匹配单个字符（`filters.rs:85-121`）。不含路径分隔符的模式只匹配进程名。未知进程（权限不足、竞态）不能命中要求进程条件的规则。编辑器允许成对双引号包裹含 `;` 或空格的路径（`rule_draft/terms.rs:4-53`）。
- **目标主机**：界面合并为一个输入框（`域名或 IP/网段，; 分隔`），保存时按形态自动拆分（`rule_draft/hosts.rs`）：能解析为 IP、CIDR、`a-b` 范围或 IPv4 尾部 `*` 通配的归入地址列表，其余归入域名列表。形如 `1.2.3`、`10.0.0.256` 的「数字加点」输入会被拒绝并提示「该条目看起来像 IP 地址，但不是合法的 IP、网段、范围或通配」，不会静默变成永不命中的域名（`hosts.rs:22,73-91`）。
  - 域名支持：精确域名、`.后缀` 或 `*.后缀`（含根域与完整标签子域，不匹配 `badexample.org`）、`*关键字*` 子串（`filters.rs:26-83`）。
  - 地址支持：IPv4/IPv6 CIDR、单个 IP、`起点-终点` 范围（展开为最少覆盖前缀集）、IPv4 尾段通配如 `192.168.*.*`（`*` 只能出现在末尾整段，`filters.rs:123-234`）。单条地址最多展开 512 个前缀，一条规则全部地址合计不超过 4096 个（`MAX_ENTRY_NETS`/`MAX_RULE_NETS`，`filters.rs:124-126`），超出报「地址范围展开的网段过多」「规则地址条件展开的网段过多」。IPv4 映射 IPv6 地址按规范形参与匹配（`filters.rs:359`）。
- **端口**：单个端口或 `起点-终点` 范围，1–65535，起点不得大于终点（`filters.rs:7-24`）。
- **协议**：TCP、UDP、QUIC、ICMP 或任意。规则标为 UDP 时也能命中被客户端标记为 QUIC 的请求；QUIC 不是普通 UDP 443 的自动推断（`filters.rs:331`；判定边界见[引擎与分流](ENGINES_AND_ROUTING.md)）。

### 域名与地址的组合（`match_any_host`）

当一条规则同时填写了域名和地址两类条件时，语义由 `match_any_host` 决定（`filters.rs:362-368`）：

- `match_any_host = true`：**域名或地址任一命中即算该字段满足**。编辑器在保存时自动推导——只要两类列表都非空就置为 true（`rule_draft/validation.rs:137-156` `apply_hosts`）。
- `match_any_host = false`（旧配置默认）：**两者都必须满足**。由于域名流量不携带 IP、纯 IP 流量不携带域名，这类规则通常永远不会命中。校验允许它存在（`policy.rs:53-56` 只要求两列表非空），但编辑器会在「主机」节显示警告条「此规则的域名与地址需同时满足，通常不会命中。」和「改为任一匹配」按钮；点击后保存即写入 `match_any_host = true`，并提示「已改为任一匹配，保存后生效。」（`editor/hosts.rs:43-88`）。列表的详情条和表格行在该形态下都显示「需同时满足」警示标签（`detail.rs`、`list/table/cells.rs`）。

## 编辑规则

编辑器分为五个折叠节（`editor/plan.rs`）：**基本**（名称、启用开关、插入位置、**显式优先级权重输入/预设与实时遮蔽警告**）、**应用程序**、**目标主机**、**端口与协议**、**动作**（含直观分流场景卡片化的 **UDP / QUIC 独立分流策略**，支持「与 TCP 相同 / 单独指定 UDP」分段切换、一键屏蔽 UDP 防 QUIC 泄漏或 UDP 直连预设，以及当主 TCP 节点不支持 UDP 时的警示提示）。默认动作编辑复用同一编辑器但只显示「动作」节（`plan.rs:21`）。

- 各条件字段实时把 `;` 分隔文本拆成条件 chips；逐项校验复用核心 `validate_rules`，错误文案与提交时一致且不回显输入内容（`rule_draft/validation.rs:92-131`）。
- 「目标主机」字段同时显示域名/地址归类预览，非法项标记但不阻塞其它项的显示（`rule_draft/hosts.rs:121-128` `preview`）。
- 保存时整体校验：条件可解析、动作引用的节点存在、扩展字段合法（`rules/policy.rs:60-101`）。错误定位到具体字段。

## 动作、出口与辅助入口

### 动作类型

`RuleAction` 五种（`model.rs`；校验见 `policy.rs:9-29`）：

| 动作 | 含义 | 限制 |
| --- | --- | --- |
| 直连 `Direct` | 由本程序直接连接目标 | — |
| 阻断 `Block` | 拒绝连接 | — |
| 指定网卡直连 `DirectNic(id)` | 直连但绑定指定接口 | 接口 ID 须有效；可从网卡出口页的「新建直连规则」入口带入（`rule_draft/build.rs:100-105`） |
| 代理节点 / 代理组 `Proxy(id)` | 经指定无认证单节点或逻辑代理组（`Manual` / `AutoFastest` / `Failover` / `LoadBalance`） | 引用的单节点或代理组必须存在（组间无循环引用）；单节点/最终解析节点须符合协议要求：TCP 只接受 HTTP CONNECT 或 SOCKS5，UDP 只接受启用 UDP 的无认证 SOCKS5（[引擎与分流](ENGINES_AND_ROUTING.md)） |
| 自适应优选 `AdaptiveGroup` | 从候选节点中按延迟自动选择 | 候选非空、无重复、引用存在、`max_latency_ms > 0`（`policy.rs:14-26`） |

### 出口网卡 `via_nic` 与分协议动作 `udp_action`

- `via_nic`：规则级出口网卡，作用于代理跳——自适应组解析出的代理节点同样经过它。仅当动作或 UDP 分设动作为代理/自适应时合法，否则报「出口网卡仅适用于代理或自适应动作；直连请使用指定网卡直连」（`policy.rs:38-45`）。引擎拨号时 `via_nic` 优先于节点自身的 `bind_nic_id`（`mixed/dial.rs:65`）；绑定失败直接拒绝连接，不回退（`dial.rs:139-140`）。
- `udp_action`：TCP/UDP 分别处理，仅当规则协议为「任意」（同时匹配 TCP 与 UDP）时合法，否则报「TCP/UDP 分别处理仅适用于同时匹配 TCP 与 UDP 的规则」（`policy.rs:46-50`）。TCP 流量用 `action`，UDP/QUIC 流量用 `udp_action`；未设置时两种协议共用 `action`。

### 自适应组的实际选择

`AdaptiveGroup` 在判定时解析为具体动作（`policy.rs:103-144`）：UDP/QUIC 流量要求候选节点 `supports_udp` 且其协议声明支持 UDP；选取有成功探测记录、`healthy`、耗时不超过 `max_latency_ms` 中耗时最低者。有合格节点→`Proxy(该节点)`；无合格节点时仅在 `fallback_direct` 开启、且筛选后至少一个候选有耗时记录、且无未知候选（探测超时/未测）时才允许 `Direct`，否则 `Block`。选中代理后上游握手失败仍然失败，不会改走直连。

### 三种选择器

- **一次性静态进程快照弹窗**（`views/rules/proc_modal.rs` + `capture_app_snapshot`）：替换旧版内联列表，由工具栏或编辑器「应用程序」的「读取进程」打开居中大弹窗，打开瞬间抓取一次运行进程 + 内核连接端口/协议 + 绑定网卡名称 + 当前瞬时流量速率，**浏览过程中保持冻结不自动跳变，仅点击「重新读取」时全量替换快照**。列表始终按**实时流量速率 → 累计流量 → 活跃连接数**降序优先排列，带无限连续滚动条、实时关键词过滤、行复选、`Shift + 点击` 连续区间多选、`全选当前` / `清空已选` 按钮。从编辑器进入可将勾选进程追加至应用条件；从规则列表进入支持勾选「同时带入捕获到的目标端口」并一键创建「走代理 / 直连 / 阻断」顶部规则或带入编辑器自定义。
- **连接选择器**（编辑器主机/端口字段旁）：两个页签——「最近连接」来自运行时快照，自身上限 64 行（`pickers/conn_data/recent.rs:70`）；「系统连接」读引擎内核表快照，引擎上限 `MAX_CONNECTIONS = 8192`（`proxyfilter-engine/src/connections.rs:50`），界面再限 4096 行（`conn_data/system.rs:8` `SYS_ROW_LIMIT`）。系统连接页签在 Windows、Linux、macOS 可用（`conn_rows.rs`、`conn_view.rs`、`connections.rs` 的 `cfg!(any(windows, target_os = "linux", target_os = "macos"))`，Linux 读 `/proc/net`，macOS 读 libproc），且只提供进程名等可填入字段。连接选择器（最近连接与系统连接两个页签）与编辑器里的代理节点选择（TCP/UDP 两侧）都是**有界高度的虚拟列表**（`uniform_list`，最多同时显示 8 行高度，更短的列表按行数收缩，`controls.rs` 的 `pick_list_height`），不再分页（旧版每页 12 项的翻页按钮已移除），数千行也只构建可见行；选中状态按节点 ID 或连接记录 ID/连接表索引（`PickedKey`）记录，与行位置、滚动位置无关，重读表时仍会清空选择，且每行按钮都带选中态与可访问性标签。选择结果以 `;` 追加进字段并去重，字段已有无法解析的半成品文本时不覆盖（`rule_draft/terms.rs:77-87`）。
- **网卡选择器**（动作节「出口网卡」与节点编辑）：列出本机接口及实测速率；三端都能绑定，Linux 通常需要 root（[引擎与分流](ENGINES_AND_ROUTING.md)「三端的进程与接口」）。

### 模板

工具栏「模板」菜单提供四条预置规则（`templates.rs:56-112`），点击后在编辑器中打开可再修改的草稿：

| 模板 | 内容 |
| --- | --- |
| 代理核心防环直连 | 进程条件 = 已检测到的代理核心进程名（无检测结果时用引擎内置 `known_proxy_cores()` 列表），动作直连，名称「防止循环 · 代理核心直连」 |
| 本机与局域网直连 | 主机 = `localhost;127.0.0.0/8;::1;10.0.0.0/8;172.16.0.0/12;192.168.0.0/16`，动作直连 |
| 阻断 QUIC | 端口 `443`，协议 UDP，动作阻断，名称「阻断 QUIC · UDP 443」 |
| DNS 直连 | 端口 `53`，动作直连，名称「DNS 直连 · 端口 53」 |

### 试算与命中

- 「试算匹配」按表单填写的进程/域名/IP/端口/协议对**已保存规则**做一次判定，展示命中规则或默认动作；预览不累计命中数（`rules.rs` 区分 `evaluate` 与 `preview`）。
- 命中的规则行显示成功色浅底和「命中」标记；命中次数列显示命中占比细条和次数。
- `hit_count` 只在内存中累计，重载配置后对保留 ID 的规则延续计数（`rules.rs` `hot_reload`），不写入 `config.toml`。

## 配置档案与 TOML 统一管理弹窗

独立「配置管理」侧栏页签已移除，所有配置档案、实时 `.toml` 文本编辑与文件交换统一汇总于「分流规则」页右上角 **配置与文件** 弹窗（`crates/proxyfilter/src/ui/views/profiles/modal.rs`、`crates/proxyfilter-core/src/profiles.rs`）。快照将**路由子集**（代理节点、逻辑代理组 `proxy_groups`、有序规则、默认动作、描述 `description`、标签 `tags` 与扩展映射 `extensions`）标准化保存为 `<数据目录>/profiles/<id>.toml`。监听地址、引擎、PAC 许可、防护、自启动等本机设置不随档案走；若通过原生 OS 文件对话框（`file_dialog.rs`）或剪贴板导入 `.json` / `.yaml` / `.ppx` 外部格式，系统会统一校验并规范化转为标准 `.toml` 呈现编辑。

- **左栏（已存档案与切换）**：列表顶部展示「当前实时运行配置」入口及下方全部已存档案，提供新建空白、另存为新档案、刷新、重命名、复制与两步确认删除；右侧提供原生语法高亮 `EditorState` `.toml` 编辑器、实时校验状态栏、行列错误精准定位（`toml_error_location`）、格式化与直接写入运行配置。
- **切换**：先把目标档案读盘并校验；若当前有活动档案，先把运行配置同步写回其文件（失败则取消切换「无法保存当前档案，已取消切换」）；若当前路由从未归档且非默认内容，自动创建「切换前备份 时间」档案（重名加序号）；最后在一次提交中整体替换路由并写盘，任何一步失败都保持原状（`core/profiles.rs`）。会话锁保证与其它命令互斥。
- **复制 / 重命名 / 删除 / 保存**：行为沿用统一事务锁；活动档案不可删除。
- **安全边界**：`active_profile` 是本机状态，永远不出现在导出文本中（`exchange.rs`）；读取外部格式或加载损坏/超前档案时严格拒绝未知字段与更高版本。

限制（`profiles.rs:20-25`、`library.rs`）：

- 档案总数上限 **64**（`MAX_PROFILES`）；显示名 1–48 字符、不含控制字符（`MAX_PROFILE_NAME_CHARS`），**大小写不敏感唯一**。
- 单个档案文件不超过 **8 MiB**（`MAX_PROFILE_BYTES`，`config/storage.rs`）。
- 损坏、版本过新、含未支持字段或超限的档案仍列在列表中并标注错误，可删除；`profile_version` 当前为 **2**（兼容读取 v1），高于该版本的文件拒绝读取（「文件来自更新版本，无法降级或覆盖」）。
- 每个档案保留一份单代 `.toml.bak`；列表按名称（不区分大小写）再按 ID 排序。

## 兼容性与限制

- `AppConfig.schema_version` 当前为 **4**（`config.rs:17` `CURRENT_SCHEMA_VERSION`；支持内存非破坏迁移旧 v3 及更早配置），已存 `RoutingProfile.profile_version` 当前为 **2**（兼容 v1）。`proxy_groups`、`notes`、`tags`、`extensions` 等新字段全部使用 `skip_serializing_if`/`#[serde(default)]`：未使用时不出现在 TOML/JSON 中。
- **旧版本拒绝新配置**：含新字段或 `active_profile` 的原生配置交给旧版本时，未知字段检查会拒绝整个文件（「配置含未支持字段，为避免丢失数据已拒绝导入或覆盖」，`config/native.rs:44-53`），不会静默降级丢字段。`schema_version` 高于当前版本同样拒绝（`native.rs:11-17`）。
- **外部格式导出限制**：PPX 与 Clash YAML 无法表示逻辑代理组 `proxy_groups`、出口网卡、分协议动作、任一匹配或扩展地址写法（非严格 CIDR 的地址项），命中任一情况时**整个导出失败**；`DirectNic` 规则与启用的网卡绑定同理（`exchange.rs`）。请使用规范 `.toml` / 原生 JSON 格式。
- **已知限制**（部分未经实机验证）：真实双网卡出口、第三方客户端互操作、高 DPI/多显示器环境未实测；进程名解析依赖系统权限，权限不足时归属显示「未知」；UDP 代理仅支持无认证且显式启用 UDP 的 SOCKS5 上游；系统连接页签不支持 Windows、Linux、macOS 以外的系统；macOS 进程识别与系统连接页签尚未实机验证。

## 验收清单

以下命令在仓库根目录执行（均加 `--locked --offline`）；最新一次全量结果记录在 [TESTING.md「规则页与配置档案改版验证记录」](TESTING.md#规则页与配置档案改版验证记录)。**本轮未启动桌面程序**，界面条目均为「未实窗验证」，需按手工清单人工确认。

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --no-default-features
cargo run --release -p proxyfilter-core --example rule_bench -- --check
cargo run -p proxyfilter-core --example rule_preview
```

启动独立实例做手工验收（**不要使用个人配置目录**）：

```powershell
cargo run -p proxyfilter -- --data-dir <独立临时目录>
```

手工检查清单（每项记录浅色/深色与 1200×780、760×540 两种窗口尺寸）：

- [ ] 紧凑表格连续滚动（无分页）、每行笔图标（含默认规则）、选中态、试算命中高亮
- [ ] 快捷栏：配置档案切换、核心引擎切换、默认动作编辑、「保存当前为新档案」行内表单
- [ ] 工具栏：添加/克隆/移除、置顶/置底与行首拖动（含筛选或搜索时禁用及原因）、模板四项、读取进程、搜索与筛选 chips
- [ ] 编辑器：五个折叠节、插入位置三选项、各字段 chips 即时校验错误、目标主机域名/地址归类与「数字加点」拒绝、legacy AND 警告条与「改为任一匹配」
- [ ] 三种选择器：进程（含代理核心分组与 2048 上限提示）、最近连接/系统连接（Windows）、网卡列表
- [ ] 动作：五种动作、出口网卡（含非法组合报错）、TCP/UDP 分设（协议非「任意」时报错）、自适应组候选/回退/延迟上限
- [ ] 配置档案页：新建空白/保存当前/复制/重命名/删除（活动档案禁用）、导入为新档案不改运行配置、替换当前配置后 `active_profile` 显示「未归档配置」、切换前自动备份提示、损坏档案可删除
- [ ] 配置管理页其余导出格式不变；PAC 授权确认仍在**监听引擎**页完成（本页改动未触碰）
