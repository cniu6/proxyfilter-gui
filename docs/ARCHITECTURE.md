# 单进程架构与状态管理

[文档索引](INDEX.md) · [开发规范](../CLAUDE.md) · [引擎与分流](ENGINES_AND_ROUTING.md)

## 从入口到转发

Windows、Linux 与 macOS 桌面端默认以**单一可执行文件的双进程隔离模式**运行（[gui_bridge/](../crates/proxyfilter/src/gui_bridge/mod.rs)）：长驻 **Core + Tray 宿主进程** 持有 `UnifiedCore`、唯一 `WifiController` 轮询、`TrayHandle`、私有 UI 桥服务端与子进程看门狗；独立 **GPUI 窗口子进程**（`--ui-client`；加密配置解锁阶段为短命 `--ui-unlock`）仅负责渲染界面与编辑草稿，通过 `UiCore::Remote` 访问宿主。前端卡顿、GPU 重置或崩溃不会中断流量转发或拖死系统托盘。macOS 宿主以 `NSApplicationActivationPolicy::Accessory` 泵送 AppKit 事件并独享菜单栏 `NSStatusItem`（不出现重复 Dock 图标），窗口子进程负责常规 Dock 图标、`Cmd+Q` 与 `on_app_quit`（含 Dock 右键退出及系统注销）退出意图上报，并在解锁窗口注册 `SHOW_SIGNAL` 以支持 Dock 重新打开。Windows 7/8 `web-shell` 天然是宿主（Core + Web 服务 + Win32 托盘）与独立浏览器窗口双进程，托盘菜单现已补齐“重启界面”（终止当前内置或追踪到的浏览器进程后重开）、状态/语言实时同步与内置浏览器异常退出时的 `PF1115` 气泡提醒；`--headless`、`--service`、`--ipc-status`、命令行子命令与 `proxyfilter-web` 保持原有行为不变。

- **私有桥与认证**：复用 [proxyfilter-engine/src/ipc](../crates/proxyfilter-engine/src/ipc.rs) 的加固本地传输（Windows Named Pipe `\\.\pipe\ProxyFilterGUI-ui-<哈希>-<pid>-<随机数>` 带 SDDL 与 `PIPE_REJECT_REMOTE_CLIENTS`，Linux 与 macOS 为 `0600` Unix socket 校验父目录与对端 UID），与无头控制通道端点隔离。256 位随机会话令牌仅经子进程 `stdin` 首行 JSON 传递（不进命令行或磁盘），并做常量时间校验。
- **双保险防残留**：Windows 用仅容纳 GUI 子进程的 `GuiJob`（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK`，用户从界面打开的浏览器/外部程序自动脱离），Linux 用 `PR_SET_PDEATHSIG(SIGTERM)`，macOS 用 `kqueue`（`EVFILT_PROC` + `NOTE_EXIT`）监听宿主 PID；同时三端窗口子进程均持续监听 `stdin` EOF，宿主无论正常退出或被强杀都会立即回收窗口子进程。
- **卡死/崩溃检测与托盘救援**：GPUI 前台定时器在隐藏/最小化前仍递增 `ui_tick_seq` 心跳；宿主结合心跳停滞与 Win32 `IsHungAppWindow` 识别卡死（`PF1116`），捕获非预期退出（`PF1115`），保留内核与托盘运行，并通过系统通知/气泡/提示（Windows Win32 气泡、Linux `zbus` 调用 `org.freedesktop.Notifications::Notify`、macOS 经 `/usr/bin/osascript` 以独立 `argv` 参数调用 `display notification`）和托盘“重启界面”（`TrayEvent::RestartGui`）或二次启动唤醒重建窗口；无视觉托盘时限制 60 秒内自动重启最多 3 次。
- **Linux 与 macOS 桌面细节**：Linux `--minimized` 启动时先有限等待异步 SNI 宿主探测完成（`wait_initial_visual`），避免竞态误弹窗口；宿主在初次拉起与唤醒重拉 `--ui-client` 时同时经环境变量与 `BootstrapPayload.activation_token` 透传 Wayland `XDG_ACTIVATION_TOKEN`，并在无令牌重拉时清除遗留的 `XDG_ACTIVATION_TOKEN` / `DESKTOP_STARTUP_ID`；Wayland 下若存在未保存草稿或关闭了内存释放，远端隐藏到托盘仍销毁窗口并保留实体与草稿，随后由 `HostToGuiCmd::Show` 在无窗口态触发 `reopen_main_window`。macOS 托盘补齐 `CMD_RESTART_GUI`、`hide` 空标题自动隐藏、`set_tip` 覆盖与缓存式深浅色图标重绘，`on_reopen` 通过宿主唤醒 socket 召回窗口，远端 `on_app_quit` 与 `Cmd+Q` 在存在主窗口实体且未提前置 `exiting` 时先保存偏好并上报 `GuiExitIntent::ExitApp`。
- **主线程防阻塞与栈空间**：[ui/app_icons.rs](../crates/proxyfilter/src/ui/app_icons.rs) 将图标定位与提取迁至有界后台工作线程；启动与切页时的服务/自启查询及 `trim_working_set()` 均脱离 UI 线程；[tray/win.rs](../crates/proxyfilter/src/tray/win.rs) 在退出时先发 `WM_CANCELMODE` 再做 2 秒有界 `Condvar` 等待，避免托盘菜单模态循环死锁；[build.rs](../crates/proxyfilter/build.rs) 为 Windows MSVC 设置 `/STACK:8388608`（8 MiB 虚拟栈保留）防止调试构建深层 GPUI 帧溢出默认 1 MiB 主线程栈。

```mermaid
flowchart TD
    UI["GPUI 窗口或无窗口入口"] --> Core["UnifiedCore 配置与生命周期"]
    Core --> Store["PersistenceStore 配置与备份"]
    Core --> Registry["EngineRegistry 工厂"]
    Registry --> Mixed["Mixed 显式代理入口"]
    Client["显式配置代理的客户端"] --> Mixed
    Core --> Ports["独立端口管理与计量"]
    Ports --> Mixed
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

桌面有九个侧栏页签。独立端口由运行时的[端口管理器](../crates/proxyfilter/src/core/ports.rs)维护，各自启动 Mixed 工作线程。每个线程共用规则、遥测和防回环状态，另有端口级入口限制与计量。新套接字先预留，事务成功后才允许处理请求。按端口 ID 复用计量器，改名和排序不清零。停止系统接管不关闭独立端口。用量按本次会话累计。

配置版本 5 新增 `proxy_ports` 与 `tun_ipv6`（缺省为空和关闭）；版本 6 将未改过的旧默认监听 `127.0.0.1:17890` 迁至 `127.0.0.1:8765`，并支持主端口认证 `mixed_auth`、协议限定 `mixed_protocol` 与叠加引擎 `stacked_engines`。未标版本的文件按旧配置解析。导入共享档案保留本机端口和 IPv6 接管设置，导出省略两者。恢复备份会暂停独立端口和 IPv6 接管。桌面启动按各端口的 `enabled` 决定监听，主引擎由 `auto_start_listener` 控制。无窗口模式下已有独立端口列表、主引擎不是旧 Mixed 且未选择主引擎自启时，只启动已启用的独立端口。其他无窗口配置保留立即启动主引擎的行为。`--no-default-features` 构建不含 GPUI。

[无线网络策略](WIFI.md)使用机器本地独立配置，在桌面程序运行期间调度。端口查询与离线计算不使用公网。服务器地址和[公网出口](IP_INFO.md)分别缓存，后者只在用户明确刷新时连接第三方。

### 纯内存实时日志（10 MiB 环形缓存）与对端缓冲区复用

- [MemoryLogRing](../crates/proxyfilter-core/src/mem_log.rs) 嵌入 `TelemetryStore::mem_logs()`，**上限 10 MiB（达到即自动清空旧缓冲并累计清空次数），绝不写入磁盘**。Mixed TCP/UDP 分流、代理内核/DNS 防环绕过、引擎启停及 UI 错误实时写入该内存环，在「设置 → 实时内存日志」子页签支持关键词即时搜索与按分类筛选。
- 借鉴本地研习仓 `资料/ProxyBridge`（已 `.gitignore` 忽略）之 `g_pidtbl_buf` 策略，[windows_peer.rs](../crates/proxyfilter-engine/src/process/windows_peer.rs) 使用有界可复用全局静态缓存区（`TCP_TABLE_BUF` 与 `PATH_SCRATCH`），消除每次回环 TCP 握手时重复探测和堆分配开销。

## 变更如何生效

1. **启动时**，[命令行](../crates/proxyfilter/src/core/cli.rs)先解析参数。控制器锁定数据目录，加载并校验配置，然后按启用状态尝试监听。目录冲突或不可恢复的存储错误不会创建可编辑的替代配置。端口冲突时桌面可修改设置，无窗口模式报告失败。
2. **准备变更时**，[配置应用](../crates/proxyfilter/src/core/lifecycle.rs)校验配置、引擎和节点引用，构造包含规则、DNS 与防护策略的候选上下文。运行中更换地址先预留新端口，保存失败则释放预留资源。用户主动停止后，编辑不会自行重启监听。
3. **配置保存成功后**，同一监听地址可就地替换规则和上下文。换址则启动新监听再停止旧监听。激活失败时尝试恢复旧监听与磁盘配置，回滚不把被拒绝的候选轮换为备份。恢复失败会报告诊断。异常断电时，磁盘保存与进程内切换仍有时间差。
4. **转发时**，TCP 在接收连接时取快照，规则判定与节点查找使用同一版本。已建立的隧道不会因同端口规则更新而自动改道。UDP 在收到后续有效报文时检查上下文和策略版本，失效后丢弃旧目标缓存并重新选择。换址和停止会终止旧监听上的会话。
5. **退出时**，关闭新命令入口，等已受理的事务结束，再恢复系统代理、停止端口与主引擎、取消探测和采样，最后释放数据目录锁。

[节点探测](../crates/proxyfilter/src/core/probes.rs)默认经节点访问同一个测速地址（`latency_test_url`，缺省 `https://www.bing.com`）：用节点配置的接口连到节点，带节点自己的账号密码完成代理握手，向测速地址发两次 `HEAD`，只计第二次，各协议握手耗时的差别不计入。地址留空时退回只做 DNS 与 TCP 建连。两种方式都不验证 UDP、不做下载测速。运行时观测不随配置导出，节点端点、凭据、绑定或测速地址改变后需要重测。

## 后台命令与版本

[运行时](../crates/proxyfilter/src/core.rs)在进程内维护两种版本。`config_snapshot()` 在同一读锁下取得配置副本与配置版本，草稿需保留当时的版本。配置版本从 1 开始，每次成功发布配置或切换模式递增一次，启停、探测、失败与回滚不递增。探测仍可能更新规则快照的版本。同步 `apply_config` 返回规则版本，不能把它当作下次提交的配置版本。

[命令入口](../crates/proxyfilter/src/core/commands.rs)接收 `Apply`、`Switch`、`Start` 和 `Stop`。同步调用与后台调用共用一个执行名额。`try_submit` 不等待会话、配置、监听或磁盘工作。忙碌或正在关闭时拒绝新提交。受理后在 Tokio 阻塞线程执行，进入事务锁后先检查预期配置版本，过期不写盘、不启停。等待返回的任务才能得到实际结果或错误。丢弃结果不会取消已受理的操作。

`command_state()` 可读取命令进度，不需要读取配置或监听锁。它不能替代实际监听状态。[引擎页和规则页快捷栏](../crates/proxyfilter/src/ui/views/engines/commands.rs)共用后台启停、切换引擎和二次确认逻辑。规则页只列出当前平台的接管模式。旧监听换址也交给后台。检查地址时仍在前台复制和校验候选配置，不预占端口。停止主引擎和旧监听换址须二次确认。换址确认绑定[输入框](../crates/proxyfilter/src/ui/fields.rs)、修改次数和含空格的原文，输入法合成期间不能沿用确认。

[窗口状态](../crates/proxyfilter/src/ui/gate.rs)同时检查核心进度和本窗口尚未收到结果的请求。提交监听变更前核对页面、操作代次和配置版本。后台完成不等于窗口已更新。回填核对请求号与实际版本，切页后不覆盖当前提示，关闭时不更新窗口。切换成功导致配置版本改变时，旧试算与导入预览失效。

[桌面配置入口](../crates/proxyfilter/src/ui/mod.rs)通过版本检查协调后台提交。提交前读取和校验、系统剪贴板等操作仍需分别核对耗时。Unix 平台工具通过[有界子进程](../crates/proxyfilter-engine/src/unix_command.rs)收发数据，单独限制标准输出、标准错误与等待时间。网络扩展的状态查询在独立工作线程执行，窗口只读取最近一次状态。

**关闭等待没有固定上限。** [关闭流程](../crates/proxyfilter/src/core/lifecycle.rs)进入 `Closing` 后，先在不持有会话锁的情况下等待已受理的排队或执行中命令。命令、解析等任务共享最多 16 个阻塞线程。探测超时不一定中止原生 DNS 解析，长期占满线程池可能拖延命令和退出。不会因超时丢弃已受理事务。

## 配置与备份

[默认数据目录](../crates/proxyfilter/src/core/cli.rs)在 Windows 取 `%LOCALAPPDATA%\ProxyFilterGUI`（未设置时退回 `HOME` 或当前目录）；Linux 遵守 XDG Base Directory，优先 `$XDG_DATA_HOME/proxyfiltergui`，否则 `~/.local/share/proxyfiltergui`；macOS 取 `~/Library/Application Support/ProxyFilterGUI`。安装版和便携版共用这个目录。Linux 与 macOS 启动时（`Options::settle_data_dir`，只在未传 `--data-dir` 时）把旧的 `~/ProxyFilterGUI` 整目录移到新位置：新目录已存在、旧目录不是目录或旧目录的锁被其他进程持有时保持不动，移动失败时继续用旧目录。`--data-dir` 直接指定目录。每个目录仅允许一个活动实例。

- `config.toml`（最多 8 MiB）保存运行设置，`wifi.toml` 保存本机无线网络偏好。两者均可能包含敏感元数据，如进程路径、节点标识和地址。使用个人可控目录，避免公开分享。
- [原生格式](../crates/proxyfilter-core/src/config/native.rs)当前 `schema_version` 为 **7**（仍是旧默认值 1500 的 TUN MTU 在载入时改为新默认值，之后再选 1500 会保留），含独立代理端口、TUN IPv6 开关、主端口认证与协议限定、叠加引擎（`stacked_engines`）及默认端口 `8765` 迁移。未标版本和兼容旧版在内存中迁移，旧文件保留至显式保存。未来版本、未知字段、非法规则与不支持的凭据不会因存在备份而自动降级。
- [持久化](../crates/proxyfilter-core/src/config/storage.rs)通过同目录临时文件替换，正常保存前把可用原件备份为同名 `.bak`。主文件缺失或语法损坏时尝试读取有效备份并提示。只有主文件和备份均不存在时才用初始值。恢复前先保留原件，以便复核。
- [从备份启动](../crates/proxyfilter/src/core.rs)会停用独立端口并关闭 TUN IPv6 开关。有效的 Mixed 备份仍会尝试启动监听。旧备份可能采用直连作为未匹配动作，或重新打开直连明细。看到恢复提示后，请先暂停客户端接入并核对监听、规则、默认动作和隐私设置。

## 配置交换

[导入导出](../crates/proxyfilter-core/src/exchange.rs)限制为 8 MiB。原生 TOML / JSON 导入保留本机的 `proxy_ports` 与 `tun_ipv6`，也不会写入无线偏好。PPX 和 Clash YAML 只交换节点、按顺序排列的规则与默认动作。界面用当前配置作为外部路由的导入基准，保留本机监听、引擎、防护、自启动和网卡偏好。现有节点和规则会被整体替换。交换后应重新检查应用、域名和默认动作。

[配置校验](../crates/proxyfilter-core/src/config/validate.rs)拒绝节点用户名、密码以及含登录分隔符、查询参数或片段标记的 DNS 地址。它无法识别自由文本里所有敏感内容。分享前还应检查节点名称、进程路径、地址以及 DNS URL 路径中可能包含的私有标识。

| 路由格式 | 支持的范围 | 不可等价表示的例子 |
| --- | --- | --- |
| [Proxifier PPX](../crates/proxyfilter-core/src/exchange/ppx.rs) | v102 的 `ProxyList` 和 `RuleList` 子集支持 SOCKS5 或 `HTTPS`（此处指 HTTP CONNECT）。最后一条规则必须启用且无筛选条件 | 代理链、认证、UDP 节点、IP 段的连字符写法、混合域名与 IP 的同一目标列表、规则级出口网卡、TCP/UDP 分设动作、任一匹配与扩展地址写法（命中即整体拒绝导出） |
| [Clash / Mihomo YAML](../crates/proxyfilter-core/src/exchange/clash.rs) | 本机 `rule` 模式支持无认证 `http` / `socks5` 节点。每条选一种条件，包括进程名、域名、后缀、关键词、带 `no-resolve` 的 IPv4/IPv6 CIDR、目标端口或 TCP/UDP。以 `MATCH` 结束 | 监听与 TUN 设置、策略组、未知引用、禁用规则、多个字段同时要求匹配的复合条件、规则级出口网卡、TCP/UDP 分设动作、任一匹配与扩展地址写法（命中即整体拒绝导出） |

自适应分组和指定接口等无法保真的动作请使用原生格式。转换成功只说明通过本项目的解析与校验，不能替代在目标客户端的导入和路由实测。

### 配置档案

[档案库](../crates/proxyfilter-core/src/profiles.rs)把路由子集（代理节点、逻辑代理组 `proxy_groups`、有序规则、默认动作、描述 `description`、标签 `tags` 与扩展 `extensions`）统一标准化为 `<数据目录>/profiles/<id>.toml` 快照：上限 64 个、单文件 8 MiB、`profile_version` 当前为 **2**（兼容读取 v1）、名称 1–48 字符且大小写不敏感唯一。独立「配置管理」侧栏页签已移除，所有档案增删改查、原生 `.toml` 实时文本编辑（含校验与行列诊断）、剪贴板与 OS 文件对话框导入（外部 `.json`/`.yaml`/`.ppx` 自动转换并规范化为 TOML）均在「分流规则」页右上角 **配置与文件** 弹窗完成（`views/profiles/modal.rs`）。档案不含 `active_profile` 与本机设置；损坏、版本过新或含未支持字段的文件保留在列表中可删除。切换档案在单次提交中先同步当前档案文件、必要时自动创建「切换前备份」，失败保持原运行配置；活动档案的每次成功提交都会把最新路由写穿其文件。界面行为、限制与验收见[规则页与配置档案](RULES_PAGE.md)。

## 统计口径与资源上限

- [连接计量](../crates/proxyfilter-core/src/telemetry/flow.rs)按成功写出的 TCP 隧道字节及 UDP 有效载荷记账，并分别统计实时活跃 **TCP / UDP 连接数**（`active_tcp_connections` / `active_udp_connections`）与可视化路径摘要 `RouteFlowSummary`（用于总览底部的**可视化分流拓扑**：`应用 -> 规则/防护 -> 节点/代理组/网卡/直连 -> 互联网`）。应用、节点、出口是同一份流量的不同维度，不能相加。运行时只统计本次启动期数据。
- [采样](../crates/proxyfilter/src/core.rs)每秒一次，按实际间隔计算速率。保留最多 60 个采样点，活动明细与终态事件各限 2,048 条。活动、结束、阻止和错误分别统计。桌面连接表每次读取最多 1000 条，优先显示活动连接。
- 端口按 ID 累计已写出的有效载荷。统计仅供本次会话展示，速率按实际采样间隔计算。
- Mixed 同时管理的客户端任务最多 256 个。UDP 关联最多 64 个，每个最多缓存 16 个目标。UDP 默认空闲时间 180 秒，仅成功发出的客户端报文刷新空闲计时。容量、超时与[循环检测窗口](ADVANCED_PROTECTION.md)分别限制资源消耗。
