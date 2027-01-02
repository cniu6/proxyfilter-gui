# 构建、测试与验收

[文档索引](INDEX.md) · [需求编号](REQUIREMENTS.md) · [未完成事项与验收计划](ROADMAP_AND_ISSUES.md)

## GUI 与 Core/托盘双进程隔离及防卡死修复（2027-01-03）

分支 `feat/isolate-gui-from-core-tray`（基于 `c24c2f2f`），Windows 11 Build 26300 x64，rustc 1.100.1。针对桌面端 `AppHangB1`（`Event ID 1002`）导致整个进程卡死闪退、短暂断流的问题，在不改动 `Cargo.toml` / `Cargo.lock`、保持单可执行文件的前提下完成核心/托盘与原生 GPUI 窗口进程隔离，并补齐 Linux、macOS 与 Windows 7/8 `web-shell` 的跨端细节：

- **双进程隔离与防残留（Windows / Linux / macOS）**：新增 `crates/proxyfilter/src/gui_bridge/`，由宿主进程持有 `UnifiedCore`、`WifiController`、`TrayHandle` 与看门狗，窗口子进程（`--ui-client` / `--ui-unlock`）经私有本地桥（复用 `proxyfilter-engine::ipc` 新增的 `start_raw` / `call_raw_bytes`）与 `stdin` 传递的 256 位令牌通信；Windows `GuiJob`（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK`）、Linux `PR_SET_PDEATHSIG(SIGTERM)`、macOS `kqueue`（`EVFILT_PROC` + `NOTE_EXIT`）与 `stdin` EOF 监听双重防止孤儿进程。
- **卡死/闪退恢复与托盘救援**：新增 `PF1115`（`GUI_CRASHED`）、`PF1116`（`GUI_HUNG`）及 14 种语言文案；三端托盘/菜单栏新增“重启界面”菜单项、临时提示文本与桌面通知（Win32 气泡、Linux `zbus` 调用 `org.freedesktop.Notifications::Notify`、macOS 经 `/usr/bin/osascript` 参数数组调用 `display notification`），并修复 `tray/win.rs` `Drop` 未发 `WM_CANCELMODE` 且无界 `join()` 的潜在死锁（改为 2 秒有界 `Condvar` 等待）。
- **Linux 四项缺口修复与 macOS 双进程细节**：Linux `--minimized` 启动等待异步 SNI 宿主探测（`wait_initial_visual`），宿主初次与唤醒拉起 `--ui-client` 时经环境变量和 `BootstrapPayload.activation_token` 透传 Wayland `XDG_ACTIVATION_TOKEN` 且无令牌时清理遗留 `XDG_ACTIVATION_TOKEN` / `DESKTOP_STARTUP_ID`，Wayland 远端隐藏仍销毁窗口保留实体草稿并由 `HostToGuiCmd::Show` 触发 `reopen_main_window`。macOS 宿主以 `NSApplicationActivationPolicy::Accessory` 泵送 AppKit 事件并独享菜单栏图标，补齐 `hide` 空标题隐藏、`set_tip` 覆盖与缓存式深浅色图标重绘，在 `single_window_wake` 注册 `SHOW_SIGNAL` 支持 Dock 唤回解锁窗，并通过 `open_main_window` 的远端 `on_app_quit`（含 Dock 右键退出及系统注销）与 `Cmd+Q` 干净上报 `GuiExitIntent::ExitApp`。
- **Windows 7/8 `web-shell` 托盘救援**：`shell.rs` 启动时立即激活持久化语言，`tray_icon` 新增“重启界面”（按 `ShellWindowTracker` 终止内置或追踪到的浏览器 PID 并标为 `superseded` 后重开）、1 秒状态/语言同步及内置浏览器非零退出时记录 `PF1115` 并弹气泡提醒（宿主与托盘保持运行）；`core/notices.rs` 将 `GUI_CRASHED` 放开至 `web-shell`。
- **主线程非阻塞与栈溢出修复**：`ui/app_icons.rs` 改为有界后台线程异步加载图标；启动与设置页的 `service::query_status()`、`autostart_enabled()`、`trim_working_set()` 均脱离 UI 线程；隔离实测捕获调试构建下 `--ui-client` 在 Windows 默认 1 MiB 主线程栈下于 `ProxyFilterApp::new` 处溢出，已将 `gui_bridge::run_hidden_command` 前移至 `main()` 并在 `build.rs` 为 Windows MSVC 设置 `/STACK:8388608`。
- **兼容与跨端**：`proxyfilter-web`（`wasm32`）补充 `tray.rs` 桩项；`--headless`、`--service`、`--ipc-status` 保持原有行为不变。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `python -I scripts/gen-third-party-notices.py --check` | 通过 |
| `python -I scripts/check-build-metadata.py` | 通过（`0.04` / `0.0.4`） |
| `git diff --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 通过（0 告警） |
| `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo check --locked -p proxyfilter --no-default-features --features web-shell` | 通过（`shell.rs` / `notices.rs` / `tray/win.rs` 0 告警；含 1 项既有 `core/ip_info.rs` 未使用导入告警） |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web` | 通过（含既有 `wasm32` dead-code 告警） |
| `node --test site/test/*.test.js` | 23 通过，0 失败 |
| `cargo test --locked -p proxyfilter --bin proxyfilter` | 839 通过，0 失败 |
| `cargo test --locked -p proxyfilter --test distribution` | 18 通过，0 失败 |
| `cargo test --locked -p proxyfilter --no-default-features` | 212 通过（bin）+ 18 通过（distribution），0 失败 |
| `cargo test --locked -p proxyfilter --no-default-features --features web-shell --bin proxyfilter -- shell::tests` | 2 通过，0 失败（补齐既有 `core/tests/rollback.rs` 的 `ExitCheck` 导入；含 1 项既有 `core/ip_info.rs` 未使用导入告警） |
| `cargo build --locked -p proxyfilter --bin proxyfilter` | 通过 |
| 隔离多进程 Windows 冒烟实测（`target/debug/proxyfilter.exe` + 临时 `--data-dir` + 回环 `MixedInbound`） | 通过：① 双进程启动（Host `74548` + `--cleanup-guard` `36084` + `--ui-client` `70376`）且 `CONNECT` 回显正常；② 仅强杀 `--ui-client` 后 Host 存活、`CONNECT` 回显持续正常、日志记录 `PF1115`；③ 二次启动同 `--data-dir` 唤醒并拉起新 `--ui-client`（`70376 -> 25428`）且 `CONNECT` 回显正常；④ `--quit-installed` 返回 `0` 且零残留 |

- **未覆盖**：真实 Linux 桌面（X11/Wayland、`PR_SET_PDEATHSIG`、`ksni` 托盘、`org.freedesktop.Notifications` 与 Wayland 激活令牌）运行实测；真实 macOS 原生编译与运行时验收（`Accessory` 宿主、`kqueue` 防残留、`osascript` 通知与 Dock/Cmd+Q）；真实 Windows 7 浏览器与 `web-shell` 运行实测；真实卡死注入与气泡通知、点击托盘“重启界面”的桌面实窗截图验收；加密配置 `--ui-unlock` 交互解锁流程实窗验收；Release / `quick` 构建实测。

## 节点 TLS 握手首包分片与节点页状态列防截断（2027-01-03）

分支 `feat/node-tls-fragment-and-status-col`（基于 `main` `c24c2f2f`），Windows 11 x64，rustc 1.100.1。新增按节点配置、默认关闭的明文代理 TCP TLS 首包分片开关，并修复节点页状态列在显示 UDP 探测徽章时挤压延迟或状态文本的问题：

- **配置模型与校验**：`ProxyProtocol` 新增 `supports_tls_fragment()`（仅 `Socks5` / `Socks4a` / `Http`），`ProxyNode` 新增 `#[serde(default, skip_serializing_if = "std::ops::Not::not")] pub tls_fragment: bool`，`auth_issue()` 拒绝在 `Https`、`Shadowsocks`、`L2tp`、`Pptp` 上开启该选项（返回 `Issue::ProxyTls`）；旧配置缺省加载为 `false`，关闭时不写入序列化输出。
- **引擎首包分片（`TlsFragmentIo`）**：新增 `crates/proxyfilter-engine/src/upstream/tls_fragment.rs`，仅在首个出站写入符合 TLS ClientHello（`0x16 0x03 0x00..=0x04` 且握手类型 `0x01`）时按 `5` 字节记录头 + 短暂异步间隔（默认 `5 ms`）分两次写入，不改动协议字节也不拆分 TLS 记录；统一接入 `chain::connect_route`、`chain::reach_exit`、`vpn::node::connect_route`、`probes.rs` 与 `probes/chain.rs`。在多跳代理链中，前序明文节点开启 `tls_fragment` 后若到达 `HTTPS` 跳，也会在该 `HTTPS` 跳自身的 `tls::connect` 握手前分段（`exit_tls_fragment_flags` / `tunnel_with_tls_fragment`），加密/VPN 跳之后自动复位；未开启时保持裸 `TcpStream` 与 Linux `splice` 零开销路径，并补齐 `mixed/node_tunnel.rs` 与 `probes.rs` 拨号后的 `TCP_NODELAY`。
- **运行时、CLI、界面与 14 语言**：`probes.rs`、`probes/chain.rs` 与 `ip_info` 将 `tls_fragment` 纳入端点指纹/缓存键；`cli_cmd.rs` 增加 `--tls-fragment` 与 JSON 输出字段；节点编辑器仅对明文 TCP 协议显示开关并在切换协议（含 HTTP→HTTPS）时自动重置；节点行显示 `TLS 分片` 徽章；同步 14 种语言 `upstream_auth.json`（统一 LF）。
- **节点页状态列防截断**：`crates/proxyfilter/src/ui/views/proxies/table.rs` 将状态列由固定 `168 px` 改为可随空闲空间伸展的 `Col::grow_by(168., 0.8)`，并在 `natural()` 中计入圆点、间距与可选 UDP 探测徽章宽度；已连通延迟（`Health::Up(_)`）禁止收缩以免被压成 `…`，较长错误状态截断并提供完整悬停提示，且为状态文本与 UDP 徽章生成带分组作用域的唯一元素 ID。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `python -I scripts/gen-third-party-notices.py --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过（0 告警） |
| `cargo clippy --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo test -p proxyfilter-core` | 283 通过，0 失败，1 忽略 |
| `cargo test -p proxyfilter-engine --lib` | 首轮全量 538 通过、4 失败（2 项既有 `windows_wintun`、1 项已修复的 `tls_fragment` 测试竞态、1 项无关的 Windows UDP `10054` `vpn::pptp` 复位）；补齐多跳 `HTTPS` 握手分段后复跑 `upstream::` 32 通过，0 失败（含 `exit_tls_fragment_flags_cover_all_multi_hop_chain_shapes` 与 `socks5_tls_fragment_splits_following_https_hop_client_hello`） |
| `cargo test -p proxyfilter-engine --test mixed_tcp --test proxy_chain --test route_exits --test udp_associate --test node_dns` | 48 通过（23 / 5 / 4 / 0 / 16），0 失败（按约束跳过 `host_engines` 与 `host_strict`）；补齐多跳修复后复跑 `proxy_chain` 4 通过、`proxyfilter --bin proxyfilter --no-default-features core::probes::chain::tests` 2 通过，0 失败 |
| `cargo test -p proxyfilter --bin proxyfilter` | 829 通过，0 失败（含 14 种语言完整性、节点行标记与状态列宽度单测） |
| `cargo test -p proxyfilter --test distribution` | 18 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web` | 通过 |

- **未覆盖**：使用 `dist/test-builds/proxyfilter-tls-fragment.exe` 替换运行中实例后的真实明文 SOCKS5 节点与游戏实测；桌面端节点编辑器开关与节点页状态列实窗截图验收；干净无运行中 TUN 环境下的 2 项 `windows_wintun` 既有测试及 `vpn::pptp` 独立复跑；Linux/macOS 原生编译与测试。

## 高级防护默认跟随规则、节点 UDP/NAT 检测、NDIS/WinDivert 加固与规则页完善（2027-01-02）

分支 `feat/udp-probe-defaults-ndis-rules-ui`（基于 `008f8203`），Windows 11 x64，rustc 1.100.1。在 `008f8203` 四项引擎修复之上，补齐默认防护策略迁移、真实 UDP/Full-Cone 探测、NDIS/WinDivert 稳定性与规则页快捷操作：

- **防护默认值与配置迁移（schema v8）**：`block_non_a_aaaa_dns_over_proxy` 默认改为 `false`（与 `udp_policy = FollowRules` 一致），旧版（`schema_version < 8`）配置自动将 `DropUdp443ToForceTcp` 迁移为 `FollowRules`、将 `block_non_a_aaaa_dns_over_proxy = true` 迁移为 `false`，`schema_version >= 8` 的手动选择保持不变；同步更新 [ADVANCED_PROTECTION.md](ADVANCED_PROTECTION.md) 与 14 种语言说明文案。
- **真实节点 UDP 与 Full-Cone / 对称型 NAT 探测**：新增 `proxyfilter-engine/src/udp_probe.rs`，基于 SOCKS5 `UDP ASSOCIATE` 与 Shadowsocks AEAD 通过两个独立 STUN 目标（并在首目标无响应时尝试次目标、最后回退纯 UDP DNS）验证双向 UDP 转发与映射一致性，接入 `UnifiedCore`、`web/api.rs`、`proxyfilter-web` 及节点列表状态徽章与提示。
- **NDIS 与 WinDivert 稳定性**：`ndis_engine/driver.rs` 采用 `MAX_ADAPTERS = 62`、堆分配批量缓冲（`NDIS_BATCH_MAX = 64`）、RAII `Reader::drop` 恢复网卡模式与事件句柄、纯字符串过滤（`should_capture_adapter`）配合 `rescan` 中的注册表 NDISWAN 检查、网卡变更事件监听与批量收发回退；`windivert_engine` 对 Win32 `1072`/`170` 重试并补全描述、双栈中继端口冲突重试与连续收包错误日志。
- **规则页动作列、直连网卡弹窗、右侧详情栏与 MCBE 模板**：进入规则/节点页延迟静默拉取网卡列表；动作列展示离线/IPv4/断网阻断徽章及节点/代理组/代理链的缓存延迟与 UDP 状态并适当加宽余量；动作切换弹窗支持内联选择 `DirectNic` 与刷新网卡；右侧详情栏补齐启用开关、协议分段切换、置顶/置底、试算此规则预填、移到分组、`+ 选择程序`、目标网卡/代理卡片（含一键测速/测 UDP 与跳转节点页）及显式 `UDP 独立出口` 行；新增 `MC-BE / Xbox 联机` 规则模板；`i18n/tests.rs` 品牌白名单补充 `Minecraft` / `Xbox`，`zh-CN/nodes.json` 统一使用“全锥型 / EIM”，并同步 14 种语言 JSON（统一 LF）。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `python -I scripts/gen-third-party-notices.py --check` | 通过 |
| `cargo clippy -p proxyfilter-core -p proxyfilter-engine -p proxyfilter --all-targets -- -D warnings` | 通过（0 告警） |
| `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo test -p proxyfilter-core` | 262 通过，0 失败 |
| `cargo test -p proxyfilter-engine --lib` | 503 通过（含 `loop_guard::dns_frames`、`ndis_engine::driver`、`udp_probe`），2 忽略，2 失败（均为既有测试 `a_server_on_a_connected_network_needs_no_bypass_route` 与 `own_bypass_ips_override_routed_around_tunnel_and_keep_outbound_guard_active`，因宿主机 `ProxyFiter-TUN` 正在运行） |
| `cargo test -p proxyfilter-engine --test accept_retry --test dns_fakeip --test mixed_tcp --test node_dns --test proxy_chain --test route_exits --test udp_associate --test udp_limits` | 60 通过，0 失败（按隔离约束跳过 `host_engines` 与 `host_strict`） |
| `cargo test -p proxyfilter --bin proxyfilter` | 813 通过，0 失败（含 14 种语言目录完整性检查） |
| `cargo test -p proxyfilter --test distribution` | 17 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web` | 通过（`proxyfilter-web` `clippy --target wasm32-unknown-unknown -- -D warnings` 仍存在既有 `proxyfilter-engine` dead-code 告警，本次未改动） |

- **未覆盖**：用本分支构建产物替换运行中程序后的 CubeCraft Games（NetherNet）与真实节点 UDP 联机实测；管理员权限下真实 WinDivert/NDIS 驱动抓包与 `host_engines`；上述 2 项受运行中 `ProxyFiter-TUN` 影响的既有 `windows_wintun` 测试待在干净环境复跑；Linux/macOS 原生编译与测试；桌面端规则页右侧详情栏与节点 UDP 徽章实窗截图验收。

## UDP:443 QUIC 长包头区分、EIM 子流存活标记、代理出口切换重建与 Wintun 强主机修正（2027-01-02）

分支 `fix/udp-nethernet-and-tun-egress`（基于 `main` `1de5f3be`），Windows 11 x64，rustc 1.100.1。针对实机日志中 `DropUdp443ToForceTcp` 误杀 STUN/DTLS/QQ/NetherNet 非 QUIC UDP:443 流量、物理出口切换后代理 EIM UDP 未重建、EIM 子流淘汰/首包丢弃导致的静默黑洞、Wintun 未启用 `WeakHostReceive` 以及既有旁路路由未纳入 `OWN_BYPASS_IPS` 等根因做四项修复：

- **UDP:443 仅拦截 QUIC 长包头**：`tun/stack.rs` 提供 `looks_like_quic_packet`（`(first & 0xC0) == 0xC0` 且长度 ≥ 5）与 `udp_policy_block_reason_for_payload`，同步接入 `tun/eim.rs`、`mixed/udp/policy.rs`、`transparent/udp.rs`、`windivert_engine.rs`、`windivert_engine/verdict.rs` 与 `windivert_engine/nat.rs`，热重载按 `is_quic` 保留非 QUIC 会话、仅驱逐 QUIC 会话。
- **消除 EIM 子流静默黑洞**：`tun/eim.rs` 新增 `SubflowAlive` / `SubflowAliveGuard` RAII 存活标记，在子流淘汰、中止、解析失败或工作线程退出时自动置 `false`；`tun/stack.rs` 与 `windivert_engine.rs` 在 `try_send` 首包遇到 `Closed` 时自动重建一次传输，仍失败时不写入死会话也不写入 10 秒拒绝缓存。
- **代理 EIM 随物理出口切换重建与安全诊断**：`EimPeer::Socks5` / `Shadowsocks` / `Chain` 在无显式网卡绑定且目标非回环时跟踪 `egress_generation()`，并在 `10049` 或连续 3 次 `10051`/`10065` 后失效缓存并重建；`udp_open_tag` 输出固定事件标签（不泄露错误链或凭据），并新增代理 UDP 连续 ≥ 8 包且 ≥ 6 秒零回包的一次性告警。
- **Wintun `WeakHostReceive` 与旁路记录修正**：`windows_wintun.rs` 仅在自身虚拟网卡设置 `WeakHostReceive = true`，在 `RouteGuard` 中填充 `InterfaceIndex` 并将 `ERROR_OBJECT_ALREADY_EXISTS` 的既有旁路路由纳入 `OWN_BYPASS_IPS`（退出时不删除非本进程创建的路由）；`tun.rs` 启动日志排除回环/未指定地址，准确统计实际安装的旁路路由数。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy -p proxyfilter-engine --lib --tests -- -D warnings` | 通过（0 告警） |
| `cargo test -p proxyfilter-engine --lib` | 495 通过（含复跑通过的 `mixed::udp::tests::quic_443_policy_blocks_quic_and_allows_non_quic_payloads`），2 忽略，2 失败（均为既有测试 `a_server_on_a_connected_network_needs_no_bypass_route` 与 `own_bypass_ips_override_routed_around_tunnel_and_keep_outbound_guard_active`，因宿主机 `ProxyFiter-TUN` 正在运行、`best_route` 命中隧道 `172.31.255.253`） |
| `cargo test -p proxyfilter-engine --test '*'` | 61 通过，0 失败，8 忽略 |

- **未覆盖**：用本分支编译产物替换运行中的 `proxyfilter.exe` 并进入 CubeCraft Games（NetherNet）实机复测；上述 2 项依赖无运行中 TUN 的 `windows_wintun` 既有测试待在干净环境复跑；Linux/macOS 目标编译与测试未在本机执行。

## MCBE / UDP Full-Cone、SOCKS5、TUN 直连与全引擎深度修复（2027-01-01）

分支 `fix/udp-mcbe-socks5-fullcone`（基于 `22e70277`），Windows 11，rustc 1.100.1。根治 MCBE（RakNet / NetherNet）与一般 UDP/WebRTC/游戏应用在 SOCKS5 代理与 TUN 直连下的全链路故障，并同步修复跨引擎共性缺陷：

- **核心与策略去抖**：`CompiledRuleSnapshot` 增加 `lineage_id`、`endpoints_epoch` 与共享原子观测槽（`node_obs` / `chain_obs`），`probes.rs` 仅在观测真实改变路由决策时才 `republish()`；`LoopGuard::LocalCores` 改为监听 `endpoints_epoch`，消除每 30 秒清空全机 UDP 会话及同步重扫进程/套接字表。
- **公共 UDP/TCP 套接字加固与协议规范化**：新增 `udp_socket.rs`（Windows 关闭 `SIO_UDP_CONNRESET` / `SIO_UDP_NETRESET`、全平台 `2 MiB → 1 MiB → 512 KiB` UDP 缓冲阶梯扩容、TCP Keepalive 30s/10s、瞬态错误分类、云 1:1 NAT 私网/未指定 `BND.ADDR` 防 SSRF 安全回退并拒绝跨公网第三方及域名中继、IPv4/IPv6 `UDP ASSOCIATE` 发送 `0.0.0.0:0`/`[::]:0`）；`socks5.rs` 与 `shadowsocks.rs` 统一规范化 `to_canonical()` 与域名大小写/尾点并校验 UDP 最大包长；修复 DNS UDP 与 Windows UDP/PPL（`NtQuerySystemInformation`）进程归属查询。
- **TUN Full-Cone EIM+EIF、直连双槽与 PMTUD**：新增 `tun/eim.rs` 共享 Full-Cone NAT 传输池与无副作用路由指纹热重载保活（含 FakeIP 反向映射随子流淘汰清理与 EIF `Block`/FakeIP 过滤）；直连 `EimPeer::Direct` 拆分 `wan`/`bypass` 双套接字并随出口代次或 `10049`/连续 `10051`/`10065` 自动重建；`windows_egress` 硬件物理口优先并按 `(if_index, luid, next_hop)` 跟踪换网关，`replace_context` 热同步 `/32`/`/128` 旁路路由与 `OWN_BYPASS_IPS`；基于物理出口 `NlMtu` 钳制的 UDP PMTUD（ICMPv4 Type 3 Code 4 / ICMPv6 Type 2 Code 0）；`system_stack` 补齐 IPv6 分片重组与有界 IPv6 扩展头跳过；全协议无物理 IPv6 时降级 IPv6 hop；macOS TUN 动态切网刷新与 `try_recv_with`，Linux 策略路由表冲突探测。
- **WinDivert / NDIS、Mixed UDP、Transparent、WFP、PortForward 与 DNS/FakeIP**：WinDivert/NDIS 补齐出站 IPv4/IPv6 分片重组、NDIS 超 MTU 回包切分（含单层 802.1Q VLAN `1496` MTU）、`UdpFastPath`、`ctx_ptr`/PID/动作隔离与 Full-Cone EIM+EIF；Mixed UDP 扩容 `MAX_FLOWS = 64`、单流 ID 匹配与热重载保活、Proxied EIM+EIF（含 `permits_named_reply` 防域名回退绕过显式 `Block` 及隐私/泄漏检查）；Transparent UDP 补齐三指针策略追踪、单流保活、15s 清理与 `RuleAction::Block` 正确归因；WFP 动态子层自放行本进程非特权端口 `1024..=65535` 入站 UDP（`smoltcp` 回退同样持有），伴随模式剔除重复 `LEAK_WEIGHT` 硬封锁，跳过域名 `Permit` 规则时抑制低优先级重叠 `Block`；PortForward 接入 `loop_guard`、UDP 瞬态容错与 `256` 通道扩容；TCP 半关闭保留尾包与 `mixed/dial.rs` 双栈交错及 4s 单地址超时；`redirect/ne/bridge.rs` 改用 `resolve_direct` 与优雅排空，`ebpf/progs.rs` 扩容 `UDP6_PORTS = 16`；FakeIP 自动绕过 STUN/TURN/NTP/连通性检测域名、真 LRU 保护、`750ms` 多上游对冲及 `dns/node` 满容量 25% 分批淘汰；策略阻断统一归因 `RuleSource::UdpPolicy` 并对非 QUIC UDP:443 附加诊断提示。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 通过（0 告警，含桌面 GPUI 与 `proxyfilter-web`） |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web` | 通过 |
| `python -I scripts/gen-third-party-notices.py --check` | 通过 |
| `cargo test --locked -p proxyfilter-core` | 254 通过，0 失败 |
| `cargo test --locked -p proxyfilter-engine` | 470 单元（2 忽略）+ 61 集成（8 忽略）通过，0 失败 |
| `cargo test --locked -p proxyfilter --no-default-features` | 210 单元 + 17 `distribution` 通过，0 失败 |

注：终验首跑时 `mixed::udp::tests::a_quic_site_goes_to_the_proxy_by_name_and_answers_from_the_address` 因默认 `Block` 下域名流回退误调 `permits_eif_reply` 失败，已拆出 `Policy::permits_named_reply` 并复跑 `fmt`、`clippy -p proxyfilter-engine --all-targets --no-default-features -- -D warnings`、`mixed::udp`（16/16）及 `udp_associate`（16/16）全部通过。

- **未覆盖**：管理员权限下用新版构建替换旧版 `proxyfilter.exe` 后的真实 Wintun/WinDivert/NDIS 驱动抓包与 MCBE（RakNet/NetherNet）端到端联机实测（本机旧配置需将 `quic_policy` 设为 `FollowRules` 并启用含 Xbox/GamingServices 进程的 `MC-BE` 规则）；Linux/macOS 原生交叉编译与单元测试（本机无对应 C 交叉编译器，已通过静态逐行审计与 `cfg` 隔离检查）；桌面端实窗截图验收。

## Windows TUN 出站防冲突、动态出口跟踪与策略日志增强（2027-01-01）

基于 `main` `1753d1d2`，Windows 11，rustc 1.100.1。排查本机 `ProxyFiter-TUN` 与 `ProxifierDrv` 并存时 `00:27:24` 连上 `WLAN`（`ifIndex=22`，metric `1`）后出现的全量 `os error 10049`（`WSAEADDRNOTAVAIL`）、运行中切网不跟随、旧配置遗留 `quic_policy = DropUdp443ToForceTcp` 导致的 UDP:443 拦截与策略/DNS 日志缺少明细问题。改动：新增 [windows_egress.rs](../crates/proxyfilter-engine/src/tun/windows_egress.rs)（`NotifyRouteChange2` / `NotifyUnicastIpAddressChange` + 2s TTL 兜底追踪活跃物理出口，未绑定出站套接字绑定首选单播源 IP，遇 `10049` 自动失效并重试一次）、`RouteGuard::retarget_bypass` 跟随切换 `/32`/`/128` 绕过路由、`udp_policy_block_reason` 明确日志策略名、`dns-guard` 日志附加进程名，并在 `DnsAndLeakConfig::default().exempt_process_names` 补齐 `verge-mihomo.exe`。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo test --locked -p proxyfilter-core` | 251 通过，0 失败 |
| `cargo test --locked -p proxyfilter-engine` | 390 单元 + 54 集成通过，8+2 忽略；1 项既有单元 `a_server_on_a_connected_network_needs_no_bypass_route` 因宿主机 `ProxyFiter-TUN` 正在运行（`best_route(8.8.8.8)` 返回隧道 `0.0.0.0`）失败，未改动该测试 |
| `cargo test --locked -p proxyfilter --no-default-features` | 207 通过，1 失败（`core::tests::ports::one_port_listens_on_every_address_it_names` 在 `ports.rs:43` 返回 `Os 10061 ConnectionRefused`，未改动端口监听代码与该测试；其集成测试未续跑） |
| `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo check --locked -p proxyfilter` | 通过（桌面 GPUI 编译检查通过） |

- **合入前复查补的两处**：刷新出口时把 `0.0.0.0/1`、`128.0.0.0/1` 这类分半默认路由也算进去（否则第三方 VPN 的出站会在 2 秒后改走物理网卡）；同一网卡换网络（网关变、接口号不变）时也重指 `/32`、`/128` 绕过路由。单元测试见 `windows_egress_tests.rs` 与 `windows_wintun.rs`，实机切网与 VPN 并存仍未验。
- **本机对照实测（Python，未改系统设置与用户配置）**：在 `ProxyFiter-TUN` 与 `ProxifierDrv` 同时运行下，未绑定 TCP 仅设 `IP_UNICAST_IF`（`14`/`22`）连接 `223.5.5.5:53` 或 `8.8.8.8:53` 必报 `10049`；同时 `bind` 物理网卡首选单播 IP 后均直连物理网卡并收到完整 DNS 应答。
- **未覆盖**：管理员权限下用新版可执行文件重启实机 `ProxyFiter-TUN` 与真实 `ProxifierDrv` 联调抓包、运行中拔插网线/切换 Wi-Fi 实测 `retarget_bypass`、真实 IPv6 默认出口切换与 `proxyfilter` 桌面端实窗回归。

## Windows 7 带浏览器的安装包（2026-12-30）

分支 `feat/win7-bundled-browser`。新增 `installer/build-win7-setup.sh`（x86、x64），内置 Supermium 150.0.7871.323；打包流程在列出文件前用 `installer/check-win7-browser.ps1` 在 `windows-latest`（Server 2025）上各装一遍：程序打开内置浏览器、界面画出来、浏览器访问不了外部地址、独立端口转发 HTTP 与 SOCKS5、运行中静默卸载无残留。

- **构建机上发现并绕开的问题。** 内置浏览器开着沙箱时页面不加载（Server 2022 与 2025 都是），因此固定带 `--no-sandbox`。64 位版在 Server 2025 上约一半的启动里页面进程崩溃（32 位与 Server 2022 上未见），只用 WebAssembly 基线编译器（`--js-flags=--liftoff-only`）后连续 30 次未崩；检查脚本每个安装包启动页面 5 次。
- **32 位。** 另在 Wine 的 32 位 Windows 7 模式下启动过 x86 程序：网页端口可访问，HTTP、SOCKS5 经代理端口转发成功。
- **未覆盖。** 真实 Windows 7/8.1（含沙箱和 SwiftShader 在其上的表现）、32 位 Windows 上的内置浏览器、TUN / WinDivert / NDIS 驱动模式。

## Windows 分流性能与切换生命周期（2026-12-30）

分支 `fix/windows-engine-perf`（PR #137，草稿，基于 `main` `c1335e36`），Windows 11，rustc 1.100.1。内容：Windows TUN 默认改由内核 System Stack 终止 TCP（`tun/system_stack.rs` + `tun/nat_table.rs`，失败回退修复后的 `smoltcp`）、Wintun 8 MiB 环零拷贝与 `NlMtu` 同步、事件唤醒门控、默认 MTU 9000 与缓冲预设调整；WinDivert 批量收发、回环过滤、RFC 1624 增量校验和、读锁原地址查询与多线程中继；独占抓包引擎切换先停旧再启新（失败回滚重启旧引擎）、WFP 动态子层唯一 GUID、`OutboundScope` 代次保护、驱动库进程缓存与退出卸载、NDIS 句柄与缓冲复用；`before_dial` 快速路径、`PID_CACHE` TTL、UDP 批量归属查询与上游流拆分去 `BiLock`。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings`、`cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings` | 通过（0 告警） |
| `cargo check --locked -p proxyfilter-engine --no-default-features`、`--all-targets --all-features` | 通过 |
| `cargo test -p proxyfilter-core` | 237 通过，0 失败 |
| `cargo test -p proxyfilter-engine` | 390 单元（2 忽略）+ 56 集成通过，0 失败 |
| `cargo test -p proxyfilter --no-default-features` | 203 单元 + 15 集成通过，0 失败 |
| `cargo test --locked --workspace --no-default-features`、`cargo test --doc --locked --workspace --no-default-features` | 通过（本地未装 `cargo-nextest`，用 `cargo test` 等价运行） |
| `node --test site/test/*.test.js` 与 `site/build.sh` | 23 通过，0 失败；站点构建成功 |
| `installer/unix/check.sh` | 前 33 行 `bash -n` 语法与版本 preflight 检查通过；内部 Python 用 `['bash', ...]` 子进程在 Windows 上固定命中 `System32\bash.exe`（WSL）而非 MSYS bash 返回 127（Windows 环境限制，CI Ubuntu 由 PR 检查实跑） |

- **未覆盖**：管理员权限下的真实 Wintun/WinDivert/NDIS 驱动加载、端到端吞吐与连接建立延迟对比 mihomo 基准（宿主改路由/装驱动的测试在本地按设计 `#[ignore]`）；TUN 设置模态框的新文案未做实窗截图验收；Linux/macOS 平台未在本机交叉编译验证。

## Windows 便携版进发布文件（2026-12-29）

分支 `feat/windows-portable-downloads`。发布文件从 19 个增到 27 个：x64、ARM64、Windows 7 x64/x86 的便携 `.zip` 和单文件 `.exe`。便携副本应用内更新改回下载单文件版，Windows 7 版只下载自己的 `windows7-*-web-portable.exe`。

- **检查方式。** 本机只跑了 `cargo fmt --all -- --check` 和网页测试；编译、单元测试以 PR 上的检查为准，打包与文件清单以本分支手动 `build` 运行为准。
- **未覆盖。** 单文件版没有在真实的 Windows 上运行过；便携副本的应用内更新只有单元测试。

## 驱动拦截说明与 NDIS 先装后切（2026-12-29）

分支 `feat/policy-ndis-spinner`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace`（默认特性与 `--no-default-features`） | 1531 / 963 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web`、Windows 交叉 Clippy（`x86_64-pc-windows-gnu`） | 通过，只证明能编译 |

- **界面（Linux，Xvfb，临时改代码假装 Windows，未提交）。** 看过原因弹窗、NDIS 安装确认框、安装过程和切换时的旋转图标。
- **未覆盖。** 提交时没有任何一台 Windows 实机跑过这些改动；PF1037 在用户电脑上的实际原因还没有拿到错误码；内存完整性关闭后重启的效果没有验证。

## 安装终端与发行版支持（2026-12-29）

分支 `feat/install-console`（PR #125）。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace`（默认特性与 `--no-default-features`） | 1514 / 948 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web`、Windows 交叉 Clippy（`x86_64-pc-windows-gnu`） | 通过，只证明能编译 |
| `Install check` 工作流，发行版容器实装 | apt（Debian）、dnf（Fedora）、yum（Amazon Linux 2）、pacman（Arch，先 `pacman -Sy`）、zypper（openSUSE Tumbleweed）、apk（Alpine）、xbps（Void，先更新 xbps）都装上 `iproute2` 与 `nftables` |
| `Install check` 工作流，Windows 驱动下载脚本 | GitHub 的 Windows 机器上 wintun、WinDivert、WinpkFilter（x64）下载并通过 SHA-256 |

- **界面实测（Linux，Xvfb，root）。** apt 实装成功时输出逐行出现；用假的 `apt-get` 模拟锁被占用，框里保留完整报错、可复制和重试。没有 pkexec 的情形用临时开关模拟。
- **未覆盖。** emerge、eopkg 没有实装；Windows 的确认框和终端框没有实机看过；ARM64 和 x86 的驱动下载没跑；容器里不测 `modprobe tun`。

## 缺组件时弹窗安装，注入库内置（2026-12-29）

分支 `feat/engine-install-prompts`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace`（默认特性与 `--no-default-features`）、`preload_hook` | 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web`、Windows 交叉 Clippy（`x86_64-pc-windows-gnu`） | 通过，只证明能编译 |

- **界面实测（Linux，Xvfb，root）。** 缺 `iproute2` 时 TUN、nftables、网关三种模式有“安装”按钮；点开确认框、按“安装”后 apt 装上，六种模式全部变为就绪。普通 `cargo build` 下进程注入直接可用。
- **未覆盖。** Windows 实机：驱动下载脚本没有运行过，只用三个架构的 WinpkFilter 安装包地址核对过 SHA-256；Windows 弹窗是临时改代码模拟看的。没有 pkexec 授权框的实测。

## 引擎页重排与模式图标（2026-12-28）

分支 `feat/engine-page-cleanup`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace`（默认特性与 `--no-default-features`） | 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web`、Windows 交叉 Clippy（`x86_64-pc-windows-gnu`） | 通过，只证明能编译 |

- **界面实测（Linux，Xvfb，软件渲染）。** 深浅主题、1100 与 640 宽看过引擎页和规则页的快速切换菜单。Windows 与 macOS 的模式列表是临时改代码模拟的（未提交），不是实机。
- **未覆盖。** Windows、macOS 实窗；阿拉伯语和希伯来语的新短文案排版。

## 连接记录优先显示域名（2026-12-28）

分支 `fix/connection-host-names`，基于 `main` 的 `ec7c1fc`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test --locked --workspace` | 通过，0 失败 |
| `scripts/netns/run-all.sh` | 通过 |

- **界面实测（Linux，TUN，Xvfb，网络命名空间，没有任何域名规则）：** HTTPS 和 HTTP 连接的目标显示域名，详情里带 IP；服务器先开口的端口仍显示 IP，客户端收到问候用了约 4 ms；非 QUIC 的 UDP 显示 IP。
- **未覆盖。** Windows 实机（TUN、WinDivert、NDIS、进程注入）、真实浏览器的 QUIC 与 ECH。

## Linux 进程注入与局域网网关（2026-12-28）

分支 `feat/linux-inject-gateway`，Ubuntu 24.04（云端容器，内核没开 IPv6）。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test --locked --workspace` | 通过，0 失败 |
| `scripts/netns/run-all.sh`（含新增 `preload_hook`、`gateway_netns`） | 通过；IPv6 路径在本机跳过 |

- **进程注入**（`preload_hook`，不需要 root）：被预加载的测试程序和它的子进程连向无法直达的文档地址，经假 SOCKS5 节点返回；阻断规则生效；引擎没运行时拒绝启动。另用真 `curl` 走 `proxyfilter run` 按规则进了代理，连接记录写明进程 `curl`；真 `gh`（Go）被拒绝启动。
- **局域网网关**（`gateway_netns`，三段网络命名空间，网关侧关闭 IP 转发）：设备的 TCP、UDP 经网关到达服务器，代理规则和按设备阻断生效；网关自己的流量和发给网关的流量不受接管；停止后表和路由消失，设备连不通；上次残留的规则在再次启动时被清掉。
- **未覆盖。** 真实局域网设备和交换机、网关机器开着防火墙或 Docker 的环境、ARM64。

## 出口测试写明走向，模式启动失败说清原因（2026-12-28）

分支 `claude/exit-check-route`，基于 `main` 的 `0a2ad9a`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace` | 1521 通过，0 失败 |
| `cargo test --locked --workspace --no-default-features` | 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web`、Windows 交叉 Clippy（`x86_64-pc-windows-gnu`） | 通过，只证明能编译 |

**界面实测（Linux，Xvfb，软件渲染）。** 检测网站用本机假服务器代替：第一个网站不回应时由下一个给出 IP；默认走 SOCKS5 节点时显示节点名；节点不回应时报超时并写明节点。缺 `iproute2` 的两个模式开关置灰。

**未覆盖。** Windows 实机（包括 WFP 内核重定向缺驱动时的开关和 PF1052、PF1053 提示）、真实公网下三个检测网站的回复。

## 主题色默认蓝色并可自选（2026-12-27）

分支 `feat/accent-choice`，已合入 `main` 的 `b7cb570`。Ubuntu 24.04，rustc 1.100.1。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test --locked --workspace` | 通过，0 失败 |
| `cargo check --locked --target wasm32-unknown-unknown -p proxyfilter-web` | 通过，只证明能编译 |

**界面实测（Linux，Xvfb + openbox，软件渲染）。** 新设备首次启动页默认蓝色；切深色、选绿色立即生效，重启后保留。没有 `accent` 键的旧设置在系统强调色设为灰色时仍是蓝色，选“跟随系统”才变灰。德语 620×520 窄窗口下色块行没有越界。绿色主题色下“代理”曲线色与“直连”的青色几乎分不清，改为代理曲线保持蓝色。

**未覆盖。** Windows 与 macOS 实窗；网页控制台页面没有在浏览器里看过。

## 补齐 14 种界面语言（2026-12-24）

分支 `claude/more-languages`，基于 `main` 的 `66cbf9f`。语言与从右往左的处理见[本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md)。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace` | 1230 通过，0 失败 |
| `cargo test --locked --workspace --no-default-features` | 751 通过，0 失败 |
| Windows 交叉 Clippy（`x86_64-pc-windows-gnu`，全部目标） | 通过，只证明能编译 |
| `makensis` 编译安装脚本 | 通过 |

**界面实测（Linux，Xvfb，软件渲染）。** 14 种语言在 1200×800 下看过九个页面；英、德、俄、法、西、希伯来语另看了 760×540；语言菜单、首次启动页、规则编辑页抽查。修掉的问题：分段控件和主题选项在窄窗口超出边界、语言菜单在矮窗口被切、几处短标签显示不全、希伯来语和阿拉伯语的长段落换行与括号方向。

**未覆盖。** Windows 与 macOS 上没有实窗看过任何新语言；十种新译文没有经母语使用者校对；弹窗只抽查了一部分；从右往左的布局镜像没有做。

## 托盘释放内存与窄窗口溢出（2026-12-24）

分支 `claude/idle-memory`，基于 `main` 的 `96764c9`。内存数字见[安装、开机启动与内存](INSTALL_STARTUP_AND_MEMORY.md)。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`（默认特性与 `--no-default-features`） | 通过 |
| `cargo test --locked --workspace` | 1224 通过，0 失败（8 项需要特权，按设计忽略） |
| `cargo test --locked --workspace --no-default-features` | 749 通过，0 失败 |
| Windows 交叉 Clippy（`x86_64-pc-windows-gnu`，全部目标） | 通过，只证明能编译 |
| Windows 测试机：托盘开关 3 次、移动和最大化后再缩托盘 | 通过，位置与最大化状态不变 |
| Linux X11 托盘开关 12 次、托盘菜单退出；sway（Wayland）托盘开关 3 次 | 通过 |

**界面实测（Linux，Xvfb + openbox，软件渲染）。** 用超长节点名、代理组名、规则名、程序名和 37 条规则，在 760×540 与 1360×860、深浅主题、中英日三种语言下看过九个页面、小工具各子页和主要编辑框。修掉的问题：指标卡在窄窗口截断说明、分流拓扑右侧被切、规则动作标签和节点名称被直接切掉、代理端口说明压到按钮下面、端口占用表看不到端口号、状态栏和日文侧栏文字被切。

**未覆盖。** 带独立显卡驱动的真实 Windows 10/11 桌面、macOS（这次没有改它的托盘行为）、繁体中文界面逐页查看。

## 再排查一轮（2026-12-23）

分支 `claude/remaining-issues`，已合入 `main` 的 `f4f3d44`。Ubuntu 24.04 容器，内核 6.18，rustc 1.97.0。IPv6 用 Ubuntu 6.8 内核的虚拟机。

| 用真实程序测的内容 | 修复前不符合 | 修复后不符合 |
| --- | --- | --- |
| TUN、nftables、eBPF、指定网卡，IPv4 各 50 项 | 0 | 0 |
| 同样四种，IPv6 各 50 项（内核 6.8） | eBPF 启动失败，39 项不符合；其余 0 | 0 |
| 指定网卡模式同时有代理、阻断规则、默认阻断、优先级（3 组） | 3 | 0 |
| 代理端口的客户端只提交 IP（14 项） | 11 | 0 |
| 运行中切换引擎，12 种切换后查故障转移 | 5 | 0 |
| 强制结束后重启，四种引擎 | 0 | 0 |
| Windows：TUN 10 项（CI 机器） | 未测 | 0 |
| Windows：WinDivert 10 项（CI 机器，防火墙开启） | 4 | 0 |
| Windows：WFP 防火墙 6 项（CI 机器） | 只写程序名的规则和默认阻断原来不生效 | 0 |

- **界面**：全部页面和弹窗在 Xvfb + xfwm4 下看过深浅主题。所有弹窗改为 `Esc` 关闭；TUN 设置和粘贴导入有改动时，点弹窗外不再丢弃。
- **异常输入**：16 种错误配置都给出对应说明。带空格、斜杠、中文或过长的 TUN 网卡名在 Linux 上改成系统接受的名字。
- **未覆盖**：Windows 和 macOS 的 IPv6，桌面版 Windows 10/11 和 macOS 的窗口操作。

## 暂停排序和认程序（2026-12-24）

分支 `claude/argus-hover-sort`，基于 `main` 的 `7d9da87`。Ubuntu 24.04，4 核，rustc 1.97.0。改了什么见 [Argus 界面对照表](archive/ARGUS_UI_REVIEW.md#第二轮暂停排序和认程序2026-12-24)。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings`，默认特性与 `--no-default-features` | 通过 |
| `cargo test --locked --workspace` | 1222 通过，0 失败（8 项需要特权，按设计忽略） |
| `cargo test --locked --workspace --no-default-features` | 749 通过，0 失败 |
| Windows 交叉 Clippy（`x86_64-pc-windows-gnu`，全部目标） | 通过，只证明能编译 |
| macOS 类型检查（`x86_64-apple-darwin`，rustc 1.100.1，C 编译器用替身） | 通过，只证明能编译 |

**真实窗口实测（Linux X11，Xvfb + openbox，软件渲染，1360×860 屏幕）。** 流量来自本机回环地址上的演示程序，程序名称来自临时目录里的演示桌面项。

- 连接页按下行速度排序：指针停在表头或行上时行位置不变、数字照常刷新；直接移出窗口后恢复排序（改之前会一直停在暂停）。按程序分组、行右键菜单同样验证过。
- 端口占用开自动刷新：指针在表上时行不动，新连接排在后面；移开后归位。
- 选程序弹窗：友好名、个数、按名称和流量排序。深浅主题各看过连接页。

**未覆盖。** 没有在真实的 Windows 和 macOS 桌面上看过。Windows 读版本信息只有一条在 CI 的 Windows 机器上跑的单元测试；macOS 读应用包名称没有运行过。

## 对照 Argus 改界面（2026-12-23）

分支 `claude/argus-look`，已合入 `main` 的 `46e192f`。Ubuntu 24.04，4 核，rustc 1.97.0。改了什么、哪些没做见 [Argus 界面对照表](archive/ARGUS_UI_REVIEW.md)。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings`，默认特性与 `--no-default-features` | 通过 |
| `cargo test --locked --workspace` | 1212 通过，0 失败（需要特权的几项按设计忽略） |
| `cargo test --locked --workspace --no-default-features` | 748 通过，0 失败 |
| Windows 交叉 Clippy（`x86_64-pc-windows-gnu`，全部目标） | 通过，只证明能编译 |

**真实窗口实测（Linux X11，Xvfb + openbox，软件渲染，1360×860 屏幕）。** 数据目录是临时目录，节点和规则是编的，流量来自本机回环地址上的演示程序。

- 九个页面深浅主题各截一遍；连接、规则、代理、端口、设置和总览另在 760×540、900×780 看过；侧栏导航、英文、日文、125% 缩放各看过一遍。
- 连接页：三种视图、展开收起、表头排序和筛选、右键菜单、点行看详情、`Shift` 连选、`Ctrl+A`、`Esc`、方向键、竖线多词搜索、按住 `Ctrl` 暂停。
- 拖列边和详情面板边缘改宽，双击恢复；关掉程序再开，列宽、排序、视图和面板宽度都还在。
- 设置页搜索、滚动时分类高亮、日志和关于；快捷键一览。

**未覆盖。**

- 没有在真实的 Windows 和 macOS 桌面上看过这版界面。macOS 只挪了红绿灯的位置来对齐 48 高的标题栏，没有实机确认。
- 导出 CSV 的内容有单元测试；这台机器没有桌面门户，保存窗口打不开，只看到了失败提示，没有走完真实保存。
- Wayland、多显示器、混合缩放、触摸板和读屏器没有复测。

## 选择程序弹窗（2026-12-23）

分支 `claude/program-picker`，已合入 `main` 的 `3582f5f`。Ubuntu 24.04，4 核，rustc 1.97.0。行为说明见[规则页](RULES_PAGE.md#选择程序弹窗)。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings`，默认特性与 `--no-default-features` | 通过 |
| `cargo test --locked --workspace` | 1156 通过，0 失败（8 项需要特权，按设计忽略） |
| `cargo test --locked --workspace --no-default-features` | 726 通过，0 失败 |
| Windows 交叉 Clippy（`x86_64-pc-windows-gnu`，全部目标） | 通过 |
| macOS 交叉类型检查（`aarch64-apple-darwin`，全部目标，Metal 着色器用空文件代替） | 通过，只证明能编译 |

**真实窗口实测（Linux X11，Xvfb + xfwm4，软件渲染）。** 数据目录是临时目录，程序是自制的演示程序：一个带窗口的主程序、两个同目录辅助程序、两个系统程序。

- 拖到窗口上出现方框，本窗口退到后面，松手后回来并列出 5 个程序，前 3 个默认勾选；只点一下给出用法提示；拖到桌面或本窗口有说明；拖动中按 `Esc`（按住 50 毫秒以上）只取消拖动，弹窗还在。
- 文件夹：手输路径、系统文件夹选择器、超出上限的提示。连接：右键打开文件位置（Thunar 选中该文件）、勾选同一文件夹、勾选程序的所有连接、用所选程序建规则。
- 从编辑器加入草稿，从工具栏直接建阻断规则。
- 四个标签共用已选清单，`Shift` 连选，深浅主题，英文界面在 760×540 下底部按钮不遮挡列表。
- Wayland（Weston）：拖动按钮停用，窗口标签说明原因，其余标签可用。

**Windows 部分在 Wine 9.0 里运行过。** 把 `window_pick/win32.rs` 和进程树代码原样编进一个小程序：能找到指针下的窗口、画出方框，并把同目录辅助程序和别处的程序分对。完整界面没有在 Wine 里运行。

**未覆盖。** 没有在真实的 Windows 和 macOS 桌面上拖过窗口，也没有测多显示器、混合缩放、商店应用、管理员程序、XPC 服务；逐项列在[长期审计清单](REAL_DEVICE_TESTING.md)。没有在 GNOME、KDE 真机上测。

## 服务与无头实例控制通道 IPC（2026-12-20）

分支 `feat/service-ipc`（基于检查点 `d04c0e3` 完成编译、lint 修复与验证）。测试全部使用临时目录、独立命名管道与回环端口，未安装或操作真实 Windows 服务及宿主配置。

| 检查 / 测试 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`git diff --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -j 4 -- -D warnings` | 通过（修复了 `limits.rs` 中仅 Unix/测试调用的 `flows_for_soft_limit` 与 `ipc::tests::TestEndpoint::dir` 的 Windows `dead_code`，补齐 `ui/remote.rs` 缺失的 `ControlExt` / `Disableable` 导入，移除未使用的 `bind_failed` / `connecting` 目录键） |
| `cargo clippy --locked --workspace --all-targets --no-default-features -j 4 -- -D warnings` | 通过（为 `ipc::Failure::Remote::code` 与 `Failure::code` 补齐 `#[cfg_attr(not(feature = "desktop"), allow(dead_code))]`） |
| `cargo test --locked --workspace --no-default-features -j 4` | 473 通过，0 失败（`proxyfilter` bin 102、`distribution` 9、`proxyfilter-core` 120、`proxyfilter-engine` lib 206、集成测试 `mixed_tcp` 19 / `proxy_chain` 4 / `udp_associate` 9 / `udp_limits` 4 / `redirect_netns` 0 / `route_exits` 0；含协议编解码边界、命名管道 SDDL 与实测 DACL、首实例防抢注、并发客户端、并发上限 `PF5212`、静默/截断连接、panic 隔离、核心命令/重载/方案/日志/连接/命中/关闭、退出码与四语目录校验及 `help_names_the_bundled_agent_guide_in_every_locale`） |
| `cargo test --locked -p proxyfilter --bins -j 4` | 473 通过，0 失败（含 `help_names_the_bundled_agent_guide_in_every_locale`、`all_window_and_command_line_copy_uses_catalogs`、`i18n::ipc::catalog_pairs_are_complete` 与 `ipc::tests`） |
| Linux 交叉 Clippy（`x86_64-unknown-linux-musl`，`proxyfilter-core` + `proxyfilter-engine` `--all-targets --no-default-features -D warnings`） | 通过（0 警告） |
| macOS 交叉 Clippy（`aarch64-apple-darwin`，同参数） | IPC 模块无错误无警告；仅在既有 `crates/proxyfilter-engine/src/transparent/serve.rs:14` 的 `tcp_accept_loop` 触发 `dead_code`（未在本分支改动） |

**未覆盖与诚实限制**：

- 本机 WSL `kali-linux` 当前未安装 `cargo` / `rustc` / `rustup`，因此 Unix 域套接字的运行时测试（`0600` 权限、父目录校验、陈旧 socket 清理、活实例保护、`SO_PEERCRED` / `getpeereid` 对端 UID 校验）本轮仅完成 Linux / macOS 交叉 Clippy，未做 Unix 运行时实测。
- 真实 Windows Session 0 系统服务与交互式桌面会话之间的跨会话联调尚未实测；保护型 DACL 故意仅授权 `SYSTEM`、`Administrators` 与当前进程所有者，非管理员交互会话连接 `LocalSystem` 服务管道将被拒绝（`PF5205`）。
- 桌面端远程控制窗口仅通过编译与静态/单元测试，未做真实双进程窗口截图交互验收。

## 上游代理认证、TLS 与多协议（2026-12-20）

分支 `feat/upstream-protocols`（基于检查点 `58221af` 继续完成）。Windows，rustc 1.99.0 / cargo 1.99.0，构建目录 `C:\pf-target-upstream`，`-j 4`。所有网络测试仅使用回环地址与临时端口，不修改宿主路由、DNS、系统代理或驱动。

| 检查 / 测试 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --workspace --all-targets -j 4 -- -D warnings` | 通过（随后仅改测试并复跑 `proxyfilter-core`、`proxyfilter-engine` 严格 Clippy 均通过） |
| `cargo test --locked --workspace --no-default-features -j 4` | 通过：`proxyfilter` 90/90、`distribution` 9/9、`proxyfilter-core` 122/122、`proxyfilter-engine` 库 197/197、`mixed_tcp` 19/19、`proxy_chain` 4/4、`udp_associate` 9/9、`udp_limits` 4/4 |
| `cargo test --locked -p proxyfilter-engine -j 4` | 通过（库 197、集成测试 19 + 4 + 9 + 4，`redirect_netns` 与 `route_exits` 在 Windows 上为 0 项） |
| `cargo test --locked -p proxyfilter-core -j 4` | 通过（122/122） |
| `git diff --check` | 通过 |

回环模拟测试位于 `crates/proxyfilter-engine/src/upstream/tests.rs`，覆盖：SOCKS5 RFC 1929 正确/错误密码及服务端选无认证时不发凭据、SOCKS4a 域名与用户标识（含拒绝 IPv6 与错误脱敏）、HTTP Basic 认证与 407 脱敏及首包保留、HTTPS（`rustls` + 测试根证书校验 SNI、域名不匹配拒绝、未信任证书默认拒绝、显式 `tls_skip_verify` 放行）、Shadowsocks AEAD TCP（三种加密方式跨分片回显与错误密码拒绝）、Shadowsocks AEAD UDP（收发与篡改丢弃）以及 `HTTPS -> SOCKS5 -> Shadowsocks` 混合协议代理链。

**未覆盖。** 未对接真实第三方 HTTPS 代理或 Shadowsocks 服务器；未在桌面模式启动实窗或运行默认桌面特性测试（仅用全目标 Clippy 覆盖桌面代码编译，并由无窗口测试验证 4 语种 `upstream_auth` 与字面量守卫）；未实现操作系统凭据库或配置文件静态加密；未运行特权 `redirect_netns`、`route_exits` 与 WinDivert 驱动实测。

## Linux 数据面实测

2026-12-19，基于 `main` 的 `5804241` 加三端一致性修改。Ubuntu 24.04.5，内核 6.18.44，4 核，rustc 1.97.0。全部在临时网络命名空间里运行，宿主路由、防火墙和 DNS 不变。

**怎么跑。** 一条命令：`scripts/netns/run-all.sh`。它以当前用户编译 `redirect_netns`、`route_exits` 和 `gateway_netns` 三个测试，再用 `sudo` 分别交给 [redirect-test.sh](../scripts/netns/redirect-test.sh)、[route-exits.sh](../scripts/netns/route-exits.sh) 和 [gateway-test.sh](../scripts/netns/gateway-test.sh)；之前先跑不需要 root 的 `preload_hook`。需要 `python3`、`iproute2`、`nftables`，内核支持 TUN、nftables 和 cgroup v2 BPF 钩子。`PR Full Check`（需 `run-ci` 标签、定时或手动触发）里的 `Full Linux data plane` 任务在 `ubuntu-24.04` 上跑同一条命令。

**出口实测（[route_exits](../crates/proxyfilter-engine/tests/route_exits.rs)）。** 应用侧命名空间有两块网卡：`veth-a`（默认路由）和 `veth-b`（第二条默认路由，度量更高）。服务器 `100.64.0.5` 在另一个命名空间，回报它看到的来源地址；两个假 SOCKS5 代理 A（只有 TCP）和 B（TCP 和 UDP）记下每个转发目标。应用是改名复制的 Python 解释器。代理进程单独运行，**没有任何规则豁免它**，引擎必须自己认出本机代理内核，否则会回环。每种模式核对 14 项：

| 用例 | 期望出口 |
| --- | --- |
| 默认规则、其他程序访问 7006 | 直连（`veth-a`） |
| 端口 7001 / 7002 | 代理 A / 代理 B |
| 端口 7004 | 链：先 A 再 B |
| 端口 7005 | 第二块网卡 `veth-b` |
| 程序 `procb` 访问 7006 | 代理 B（程序加端口规则） |
| 端口 7003、程序 `python3`（TCP 和 UDP） | 拦截 |
| UDP 默认、UDP 7002 | 直连、代理 B |
| UDP 7001 | 拦截（A 不支持 UDP，不降级直连） |

分流用例另查 TCP 与 UDP 走不同节点和网卡：`udp_action` 指向另一节点、直连一侧绑第二网卡、`udp_egress` 两种取值，以及 UDP 自适应组。它们用两块网卡都能到达的第三个代理 R（`exit_server.py --socks`，记录引擎连接它时的来源地址）区分代理跳走了哪块网卡。加上这 12 项后五种模式各 28 项、共 140 项全部通过。

Mixed、TUN、nftables、eBPF、DirectNic 五种模式 70 项全部通过，总连接数在正常范围，没有回环。另把 `/dev/net/tun` 遮掉后 DirectNic 自动改用 eBPF 重定向，按程序的第二网卡规则同样通过。`redirect_netns` 两项（nftables、eBPF 的按程序拦截、热替换、停止后还原、二次启动）通过。

**连接速度。** 用改名的解释器连续新建 TCP 连接并持有一定数量的已打开套接字，测每秒新建数：

| 模式 | 持有 0 个 | 持有 1000 个 | 持有 4000 个 | 修改前（0 / 4000） |
| --- | --- | --- | --- | --- |
| TUN | 1676 | 652 | 190 | 494 / 35 |
| nftables | 2512 | 605 | 148 | 684 / 51 |

eBPF 进程号由钩子给出，约每秒 4600 个，不受持有数影响。查进程表的耗时仍随系统套接字数增长（100、1000、5000 个时单次约 2、7、30 毫秒），但改成后台按批查询后不再挡住其他连接。

**同目标并发。** 修改前，Mixed 对同一外部网站 5 秒内第 41 个隧道起一律拒绝；现在只统计指向本机的连接，外部网站不再受限。

**记录勘误。** 本文“三端 TUN 与按应用分流”一节写 macOS 只做了交叉编译，后来 macOS 26.2 实机已验证 TUN 直连与逐应用归属（见[引擎和平台支持](ENGINES_AND_ROUTING.md#引擎和平台支持)）。同节提到 TUN 在协议栈线程同步查进程表，现已改为后台查询。

**未覆盖。** IPv6 数据面不在自动测试里（虚拟机实测见[再排查一轮](#再排查一轮2026-12-23)）；macOS pf 不接管 root 进程，界面已说明。Windows 与 macOS 的同类检查见下面的 `host_engines`。

## 版本 0.01 本地验收

2026-12-17，基于 `d0b5c1d` 的本地工作区。产品版本 **0.01**，三项 Cargo 工作区版本 **0.0.1**，Windows 数字资源 **0.0.1.0**。桌面和无窗口测试集有重叠，分别列出。所有测试使用合成数据、独立目录或回环通信。仅在 Cargo 构建目录编译，未调用分发打包、签名、上传或远程工作流。

| 环境 | 测试和检查 |
| --- | --- |
| Windows 11 Pro 10.0.26300 x64，Rust / Cargo 1.99.0 MSVC | 默认桌面 714 项，无窗口 376 项，引擎全特性 192 项，内嵌驱动引擎库 160 项，均通过。工作区全目标 `cargo check --all-targets` 与默认、无窗口严格 Clippy 通过；引擎默认特性和全特性检查通过。没有加载驱动 |
| Linux x64，WSL2 Kali，内核 6.18.58.1，Rust / Cargo 1.97.1 | 桌面 761 项，无窗口 420 项，引擎全特性 236 项通过。各套均另有 2 项需要特权的 `redirect_netns` 测试保持忽略。默认与无窗口严格 Clippy 和引擎默认、全特性检查通过 |
| 交叉目标，Windows 上的 Rust 1.99.0 | `aarch64-apple-darwin`、`x86_64-apple-darwin`、`aarch64-unknown-linux-gnu`、`x86_64-unknown-linux-musl` 四个目标均通过 `cargo check` 及 `cargo clippy` 的 `--locked --offline --workspace --all-targets --no-default-features` 检查，Clippy 另加 `-- -D warnings`。没有链接这些目标的桌面程序 |
| 版本及模板 | `cargo fmt --all -- --check`、`git diff --check`、`actionlint`、[元数据检查](../scripts/check-build-metadata.py)、Windows `-CheckOnly`、四个 Unix 目标 `--check`、[扩展离线检查](../scripts/check-macos-ne.sh)通过。核对原有分发目录 26 个文件，文件集合、SHA-256 和修改时间均未变化 |
| 应用操作 | Windows UI Automation 核对九个入口及端口反查。Linux Xvfb 逐页点击，复核多选、取消、启停和窄窗。详见[本轮窗口记录](R12_WINDOW_ACCEPTANCE.md#版本-001-实窗) |

### 两个平台的优化构建

Windows 调用 `cargo build --locked --offline --release -p proxyfilter --bin proxyfilter`，未嵌入驱动。Windows 数值资源为 `0.0.1.0`，产品和文件版本字符串均为 `0.01`。实测四语帮助、`-V`、`--version` 与未知参数 `PF1105`，16 次调用均未改写独立目录里的语言偏好。

Linux 采用 `CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8`，宿主机通过临时链接名和 pkg-config 文件复用图形运行库。原先在 Kali 上链接的桌面二进制依赖 glibc 2.43，使用 Debian 12 的加载器可复现缺少 `GLIBC_2.39` / `GLIBC_2.43`。用已校验的 Debian 12 同架构开发文件和运行库组成独立的 `PF_LINUX_SYSROOT`，设置 `PF_MAX_GLIBC=2.35`，执行 `bash scripts/check-unix-desktop.sh --release`。最终 ELF 要求为 2.35，调低上限到 2.34 时会拒绝。宿主和 Debian 12 glibc 2.36 加载器均能运行同一程序。仅切换了运行库，未在 Debian 12 图形会话中运行。

| 本地可执行程序 | 字节 | SHA-256 |
| --- | ---: | --- |
| Windows x64 | 18,240,512 | `74beff0b6ef01108c0a2b10110d642fd766de438dfeac16ef434b237aabfe200` |
| Linux x64 | 37,714,280 | `c199e54db29d1307406a863a7c9e81340635a2cad91a51ca3755dd299cb9582b` |

两端的[双栈回环自检](../scripts/check-proxy-ports.py)核对 IPv4 入口按规则返回 403，IPv6 入口 CONNECT 返回 200 且双向各传输 1024 字节，SOCKS5 IPv6 UDP 双向各 32 字节，重复占用独立端口返回 `PF3089`。均未改写测试配置。`desktop-file-validate` 检出双主分类可能导致重复菜单入口，现保留 `Network` 一项并已复测。

**只读构建输入复测** 对 Linux、macOS 的 x64 / ARM64 分别提供合成的可执行文件、目标文件与动态库头。仅可执行文件头通过类型检查。用 `llvm-lipo-21` 复现 `-verify_arch` 参数顺序错误，将输入文件放到 `-verify_arch` 前面，两个 Mach-O 架构均通过。检查没有运行这些合成文件，也没有调用安装包生成器。

### 本轮问题与复测方式

- **规则与状态**。规则工具栏改用后台命令，切换系统级引擎和停止操作复用确认。总览与连接页能识别独立端口。Linux 与 macOS 提示具体缺少的系统组件。用规则页启动 Mixed，确认停止前后分别通过真实套接字复核。
- **系统代理**。内存模拟覆盖多次换端口、部分失败、恢复重试、第三方接管、macOS 服务重排和无效输出、GNOME 只读后端及空列表、KDE 键缺失和恢复。使用 `cargo test --locked -p proxyfilter-engine --lib system_proxy` 复验。
- **无线网络与归属**。测试 Linux 同名配置、带空格 SSID、扫描缓存和输出超限，覆盖 CoreWLAN 数据长度与错误映射。修复跨地址族归属误判，macOS 多个进程并列匹配时返回未知。
- **Linux 网络配置**。8 项 nftables 纯模拟测试覆盖占用拒绝、IPv4 单栈、逐步失败、逆序撤销及清理失败。Unix 平台命令另测双向大管道、超时与输出限制。Linux TUN 和 macOS utun 都会拒绝短写。
- **macOS 扩展**。修正权限键、控制命令时限、后台探测和断开恢复。Rust 回环桥实测 TCP、UDP、拒绝错误令牌、策略热更新和越界报文。Swift 同一组协议样本由 Mac 上的 `--check` 运行。本地只能检查元数据、常量和 Rust 路径。

**未覆盖** 当前没有 Apple SDK，未在 Mac 编译或运行 GPUI、Swift 测试、签名公证、扩展加载、CoreWLAN、utun 及 pf。Linux ARM64、原生 Wayland、真实系统代理写入、Wi-Fi 切换、外部节点、管理员驱动接管及真实多物理网卡未验收。没有执行安装、卸载和真实更新，也未运行远程 Actions。下文旧编号和制品校验值是历史记录。

## 独立端口、网络工具和 IPv6（2026-12-17）

基于 `097007d`，功能提交 `55a3534`。各测试集有重叠，分别统计。

| 环境 | 本地验证结果 |
| --- | --- |
| Windows 11 Pro 10.0.26300 x64，Rust / Cargo 1.99.0 MSVC | 工作区默认桌面 691 项、无窗口 361 项通过。`cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets`、两种工作区严格 Clippy、`actionlint` 与 Git 空白检查通过 |
| Windows 引擎 | 无默认特性和全目标全特性检查通过。引擎全特性 180 项、校验后内嵌驱动的引擎库 148 项通过。内嵌模式工作区严格 Clippy 通过。测试未加载驱动 |
| Linux x64，WSL2 6.18.58.1，Kali rolling，Rust / Cargo 1.97.1 | 桌面 710 项、无窗口 376 项通过，各保留 2 项需要特权的网络测试为忽略。引擎全目标全特性检查通过。沿用下节的临时运行库链接和 pkg-config 元数据。非 Windows 平台已有代码仍有未使用项警告，未做 Linux 严格 Clippy 验收 |
| macOS x64 目标 | `cargo check --locked --workspace --all-targets --no-default-features --target x86_64-apple-darwin` 通过。尝试检查桌面版时，`ring 0.17.14` 构建脚本找不到目标 C 编译器 `cc`，当前环境也没有 Apple SDK。未完成 macOS 桌面构建、签名、打包和实机验证 |
| 窗口与读屏 | Windows UIA 复核全部九个导航按钮、端口多选与取消、IPv6 端口真实启动与停止、进程反查、双栈地址列和批量删除。见[实窗记录](R12_WINDOW_ACCEPTANCE.md) |
| 模拟与回环 | 两种地址族的监听、HTTP CONNECT、IPv6 SOCKS5 UDP 往返、跨端口防回环、占用 PF3089、写入失败回滚和计量。模拟第三方服务限流、错误响应与切换。无线网络使用合成设备和命令输出，系统代理用内存快照模拟所有权变化与恢复失败。Linux 策略路由逐步注入失败验证撤销，未写宿主路由 |

### 重复验收

用已构建的本机程序运行 [双栈回环自检](../scripts/check-proxy-ports.py)，只需要 Python 3 标准库和可用的 IPv6 回环。脚本分配临时目录和端口。先核对一个入口返回 403、另一个入口双向传输各 1024 字节，再通过 SOCKS5 UDP 双向传输各 32 字节。第二次运行故意占用一个独立入口，检查 PF3089。Windows 另可执行[读屏与端口检查](../scripts/check-accessibility.ps1)。

```powershell
python -I scripts/check-proxy-ports.py target/release/proxyfilter.exe
pwsh -NoProfile -File scripts/check-accessibility.ps1 -Exe target/release/proxyfilter.exe -CheckPorts
```

```bash
python3 -I scripts/check-proxy-ports.py target/release/proxyfilter
```

### 本地发行构建与校验

程序版本沿用 0.1.0。Windows 使用内嵌驱动和 NSIS 3.13，核对安装向导、ZIP 内的主程序与单文件逐字节一致，三份驱动文件已嵌入，指南与源码一致。发行 EXE 通过双端口自检、九页读屏检查、`-CheckPorts`、IPv6 回环实际启停、合成节点批量删除和窄窗阻断记录详情检查。未执行系统安装。

Linux 以 `CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8` 构建。核对 tar.gz、Debian 包中的主程序与便携程序相同，指南与源码一致。解包后实测 HTTP CONNECT、IPv6 SOCKS5 UDP、独立端口占用与退出。Debian 声明 `libc6 (>= 2.43)`。Unix 打包脚本 9 项冒烟检查通过，其中 macOS 输入是合成样本。

| 本地制品 | 字节 | SHA-256 |
| --- | ---: | --- |
| `ProxyFilterGUI-0.1.0-linux-x64-portable` | 37,773,680 | `8ae920f3d0c38587f3300fed261bded3454cdb303dfd6e9ac5692f5c1e730ed8` |
| `ProxyFilterGUI-0.1.0-linux-x64-portable.tar.gz` | 13,785,086 | `9a018c7d3275b3af90252a47041954206c9037e503e85c81fd7cb224f6cf4646` |
| `ProxyFilterGUI-0.1.0-linux-x64.deb` | 9,625,360 | `e44ca1c165ab02ad1871c0d3be2766e50adac91e5afaa1b1bb2f46d66008d869` |
| `ProxyFilterGUI-0.1.0-windows-x64-portable.exe` | 18,818,048 | `6a8ff9dd8d2feabc35f9db4e4c24e648c804f8d25b3b14607c97a5bafd926467` |
| `ProxyFilterGUI-0.1.0-windows-x64-portable.zip` | 8,733,192 | `a4eb705c736ed5813fc19df91e11363176ff971f579ece2099c5b745bb5bebca` |
| `ProxyFilterGUI-Setup-0.1.0.exe` | 6,180,811 | `c0356c7f7932d186cdb2e4ef7bf751b576a997b58ae135763949cfa9fbc84673` |

**未覆盖** 真实多网卡出口、Wi-Fi 切换与漫游、外部节点和第三方 IP 服务、局域网客户端、防火墙与驱动接管、系统代理写入、实体读屏器、Linux 和 macOS 实窗、签名公证及远程 Actions。没有创建 GitHub Release。

## Agent 指南、读屏与软件更新（2026-12-17）

基于 `366f8da`。应用和引擎提交 `1622451`，Linux 软件包依赖提交 `a0be89a`。测试集有重叠，各行单独统计。

| 环境 | 范围与结果 |
| --- | --- |
| Windows 11 Pro 10.0.26300 x64，Rust / Cargo 1.99.0 MSVC | `cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets`、默认全目标和无窗口严格 Clippy、`git diff --check`、`actionlint` 通过。手动工作流保持 `workflow_dispatch`、`test` / `build` 和只读权限 |
| Windows 测试 | `cargo test --locked --workspace` 522 通过，无窗口 `--no-default-features` 297 通过。引擎无默认特性和全目标全特性 `check` 通过，`cargo test --locked -p proxyfilter-engine --all-features` 135 通过。另用已校验驱动目录设置 `PROXYFILTER_EMBED_DRIVERS`，引擎库 103 通过，工作区全目标严格 Clippy 通过 |
| Linux x64，WSL2 6.18.58.1、Kali rolling、Rust / Cargo 1.97.1 | 工作区桌面 533 通过，无窗口 304 通过，每组各有 2 项特权网络测试保持忽略。引擎全目标全特性 `check` 通过。临时目录提供本机运行库的链接名与 pkg-config 元数据。Linux 仍有既有未使用导入和平台代码警告，未做该平台严格 Clippy 验收 |
| 发布检查与下载 | 实查公开仓库无正式版，回环代理验证 HTTPS CONNECT 和拒绝响应。合成数据覆盖正式版比较、错误架构、摘要缺失、来源不符、超长、截断、下载后篡改、取消与旧响应失效。可见界面和模拟下载见[实窗记录](R12_WINDOW_ACCEPTANCE.md#windows-更新与读屏接口2026-12-17) |
| Windows 发行 | 用 NSIS 3.13 构建向导。复核 ZIP 含主程序、Agent 指南及三份许可。主程序与原始更新文件逐字节相同，内含三个固定哈希对应的驱动文件。另查向导内容、进程等待与欢迎首屏。实际调用四语 `--help`、未知参数 PF1105、临时回环端口下 Mixed 默认阻断且 `--run-for 2` 正常退出 |
| Unix 发行 | `bash installer/unix/smoke-test.sh` 9 项通过，覆盖四种系统与架构的合成输入、错误架构拒绝和真实 `dpkg-deb` 结构。Linux 优化构建用 `CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8`。真实 x64 `.deb`、便携压缩包与更新文件内的二进制一致，解压实测帮助和两秒回环运行。该机器构建的包需要 glibc 2.43 或以上 |

| 本机构建的 0.1.0 文件 | 字节 | SHA-256 |
| --- | ---: | --- |
| Windows x64 便携 EXE | 17,974,784 | `b8d35addb28d33838dc7cbd1f7835665fd80908a3c36cfad9359890799cfb0e9` |
| Windows x64 ZIP | 8,356,053 | `b7f6dac792f587bb34a512239b7e285b555e09a8f4105aec95ed9abf359b00ee` |
| Windows x64 安装向导 | 5,913,583 | `4fe5d43709c72688f436e1b05e02cae43672baada0e18a5101a2ad7359bcb101` |
| Linux x64 便携程序 | 36,730,336 | `6861ee4bdb76c99b1566e785a70fc0ee0eb9732610caac43446a6eade60a710e` |
| Linux x64 tar.gz | 13,399,742 | `afee9ac7e7b049873469ca7c0194387161d396879ed09dd41bfc3b923917becb` |
| Linux x64 deb | 9,372,192 | `9213484a7a16db410a353b3bbd16d7a6ce6ba7034330e2f334c26f468ca79277` |

**未覆盖** 真实新版 Release 的下载与安装、系统级安装与卸载、管理员加载驱动、实体读屏器及盲文设备、Linux 桌面实窗、ARM64 和 macOS 实机编译、签名公证及远程 Actions。测试不改动系统代理、网络路由、DNS、服务和启动项。未发布 Release。

## 已验基线 `8bb9fda`

Windows 11 Pro 26300 x64，i5-12450H，Rust 1.99.0 MSVC。本地格式、编译、严格 Clippy、`actionlint` 及工作流触发与制品断言通过。默认工作区 140/140、无窗口 133/133、引擎全特性 65/65，测试集有重叠。另验 13 个存储与 PAC 进程场景，包括端口冲突保留原件、旧配置和备份授权。Windows Release 单文件为 15,056,896 字节。

| 本机实测 | 方法和结果 |
| --- | --- |
| 离线规则 | 按下方基准运行一次，9 组 p99 均低于 100 ms。1 万条规则的动作更新、端口重建、查询 p99 分别为 21.37、42.88、1.80 ms。不计磁盘、界面和网络 |
| 回环 CONNECT | 从客户端发起 TCP 到收齐 HTTP 200 响应头，串行 100 次，无预热，均成功。最近秩 p50/p95/p99/最大值为 27.88/50.78/70.29/72.64 ms。默认阻断，仅放行自建回显，重复目标阈值由默认 40 次调为 200 次/5 秒 |
| 窗口与用量 | 96 DPI、1200×780，从创建进程到窗口响应 0.479 秒，重启 0.715 秒，各一次，未清系统缓存。另验 760×540、两种主题、规则和节点保存、端口与 PAC 切换。回显双向各 2,322,432 字节，匿名账本一致 |
| 空闲内存 | 同一 EXE 启动约 2/4/6 秒各读一次 `WorkingSetSize`。桌面为 72.83/72.85/72.98 MiB，无窗口均为 11.54 MiB。这是进程工作集，含可共享页面，不是私有内存 |

**首轮未测** 远程 Actions、Linux/macOS 实际运行（Linux musl 仅无窗口交叉检查）、真实双网卡和第三方客户端互操作、系统剪贴板、高 DPI、多屏、连续切页及私有工作集。以上短样本不能外推到公网或长期负载。启动耗时不代表切页耗时。

## 第二阶段起点补测，2026-12-13

`2951a14` 相对 `8bb9fda` 只有文档变动。离线 `cargo metadata --locked --no-deps` 通过。复用原 Windows Release，SHA-256 为 `389F0A9F161A63A68036CDFD557A1C99C3800D9909D351EC122D11B7E4333252`。未把这一轮复测计作改版后的构建与验收。

Windows 11 26300、96 DPI、深色 1200×780，使用独立目录、无节点或规则的 `Block` 配置，无客户端。先预热 6 次，再在总览与连接之间往返，每页各 20 次。从发出操作起，用 `PrintWindow` 采集测试窗口，直到目标标题和正文固定区域同时可确认。40 次都在首次采集确认，按最近秩取分位数。

| 共 40 次的序列 | p50 | p95 | 最大值 |
| --- | --- | --- | --- |
| 热切页到首次确认绘制 | 20.89 ms | 28.89 ms | 35.41 ms |
| 另测同窗静态采集开销 | 14.35 ms | 22.00 ms | 25.00 ms |

切页数据含采集开销，两组不相减，不代表纯渲染或物理屏幕延迟。切页后静置 2/4/6 秒，`EX2` 工作集为 68.84/68.93/68.83 MiB，私有工作集为 18.86/18.95/18.85 MiB。单机单轮，无持续流量或编辑负载。改版后需用相同条件复验，并另测保存、大规则集和持续流量。

## 第二阶段分批验证

以下是 Windows 本地增量记录。同一应用测试包包含多项专项用例，次数不能相加。首轮完整工作区与 Release 数据仍归 `8bb9fda`。

| 主线提交 | 范围与结果 | 仍需验证 |
| --- | --- | --- |
| `8ab1e31` | 无窗口 `proxyfilter` 应用 18/18、严格 Clippy 通过。隔离副本另复跑[探测专项](../crates/proxyfilter/src/core/tests/probes.rs) 3/3 和应用 18/18。首地址 TCP 拒绝、次地址自连时，允许回退的单候选组现在返回未知耗时并阻断。仅 TCP 拒绝的对照组保留已测失败 | 未引入协议握手和观测有效期。此处未验真实网卡 |
| `379d85a` | 桌面 `proxyfilter` 应用 28/28、格式与严格 Clippy 通过。含[页头动作](../crates/proxyfilter/src/ui/shell.rs)、[导航唯一性](../crates/proxyfilter/src/ui/shell/sidebar.rs)与[文字配色](../crates/proxyfilter/src/ui/palette.rs)测试 | 首次审阅发现危险按钮有独立配色，见下一行 |
| `c8fb146` | 修正危险操作按钮。桌面 `proxyfilter` 应用 29/29、格式、严格 Clippy 和差异检查通过。主操作与危险操作均覆盖常态、悬停和按下的文字对比度 | 窄窗实测发现总览滚到底后，首次进入监听页会跳过顶部设置 |
| `7017111` | [逐页滚动](../crates/proxyfilter/src/ui/shell/scroll.rs)修复后，应用 30/30、格式、严格 Clippy 和差异检查通过。深浅主题下复核导航、状态和确认操作 | 按钮聚焦时定向 PageDown 未触发滚动，尚未用实体键盘复测 |
| `72df68a` → `d82834c` | [总览](../crates/proxyfilter/src/ui/views/overview.rs)与[用量排行](../crates/proxyfilter/src/ui/views/overview/usage.rs)改版。应用 33/33、核心 52/52、格式、严格 Clippy 和差异检查通过。另以隔离副本复跑应用 33/33、核心遥测 9/9 | 新版 Release、切页延迟对照、高 DPI、多屏和长负载待测 |
| `4d356f7` → `81a2bac` → `f2db264` | [连接页测试](../crates/proxyfilter/src/ui/views/connections/tests.rs)随应用 39/39 通过，格式、严格 Clippy 与差异检查通过。首版未使用的导入和网卡直连动作中带出的接口 ID 已修正。按记录 ID 展开、日志上限、未知进程、IPv6、时长和空／长网卡 ID 有用例 | 两种主题、两种尺寸的调试版实窗回环通过。真实网卡、真实流量下的未知进程及高 DPI 待测 |

**B1 窗口回归。** 使用独立目录、Windows 调试版和 96 DPI，按版本核对测试副本校验值。1200×780、760×540 均查看深浅主题。下列证据仅覆盖公共布局和总览。

- `7017111` 在窄窗将总览滚到底，首次打开监听页保持顶部，回总览仍在底部。再把监听页滚至中段，往返后仍在中段。反向顺序也通过。等待 6 秒和换页后草稿保留，未提交的无效端口未写入。旧 PAC 无授权时无监听。两种主题的确认按钮白字红底，常态 `#B42332`、悬停 `#92222E`，取消后监听不变。Tab 有可见焦点，滚轮可触底。
- `d82834c` 在同一真实回环会话切换两种尺寸与主题，宽窗累计流量在趋势图右侧，窄窗移到下方。上下行各 2,322,432 字节，与落盘账本一致。断开后活动数由 1 降至 0，速率归零，直连累计显示 4.4 MiB。关闭直连明细后应用列表为空且有提示。复核待采样、空闲、旧 PAC 停用和监听跳转，并复测独立滚动。
- 另用隔离历史账本核对下行 8 KiB、上行 5 KiB，直连、代理、未分类分别为 3、8、2 KiB。`<其他>` 与实际节点 ID 冲突时仍显示合并统计，未知进程显示“未识别进程”。这里使用的是存量样例，与前一项真实回环分开。

**B2a 连接页回归。** `f2db264`，Windows 调试版，96 DPI。实测 1200×780、760×540 与深浅主题，未构建本批 Release。

- 真实回环列表对齐，空记录、明细隐藏与筛选无匹配分别提示。UDP 443 未误标 QUIC，失败详情显示“未记录具体原因”。442 字节规则名可换行查看，UTC 文本日志与表格互斥。
- 先展开记录 A，再插入 B，仍显示 A。切换筛选或离页后收起。实际打开 65 条连接，快照上限 64 条，日志上限 30 条。A 被挤出后以关闭状态重现，详情未自动展开。
- 用虚构接口标识和回环自连拒绝场景核对连接表、详情与日志，三处均未显示接口 ID、进程路径或来源端口，代理名称与相似前缀的规则名保留。该场景在网卡绑定之前就拒绝，不验证实际出口，也不保证用户输入的自由文本无敏感信息。
- 快速从日志切至 TCP 时，`PrintWindow` 有一次采得纯色帧，随后独立五轮未复现。作为观察项保留，未判定为持续渲染故障。

**B4 后端分批验证。** 无窗口应用测试与桌面应用测试分别记录。`134ee04` 无窗口应用 18/18、核心 52/52，格式、严格 Clippy 及差异检查通过。配置版本只在发布成功时递增，启停和[探测](../crates/proxyfilter/src/core/tests/probes.rs)不增加配置版本。`8b35558` 无窗口应用 22/22、格式和严格 Clippy 通过。[命令测试](../crates/proxyfilter/src/core/tests/commands.rs)与[回滚测试](../crates/proxyfilter/src/core/tests/rollback.rs)覆盖过期请求、占用端口、非法输入、配置或 PAC 保存失败与激活失败恢复。

`9c955f9` 通过默认应用 53/53、无窗口应用 28/28。两组均含新增的 6 个[竞争用例](../crates/proxyfilter/src/core/tests/command_races.rs)。它们在应用测试包内，可用 `cargo test --locked -p proxyfilter --no-default-features --all-targets command_races -- --test-threads=1` 单独筛选。受控占满 16 个阻塞线程，核对受理不等会话锁、忙时拒绝重复操作、关闭后拒新、释放后仅一次保存尝试，成功递增配置版本，失败保留旧版。另验丢弃回填时继续执行、最后一位持有者退出和端口、目录释放。受控释放线程的结果不能推断真实 DNS 阻塞时的关闭上限。窗口慢写和万条规则端到端延迟仍待接入后复验。

**B2b 首批规则编辑。** `bb22300` 默认应用 47/47。后续 `9c955f9` 同时含该布局和上述 6 个竞争用例。其 Windows 调试版用 16 条规则复核两种尺寸与主题、分栏及窄窗摘要、同优先级顺序、两页 12+4 条、直连 2 条、阻断 14 条、代理 0 条。第二页收起草稿、切页再恢复，以及取消和二次确认放弃均通过。四次退出后原配置逐字节未变。更换筛选后若原规则不在当前页，旧摘要存在歧义，后续提示单独核对。

**B2b 第二批规则编辑。** `192673a` 加入校验、试算和进程读取保护，`81d569b` 补按钮样式接口导入。默认应用 61/61、格式、严格 Clippy 和差异检查通过。以下按验证方式分开记录。

- Windows 调试版、96 DPI、1200×780 与 760×540，深浅主题。试算分别填虚构路径和留空，结果显示文件名或未识别进程，指定网卡直连不显示接口 ID。端口 `65536`、倒序 `400-300`、优先级 `900z` 均在输入旁提示。未测非法协议输入。
- 隔离目录制造备份路径冲突，保存失败后旧文件不变。收起草稿，切到配置页再返回，输入仍在。成功改名并保存后，含分号的旧路径仍是一个选择条件。
- 隔离副本复跑规则相关 12/12，属于上述 61 项的子集。覆盖试算不改变命中和版本、拒绝带分号的新进程候选、请求代次和离页清理。进程与接口使用合成数据，没有实际枚举。[未保存草稿阻止导入](../crates/proxyfilter/src/ui/views/profiles.rs)仅核对代码，未触发剪贴板读取。
- 另以无窗口模式检查三组配置。合法的旧分号路径、最小优先级和禁用的虚构网卡规则可启动退出。两种无效端口均拒启，不回退到较旧的有效备份。主配置、账本与两份备份的字节及修改时间都未变。

**独立文案。** `61a58ff` 增加“列表筛选”和“原规则不在本页”提示。默认应用 62/62、格式、严格 Clippy 和差异检查通过。隔离副本另复跑 62/62，[新增用例](../crates/proxyfilter/src/ui/views/rules/model.rs)覆盖更换筛选、跨页、新建及原规则仍在当前页。前述 `81d569b` 窗口证据不含这一改动。

**B4 首批窗口代码。** `b00364f` → `14fd02d` 接入公共忙态与监听命令。`3ea8076` 修复闭包生命周期和输入法标记范围接口后，默认应用 71/71、格式、严格 Clippy 与差异检查通过。新增 9 项[窗口请求](../crates/proxyfilter/src/ui/gate/tests.rs)及[监听确认](../crates/proxyfilter/src/ui/views/engines/state.rs)用例，覆盖后端先空闲但结果尚未回填、双击、过期回调、关闭、停机切 PAC、输入改变与重新确认。隔离副本另复跑默认应用 71/71 和其中的 9 项专项用例。状态用例不等于实窗操作。

**实窗待验。** 取消和确认停止、停机授权 PAC 后仍无 URL、启动与撤销、检查地址后再编辑、端口占用与保存失败保留输入、成功换址。另测慢写时导航、主题和滚动、重复操作及关闭。未捕获到短暂的忙态不能证明交互可用，尚未测改版后的 Release 性能。

**紧凑表格与拓扑改版（本次提交）。** 在 Linux x86_64 容器里验证，不是 Windows 实测。`cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 273 项）和 `cargo test --locked --workspace --no-default-features` 通过。`cargo clippy --locked --workspace --all-targets` 在 Linux 上本来就有一批非 Windows 分支的未使用代码警告（`service.rs`、`system.rs`、`tray.rs`、`appearance.rs`、`app_icons.rs` 测试导入、引擎 `connections.rs`），这些文件本次未改，没有新增警告；严格模式 `-D warnings` 需在 Windows 复核。

- 新增用例：[规则列表模型](../crates/proxyfilter/src/ui/views/rules/model.rs)不分页且标出不在筛选内的原规则，[代理表格行](../crates/proxyfilter/src/ui/views/proxies/rows/tests.rs)的分组、健康状态、手动组成员和本次流量（与总览“节点累计”同源，配置文件里的 `tx_bytes`/`rx_bytes` 不随运行更新，不再显示），[拓扑数据模型](../crates/proxyfilter/src/ui/views/overview/topology/graph_tests.rs)的聚合、折叠和连线分段，[界面偏好](../crates/proxyfilter/src/ui/prefs.rs)忽略已移除的 `rule_style`、`rule_page_size`、`conn_style` 键。
- 截图用 Xvfb + lavapipe 软件渲染，1200×780，独立数据目录，只用回环端口和本机假上游，没有真实配置或凭据。字体与 Windows 不同（无 Segoe UI），进程识别仅限 Windows，所以应用一律显示“未识别进程”。Windows 实窗、高 DPI 和 760×540 窄窗待复验。

**云母配色与界面细节检查（本次提交）。** 同样在 Linux x86_64 容器里验证。`cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 273 项）和 `--no-default-features` 通过，`cargo clippy` 只有上面那批未改文件的既有警告。逐页截了深浅两套图（总览、拓扑、连接记录、分流规则、规则编辑、代理节点、代理分流引擎、高级防护、设置），并按像素量了表格各列文字的上下边。本次修正的问题：

- 分段控件的强调色条贴着文字底部，文字上方留白比下方多；改为文字上移、色条离底 2.5，上下留白相同。
- 连接记录、分流规则、设置日志的搜索框高 24，旁边的分段控件高 32；统一为 32，并且都带放大镜（原来只有日志搜索框有）。
- 规则表“名称”列比同行其他列低约 1.5 px（13 号正文旁边是 12 号次要文字）；次要文字改为同号。
- 规则表命中数旁的小条按全部命中总数计算，几次命中只画出一个点，轨道色又接近底色；改为以命中最多的规则为满格，轨道用分隔线颜色。
- 页头下有提示条时，提示条紧贴标题；改为和正文同样的间距。
- 规则编辑器“放弃编辑”是无边框按钮，夹在两个有边框按钮之间；改为描边按钮。优先级预设、UDP 预设、引擎“启用手动 PAC”从 20 高改为 24，与同行输入框和按钮一致。

纯色回退只能在 Linux 上截图，Windows 11 真云母、亚克力和高 DPI 下的效果待实机复验。

**统一按钮、下拉和输入框高度（本次提交）。** 同样在 Linux x86_64 容器里验证。`cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 274 项，新增控件高度一致性测试）和 `--no-default-features` 通过，`cargo clippy` 只有上面那批未改文件的既有警告。改版前全应用约 110 个按钮混用 20、24、26、32 四种高度，按钮和输入框文字 14、分段 12、正文 13，描边与填充两种次要样式并存，下拉菜单项 26 高且比触发器窄。现在统一为[控件家族](UI_DESIGN_SYSTEM.md)：

- 页面、工具栏和对话框里的按钮、下拉触发器、输入框、搜索框、分段控件、选项按钮全部 32 高，表格和列表行内的图标按钮与下拉 24 高。
- 控件文字全部 13；次要按钮只保留一种填充样式，主按钮悬停与按下有可见变化。
- 所有下拉（语言、引擎模式 Mixed、配置档案、模板、成员节点、高级防护策略）用同一个触发器，菜单项 32 高、左对齐触发器、宽度不小于触发器和 160。
- 节点与代理组编辑器的“系统出口 / 选择网卡”从 24 改为 32 并加大左右留白；网卡列表行按钮随两行文字自适应高度。

逐页截了深浅两套图，并截了展开的引擎模式下拉。

**按钮文字居中（本次提交）。** 在上一条之上继续，同样在 Linux x86_64 容器里验证。`cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 275 项）和 `--no-default-features` 通过，`cargo clippy` 没有新增警告。按截图逐行量了字形到控件上下边框的空白（控件内 30 行，13 行高的汉字理想是 9 和 8）：

| 控件 | 改前 上/下 | 改后 上/下 |
| --- | --- | --- |
| 32 高按钮里的中文（停止监听、添加、克隆） | 10 / 7 | 9 / 8 |
| 32 高按钮里的拉丁字母（Mixed） | 9 / 9 | 9 / 9 |
| 搜索框占位文字 | 10 / 7 | 9 / 8 |
| 分段控件（为色条把文字上移，和同一行按钮不在一条线上） | 8 / 9 | 9 / 8 |
| 节点编辑器选项按钮（系统出口 / 选择网卡） | 10 / 7 | 9 / 8 |

原因是 GPUI 的行基线取行内所有字体的最大上升和下降，中文带上 CJK 回退字体后整行下沉，图标却按盒子居中，于是图标和文字差 1.5 px。新增 `widgets::label` 按字形框重新居中，按钮、下拉、菜单项、分段、选项按钮共用它。分段控件改为 Argus 式带描边的选中块，去掉了文字下的强调色条。左右方向上，部分汉字自身的左右留白不等，个别按钮量出左右差 1 到 2 px，属字体本身，未处理。Windows 上的 Segoe UI Variable 与微软雅黑 UI 度量不同，需在实机复核。

**引擎页改版。** 在 Linux x86_64 容器里验证，监听与出口检测只用回环地址：

- 监听端口卡从四块（标题、地址 + 放弃 / 检查变更、自启开关整行、并行说明、本机 PAC 子卡）压成三行：状态与启停、地址 + 保存 + 测试、出口结果 + 自启开关。
- 分流层每行一个开关：Mixed 常开为底座，手动 PAC 可叠加开关，6 个预留层置灰。原「当前选择」标记和「使用此引擎 / 启用手动 PAC」按钮去掉；PAC 的复制按钮和地址移到 PAC 那一行。
- 新增 `core::exit_ip`（仅桌面构建）：单元测试覆盖回复解析（含分块编码、非 200 和非 IP 正文）、隧道里只发一个固定的 `GET /`，以及隧道被拒时不发请求。
- 实窗：在演示环境里把 `api.ipify.org` 指向 127.0.0.1 上的本机假服务器，点测试经真实 Mixed 监听拿到 `203.0.113.24`（文档保留地址）；PAC 开关弹确认、确认后两层同时亮起并显示 `http://127.0.0.1:17890/proxy.pac`；改地址后出现放弃编辑，保存变为可点。深浅两套各 4 张截图。
- 未覆盖：真实公网下 `api.ipify.org` 的回复，以及 Windows 实机上的字体和对齐。

**Linux 自绘窗口边框（本次提交）。** Linux 原先没指定边框由谁画，GPUI 默认请系统画，KDE、Xfce 等会在我们的标题栏上面再叠一条系统标题栏。现在 Linux 请求自绘边框，Windows 不变。在 Xvfb + xfwm4（开合成器）里实测：

- 系统标题栏不再出现，窗口四周是 Root 自带的 1 px 边线和阴影。
- 按住标题栏空白处拖动能移动窗口；双击标题栏最大化、再双击还原；最小化、最大化 / 还原、关闭三个按钮都能用，关闭后程序退出。
- 拖右边缘能改窗口宽度；点监听胶囊只切到引擎页，不会拖动窗口。
- 去掉合成器后 GPUI 退回系统边框，我们自己的三个按钮自动隐藏，避免两套按钮。
- 单元测试 `our_buttons_follow_who_draws_the_frame` 覆盖按钮显示规则。
- 未覆盖：GNOME / KDE 的 Wayland 会话、右键窗口菜单，以及 Windows 实机回归（Windows 路径代码未改）。

**合入 L1–L8 引擎提交后的 Linux 修复。** 新引擎代码在 Linux / macOS 上编译不过：`wfp.rs` 非 Windows 分支用了 `bail!` 却只导入了 `ensure`。已按平台拆开导入，`windivert_engine.rs` 和 `wfp.rs` 里只在 Windows 用到的导入一并加上 `cfg(windows)`。`nic::tests::unavailable_is_distinct_from_success` 断言非 Windows 无法列网卡，而 `unix_nic` 已能列出，改为只在非 Windows 非 Unix 平台运行，另加 Unix 用例确认能列出带 `127.0.0.1` 的回环网卡。修完后默认工作区（应用 281、核心 100、引擎 57/21/9/4）、`--no-default-features`（应用 73，其余同上）与引擎全特性均通过；新引擎页在 Linux 自绘边框下深浅各截一张，未点系统代理开关。

**Linux 引擎实测与修复（f9a0b61）。** 基于 031f386，在 Ubuntu 24.04 x86_64 容器（内核 6.18，rustc / cargo 1.97.0，root）里验证，不是 Windows 或 macOS 实测。

- **TUN 在所有平台都不转发流量（已修）。** 协议栈线程建的是单线程 tokio 运行时，而这个线程一直在跑阻塞的 smoltcp 循环、从不驱动运行时，所以 `rt.spawn` 出去的上游 TCP/UDP 任务永远不会执行：握手能完成，请求发进去就没有下文。改为两个工作线程的多线程运行时。
- **Linux / macOS TUN 自环（已修）。** 原先在主表加 `0.0.0.0/1`、`128.0.0.0/1`，协议栈自己的上游连接也被路由回 TUN。Linux 改为独立路由表加 `ip rule` 和 `SO_MARK`，macOS 改为 `IP_BOUND_IF` 钉物理网卡，细节见[引擎兼容性](ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md) L5。
- **Linux 按进程规则不生效（已修）。** Mixed 只在 Windows 查客户端进程，TUN 和直连网卡也只声明 Windows 支持。新增 `/proc` 查询（`process/linux_procfs.rs`），进程名比较同时接受带 `.exe` 和不带 `.exe` 的写法，系统连接枚举和规则页的系统连接页签在 Linux 上一并打开。
- **Linux 系统代理假成功（已修）。** 无桌面会话 D-Bus 时 `gsettings set` 返回 0 但没保存；现在识别后报错，写完再读回核对。另补 SOCKS 与 `ignore-hosts` 的写入和还原。
- **测试会真启动 TUN（已修）。** `rejects_bad_profile_stub_and_bind_without_replacing_engine_or_file` 原本用 `Tun` 当“必定失败”的引擎，在有 `/dev/net/tun` 的 root Linux 上会真的建网卡、改路由。改用各平台都是占位的 `WinsockHook`（`WfpCalloutRedirect` 现在在 Windows 上会真的装驱动服务，不能再拿来当占位）。

验证：

- `cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 281、核心 101、引擎 65/22/9/4）和 `--no-default-features`（应用 73，其余同上）通过；跑完后宿主 `ip rule` / `ip route` 与跑前一致。`cargo clippy --locked --workspace --all-targets` 没有新增警告（原有的非 Windows 未使用代码警告不变）。`cargo check -p proxyfilter-engine -p proxyfilter-core --target x86_64-pc-windows-msvc` 无警告；`--target x86_64-apple-darwin` 能过，只有原有的 `connections.rs` 未使用函数警告。
- Mixed 实测（回环、本机假上游、清空 `NO_PROXY`）：HTTP、CONNECT、SOCKS5 都通；按端口阻断生效；规则写进程 `curl` 时 curl 被拦（403）、wget 放行，改前 curl 也放行。
- TUN 实测在两个独立网络命名空间里做（veth 相连，对端 `203.0.113.5` 跑 HTTP 和 UDP 回显）：运行中 `ip rule` 出现 1898 / 1899 两条、1898 表只有 `default dev ProxyFilter-TUN`；`ip route get 203.0.113.5` 走 TUN，加 `mark 0x1898` 走 veth。curl 拿到 200、UDP 收到回显；加“进程 curl 阻断”规则后 curl 超时、Python 照常拿到页面。停止后两条规则、1898 表和网卡都没有残留。修运行时之前同一场景 curl 超时、UDP 无回显。
- 系统代理用临时 `dbus-run-session` 的 dconf 测，没碰宿主或用户设置：有会话时写入 manual、SOCKS、`ignore-hosts`，还原后回到 `none`；无会话时如实报错。
- 自绘边框：Xvfb + xfwm4（开合成器）下是我们自己的标题栏和最小化、最大化、关闭三个按钮，没有系统标题栏；openbox + picom 下 GPUI 退回系统边框，我们的按钮隐藏（openbox 不支持 `_GTK_FRAME_EXTENTS`）。引擎页深浅各截一张，确认改过的说明文字。
- 未覆盖：Windows 与 macOS 实机、Wayland 会话、TUN 的 IPv6、KDE 系统代理。原记录中 Windows TUN 缺出站防回环绑定的问题，已在后续 Windows 提交中通过 `OutboundGuard::WindowsUnicastIf` 完成代码实现与单元测试（见文末验证记录），但仍待管理员实机加载 `wintun.dll` 现场复核。Linux 欢迎页和设置里的“随 Windows 启动”等文字仍写 Windows，Linux 开机自启也未实现。

**三端 TUN 与按应用分流（本次提交）。** 基于 f9a0b61，同一 Ubuntu 24.04 容器（root，rustc / cargo 1.97.0）。Linux 是实测；Windows 和 macOS 只做了交叉编译检查和不依赖系统调用的单元测试，没有实机。

- **Windows TUN 直连绕回（已修，待实机）。** 原先只给代理节点加 `/32` 绕过路由，规则判为直连的流量会顺着 `0/1`、`128/1` 回到 Wintun。现在打开网卡前记下物理默认路由的接口序号，协议栈自己的 IPv4 上游套接字用 `IP_UNICAST_IF` 钉到这块网卡（和 L4 直连网卡同一个选项）。Wintun 只接管 IPv4，所以 IPv6 套接字不钉。
- **Windows TUN 按应用规则不生效（已修，待实机）。** 进程表只认 `ESTABLISHED`，而 TUN 拿到的是 SYN，应用那一侧还在 `SYN_SENT`；协议栈在 Windows 上又走的是只认回环的查询。现在 `SYN_SENT` 和 `ESTABLISHED` 都认，三端 TUN 都按“本地 → 远端”精确查连接所属程序。
- **macOS 按应用（新增，待实机）。** 新增 `process/macos_libproc.rs`，用 `proc_listallpids`、`PROC_PIDLISTFDS`、`PROC_PIDFDSOCKETINFO` 读每个进程的套接字（和 `lsof -i` 同一来源）。`libc` 没有这些结构体，按 XNU `sys/proc_info.h` 手写，并用单元测试固定字段偏移。Mixed、TUN、直连网卡的进程识别和系统连接页签在 macOS 上一并打开。
- **TUN 的 UDP 也能按应用分流（三端）。** 以前 UDP 流不查进程，按进程写的规则对 UDP 无效。新增 `lookup_udp_owner`：已连接且四元组一致的套接字优先，其次同地址未连接的，最后是同端口通配绑定。Linux 读 `/proc/net/udp{,6}`，Windows 读 `GetExtendedUdpTable`，macOS 读 libproc。
- **KDE 系统代理（新增）。** KDE Plasma 会话（`XDG_CURRENT_DESKTOP` 含 KDE 或 `KDE_FULL_SESSION=true`）改写 `kioslaverc` 的 `[Proxy Settings]`，用 `kwriteconfig6`/`kwriteconfig5`，写完读回 `ProxyType` 核对，并通知 KIO 重新读取。备份记下 7 个键原来的值，原本没有的键还原时删除。其他桌面仍走 GNOME `gsettings`。
- **Linux / macOS 开机自启（新增）。** Linux 写 `~/.config/autostart/proxyfilter-gui.desktop`（遵守 `XDG_CONFIG_HOME`），macOS 写 `~/Library/LaunchAgents/com.proxyfiltergui.desktop.plist`（早期版本用 `com.proxyfiltergui.app.plist`，现已统一并自动迁移）；都只动当前用户。默认数据目录的判断改为和启动参数共用一个函数，不再只看 `LOCALAPPDATA`。
- **文案。** “随 Windows 启动”、主题跟随、内存归还、关于页简介、网卡提示和系统连接提示改成不限定 Windows 的说法，四种语言同步。

验证：

- `cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 283、核心 101、引擎 73/22/9/4）和 `--no-default-features`（应用 73，其余同上）通过。`cargo clippy --workspace --all-targets` 没有新增警告。`cargo check -p proxyfilter-engine -p proxyfilter-core --tests --target x86_64-pc-windows-msvc` 和 `cargo check -p proxyfilter --target x86_64-pc-windows-msvc` 无错误无警告；`cargo check -p proxyfilter-engine --tests --target x86_64-apple-darwin` 通过，只剩原有的两条未使用警告。应用本体在本机交叉编译 macOS 会卡在 GPUI 需要的苹果 SDK，和改动无关。
- TUN 实测仍在两个网络命名空间里做：规则“进程 python3.13、协议 UDP、阻断”时，Python 的 UDP 超时，同一个解释器复制成 `otherpy` 后 UDP 收到回显，Python 的 TCP 照常拿到页面。原有的“进程 curl 阻断”（curl 超时、Python 放行）和无规则时的 TCP/UDP 也复测通过，停止后没有残留路由。
- KDE：装 `libkf5config-bin`，用临时 `XDG_CONFIG_HOME` 跑临时示例（用完删掉）：手动代理写出 `ProxyType=1`、HTTP/HTTPS/SOCKS 和转换后的 `NoProxyFor`，读回状态正确；还原后文件和之前逐字一致；PAC 同样写入并还原。
- 开机自启：Xvfb + xfwm4 下在欢迎页点“登录时启动”，临时 `XDG_CONFIG_HOME` 里生成 `.desktop`，`Exec` 指向当前程序并带 `--minimized --data-dir`；重启后开关显示为开，再点一次文件被删除。
- 未覆盖：Windows 与 macOS 实机（TUN 直连不绕回、按应用 TCP/UDP、macOS 系统连接页签、LaunchAgent 自启）、Wayland、TUN 的 IPv6、真实 KDE 会话里浏览器是否立即生效。TUN 每条新连接都在协议栈线程里同步查一次进程表，连接非常多时可能拖慢，后续可改成异步或缓存。

## 手动运行 GitHub Actions

[工作流定义](../.github/workflows/ci.yml)监听 `workflow_dispatch`、推送到 `main` 和 `v*` 版本标签的推送。PR 不会触发它。手动运行时打开 **Actions → ProxyFilterGUI → Run workflow**，选好分支后从下面两种 `mode` 中选择一种。

| 触发 | 检查 | 结果 |
| --- | --- | --- |
| 手动 `test`（默认） | 三平台无窗口和引擎特性。Windows 桌面格式、Clippy、工作区测试与版本核对。Ubuntu 22.04 x64、24.04 ARM64、macOS 15 Apple Silicon / Intel 原生桌面验证，以及 `dataplane`（Ubuntu 24.04 网络命名空间实测） | 不打包，无制品 |
| 手动 `build` | 执行相同检查，同时打包六个目标；全部检查通过后才汇总可下载文件。Unix 原生桌面任务此时只跑调试版，优化版由打包任务编译并实测 | 测试打包：不创建 Release、不打标签。本次运行的 **Artifacts** 里每个文件单独一项，下载下来就是文件本身，不套 zip：19 个安装版和便携版文件，加 `SHA256SUMS.txt`、`agent-readme.md`、`LICENSE`。清单见 [Unix 桌面打包](UNIX_PACKAGING.md#六个目标一起打包)。汇总时核对文件清单 |
| 推送到 `main`，版本号还没发过且有 `docs/releases/v<版本>.md` | 与 `build` 相同 | 全部通过后由 `publish` 任务发布正式版并设为最新版，同时建标签 `v<版本>` |
| 推送 `v*` 标签 | 同上 | 同上；`v<版本>-rc1` 这类标签发布为预发布版。标签必须对应 `Cargo.toml` 的版本 |
| 其他推送到 `main` | 只运行 `plan` | 不检查、不打包（PR 阶段已检查） |

**发一个版本**：开一个 PR，改 `Cargo.toml` 的 `version` 和 `display-version`（连同 `Cargo.lock` 和第三方声明），新增 `docs/releases/v<版本>.md`（中文和下载表在前，英文折叠在后），合并即可。之后没有手动步骤。

发布前挡住坏版本的检查，任何一项失败都不会发布：

- `plan`：版本号必须比已发布的最新版新，标签必须对应版本号。
- 全部检查任务：三平台无窗口、Windows 桌面、四个 Unix 原生桌面、Linux 数据面实测。
- 打包任务：版本与架构核对，Linux/macOS 对要发布的程序做版本和回环转发验证，Windows 7 安装器实装并过流量。
- `upgrade`：用这次打出的 Windows、Linux x64（deb、rpm）、macOS Apple 芯片安装包覆盖上一个正式版，核对旧程序关闭、开机服务换新、用户数据不变。
- `checksums`：文件清单恰好 29 个安装与便携文件。
- `publish`：先传到草稿，GitHub 上每个文件的 SHA-256 与本地一致才公开。

没覆盖：实机的界面和驱动、ARM64 和真实 Windows 7、macOS Intel 与 ARM64 Linux 的覆盖安装。发出去的版本有问题时，在发布页把它改成预发布版，客户端就不再提示更新。

只有 `publish` 任务和[发布说明同步](../.github/workflows/release-notes.yml)有 `contents: write`。合并后改 `docs/releases/v<版本>.md` 会同步更新已发布版本的正文。发版运行逐个排队，不会中途取消。改工作流时用 `actionlint` 验证，并检查事件、选项、任务依赖和上传路径。静态检查不代表远程运行已成功。

## 分支保护与 PR 检查

`main` 由 GitHub 规则集 [Protect main](https://github.com/cniu6/proxyfilter-gui/rules/29672156)（`enforcement: active`）保护，对网页、`git push`、API 与 PR 合并一律生效。规则如下：

| 规则 | 效果 |
| --- | --- |
| 禁止删除、禁止强推（`deletion`、`non_fast_forward`） | `main` 不能被删除，历史不能被强制改写 |
| 必须经 PR（`pull_request`） | 所有人（含管理员以外协作者）只能通过 PR 修改 `main`；合并前需 1 个批准，合并方式允许 merge、squash、rebase |
| 必需状态检查（`required_status_checks`） | 仅要求 `PR Quick (ubuntu-latest)` 通过（已完成远端规则集切换） |
| 分支必须最新（`strict_required_status_checks_policy`） | PR 分支必须先与最新 `main` 同步（无冲突、基于最新提交检查通过）才能合并，避免合并后才发现冲突 |
| 绕过（`bypass_actors`） | 仓库管理员（RepositoryRole 5，`bypass_mode: always`）可绕过全部规则，用于紧急直推或自行合并 |

PR 检查分为轻、重两个只读工作流（均 `contents: read`，不构建 release、不上传制品、不发布；同一 PR 的新推送会取消旧运行）：

1. **[PR Check](../.github/workflows/pr-check.yml)**：在 PR 向 `main` 打开、同步提交、重新打开或从草稿转为就绪时自动触发（也支持手动 `workflow_dispatch`），只使用 1 台 `ubuntu-latest`：

| 检查名 | 运行环境 | 内容 |
| --- | --- | --- |
| `PR Quick (ubuntu-latest)` | Ubuntu | 先对比变更文件：仅改动 `docs/`、`*.md`、`LICENSE` 或图片时几秒内直接通过；仅改动非 `distribution.rs` 关联的 `.github/` 或辅助脚本时跳过 Rust 编译与测试；仅改平台/打包元数据时只跑 `python3 -I scripts/check-build-metadata.py`；涉及 Rust/`Cargo.*` 或受守卫工作流时复用共享缓存与 `cargo-nextest`，运行 `cargo fmt --all -- --check`、`cargo nextest run`、`cargo test --doc`、引擎特性检查及元数据核对 |

2. **[PR Full Check](../.github/workflows/pr-full.yml)**：平时不对普通 PR 启动（job 级跳过，不占机器），仅在给非草稿 PR 加上 `run-ci` 标签（及后续推送/重开/转为就绪，忽略其他无关标签）、每晚定时（UTC `19:23`）或手动 `workflow_dispatch` 时运行；PR 阶段先由轻量 `changes` 任务（`dorny/paths-filter`）生成动态平台矩阵，仅启动受改动影响的系统 runner：

| 检查名 | 运行环境 | 内容 |
| --- | --- | --- |
| `Detect affected platforms` | Ubuntu | PR 上按改动路径输出受影响的矩阵与任务开关（`schedule` / `workflow_dispatch` 全量运行） |
| `Full Headless (ubuntu-latest)` | Ubuntu | 仅定时或手动触发时运行（PR 阶段已由 `PR Quick` 覆盖） |
| `Full Headless (macos-latest)` / `(windows-latest)` | macOS / Windows | 复用共享缓存与 `cargo-nextest`，运行 `nextest`、`--doc` 与引擎特性检查；再用真实驱动、路由和筛选器跑 [host_engines](../crates/proxyfilter-engine/tests/host_engines.rs)：Windows 的 TUN、WinDivert、WFP 防火墙，macOS 的 TUN 和 pf |
| `Full Linux data plane` | Ubuntu 24.04 | 用 [run-all.sh](../scripts/netns/run-all.sh) 在临时网络命名空间里跑真实分流与出口实测（见[Linux 数据面实测](#linux-数据面实测)） |
| `Full Windows desktop` | Windows | 复用共享缓存与 `cargo-nextest`，运行 `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`nextest`、`--doc` 与版本元数据核对 |
| `Full desktop (ubuntu-22.04)` / `(macos-15)` | Ubuntu / macOS | 通过[共享动作](../.github/actions/check-unix-desktop/action.yml)（复用 `setup-rust-cached`）检查 Unix 原生桌面构建、版本与双栈回环 |

3. **辅助工作流（共享复合动作与安全/稳定性守卫，所有第三方 Action 均锁定 40 位 commit SHA）**：
   - **[setup-rust-cached](../.github/actions/setup-rust-cached/action.yml)**：统一安装 Rust stable、`Swatinem/rust-cache` 缓存和可选 `cargo-nextest`；`ci.yml` 只有在 `main` 上的运行保存缓存，标签运行只恢复。要在任务里直接调用它：套在另一个复合动作里时，缓存只恢复、不保存。
   - **[CI Retry](../.github/workflows/ci-retry.yml)**：监听 `ProxyFilterGUI` 与 `PR Full Check` 完成事件，仅在 `run_attempt == 1` 且全部未通过任务均为 macOS 任务、失败日志或检查注释匹配已知瞬时故障（如托管 Runner 排队未分配 `not acquired by Runner`、`MetalToolchain` 下载失败、网络超时、50x、未来 `CloudKit`/`stapler` 掉线等）时自动重跑一次；编译/测试失败或手动取消均不重试。
   - **[Security](../.github/workflows/security.yml)**：基于公开仓库免费的 GitHub Advanced Security，按改动路径与频率分层触发（忽略文档/图片；`zizmor` 和 `CodeQL (actions)` 仅在 `.github/**` 变更、每周定时或手动时运行；`dependency-review` 仅在 PR 改动 `Cargo.toml`/`Cargo.lock` 时运行；`CodeQL (rust, build-mode: none)` 仅在 `push main`、每周定时、手动或带 `run-ci` 标签的非草稿 PR 上运行；`gitleaks` 在 PR、`push main` 与手动时扫描提交）。

维护提示：

- 修改 `pr-check.yml` 的任务名时，必须同步更新规则集里的必需状态检查 `context`，否则 PR 会因找不到检查而无法合并。
- 从旧 4 项必需检查（`PR Headless (ubuntu-latest)`、`PR Headless (macos-latest)`、`PR Headless (windows-latest)`、`PR Windows desktop`）切换时，应先合并本改动到 `main`，再立即把远端规则集 `29672156` 的 `required_status_checks` 更新为 `["PR Quick (ubuntu-latest)"]`；不要提前修改远端规则集，否则旧分支会卡在等待新检查名。
- 当前 `main` 上若存在 `require_extra_approval_for_unattributed_changes: true`（GitHub 默认），Copilot 无人工协作者开的 PR 会额外要求一个批准。
- 仓库管理员自己开的 PR（例如 PR #2、PR #3）可被管理员自行合并（绕过），但 CI 检查失败或分支落后的状态仍会显示在 PR 页面上作为合并前参考。
- 修改规则集用 `gh api repos/cniu6/proxyfilter-gui/rulesets/29672156` 或仓库 **Settings → Rules → Rulesets** 页面。

## 本地命令

在仓库根目录执行。使用当前 Rust stable 和随仓库提交的锁文件。Windows 桌面需 MSVC C++ 构建工具、Windows SDK、`rustfmt` 和 `clippy`。首次构建要下载依赖，发行构建比增量检查耗时长。

```powershell
# 记录验证环境
rustc -Vv
cargo -V
git rev-parse HEAD

# 无窗口测试。Linux、macOS 也执行这一组
cargo test --locked --workspace --no-default-features
cargo check --locked -p proxyfilter-engine --no-default-features
cargo check --locked -p proxyfilter-engine --all-targets --all-features

# Windows 默认桌面构建
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release -p proxyfilter --bin proxyfilter
```

局部修改可先执行 `cargo test --locked -p proxyfilter-core -p proxyfilter-engine`。上面的 `cargo check` 只做编译检查。复现全特性引擎测试用 `cargo test --locked -p proxyfilter-engine --all-features`，不安装或启动驱动。`--no-default-features` 省去 GPUI 编译，不等于已验证各平台的桌面窗口。

[TCP 集成测试](../crates/proxyfilter-engine/tests/mixed_tcp.rs)和 [UDP 集成测试](../crates/proxyfilter-engine/tests/udp_associate.rs)使用本地回环端点。可单独执行 `cargo test --locked -p proxyfilter-engine --test mixed_tcp --test udp_associate`，检查握手、转发、DNS、防环、规则切换、用量与释放。测试不会验证真实公网代理的兼容性。

Linux 上复测真实分流用 `scripts/netns/run-all.sh`，它在临时网络命名空间里跑按程序重定向和出口实测，需要 `sudo`，见[Linux 数据面实测](#linux-数据面实测)。

## 规则预览与 100 毫秒目标

```powershell
# 内置示例应命中 Block 并显示 hits=unchanged，不需要代理、网络或本地配置
cargo run --locked -p proxyfilter-core --example rule_preview
# 自定义试算需要一份本地 TOML 或 JSON 配置，最后一个参数是已知目标 IP
cargo run --locked -p proxyfilter-core --example rule_preview -- profile.toml editor.exe files.example.org 443 tcp 192.0.2.5
# 输出微秒。有任一组 p99 超过 100 ms 则 --check 返回失败
cargo run --locked --release -p proxyfilter-core --example rule_bench -- --check
```

[预览](../crates/proxyfilter-core/examples/rule_preview.rs)使用传入的进程名或路径。`-` 表示未知。协议可选 `tcp`、`udp`、`quic`。预览不查询 DNS，也不证明出口可用。[基准](../crates/proxyfilter-core/examples/rule_bench.rs)对 100、1,000、10,000 条规则分别测量。每组预热后各执行 100 次单动作修改和端口修改重建，再执行 2,000 次查询（80% 命中）。记录每组 p50、p95、p99、最大值和环境。单写后单读，不计输入复制、配置解析、磁盘、UI 或网络时间。测试结果不代表端到端延迟保证。

2026-12-19 加入按目的地的[规则索引](../crates/proxyfilter-core/src/rules/host_index.rs)后复测（Ubuntu 24.04.5，内核 6.18.44，4 核，rustc 1.97.0，`--release`）。基准里七成规则只按程序匹配，这部分仍要逐条检查，所以查询的提升主要来自域名和网段规则：

| 规则数 | 查询 p50 / p99，`main` 的 `5804241` | 加索引后 |
| --- | --- | --- |
| 100 | 0.41 / 0.70 µs | 0.45 / 0.71 µs |
| 1,000 | 2.05 / 3.98 µs | 1.15 / 2.97 µs |
| 10,000 | 26.6 / 73.5 µs | 8.6 / 29.1 µs |

另用只含域名和网段的规则集（一万到一百万条）测单次查询：加索引前一万条约 0.27 毫秒、十万条约 3 毫秒，加索引后各档都在 0.25 到 0.6 微秒。一百万条域名规则的进程内存约 213 MB，加索引前约 94 MB。[随机对比测试](../crates/proxyfilter-core/src/rules/index.rs)固定了索引与逐条扫描选出同一条规则。

## 隔离运行

用独立目录，勿复用个人配置。以下示例让系统选一个回环端口并在写入配置前释放。若端口随后被占用，程序应报错，换新目录和端口重试。不要终止占用者。测试默认动作设为 `Block`，不需要公网连接或修改系统网络。

```powershell
$exe = (Resolve-Path .\target\release\proxyfilter.exe).Path
$dir = Join-Path $env:TEMP ("proxyfilter-check-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
$reservation = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$reservation.Start()
try { $port = $reservation.LocalEndpoint.Port } finally { $reservation.Stop() }
@"
schema_version = 3
mixed_listen_addr = "127.0.0.1:$port"
default_action = "Block"
"@ | Set-Content -LiteralPath (Join-Path $dir 'config.toml') -Encoding ascii
$run = Start-Process -FilePath $exe -ArgumentList "--headless --data-dir `"$dir`" --run-for 3" -Wait -PassThru
if ($run.ExitCode -ne 0) { throw "启动或退出失败，退出码为 $($run.ExitCode)" }
```

桌面构建用 `--headless` 跳过窗口。`--run-for` 只适用于无窗口模式，接受 1–86400 整秒。正常退出后可用同一目录做桌面验收。不要让多个实例同时写入同一目录。

```powershell
$app = Start-Process -FilePath $exe -ArgumentList "--data-dir `"$dir`"" -PassThru
# 窗口显示后，按需读取当前工作集与文件字节数
(Get-Process -Id $app.Id).WorkingSet64
(Get-Item -LiteralPath $exe).Length
```

## 验收记录

| 需求 | 重点及判定 |
| --- | --- |
| 双语与诊断 Release | 本机构建 Windows Release 单文件 15,181,824 字节，SHA-256 `D54E619C0C3F14477649963811C336A43835F17CE1E34524EF8C4DC23CEF4997`。隔离目录分别以英文偏好与默认系统语言运行 `--help`，并以英文偏好 `--headless --run-for 2` 正常退出。九页实窗验收见[R12/R13 实窗验收](R12_WINDOW_ACCEPTANCE.md)；此前 `7d976d1` 构建为 `58EF0A6A…66FCA`，两者仅差高级防护页的 UDP 443 与 QUIC 文案 |
| 双语与诊断实现基线 | `2b426ed`：默认工作区 121 应用 + 58 核心 + 38/16/7/4 引擎与示例测试全部通过，严格 Clippy 与格式检查通过。隔离命令行核对英文/中文帮助、`PF1105` 与 `PF3000` 提示、`preferences.toml` 原件保留及 `logs/` 下六位事件码。这是自动化与命令行证据，不代表窗口逐页验收 |
| R1、R3、R4 | 检查端口冲突、重复启停、分帧与合帧、上游拒绝、自连、重复 DNS、UDP 控制连接断开。被拒绝时目标不得收到被拦截的有效负载 |
| R2、R9 | 核对优先级、进程路径、域名标签边界与 CIDR。用新请求确认更新，不以旧连接或纯预览代替真实命中 |
| R5 | Windows 先验证本地 PID/路径和回环套接字。双物理网卡的出口、断网与恢复需授权的独立测试环境 |
| R6、R7 | 核对已知字节数与重启后账本。分别用旧版本、损坏文件、未知字段和冲突端口复测。检查失败启动和空闲退出不改写用量账本或备份。PPX 和 YAML 既测等价往返，也测拒绝不支持的语义 |
| R8 | 检查窗口、浅深色、小尺寸、表单和错误提示，确认未启多个后台服务。记录系统版本、分辨率、显示缩放、负载和测量时点。工作集不是私有内存 |
| R10 | 区分本地静态检查与手动远程结果。仅在有授权的 `build` 运行后核对下载内容 |
| R11 | 只允许选择运行中的回环端口。验证切换端口时保留最早的备份，退出时若其他应用已接管，则保留其他应用的设置 |
| R12 | 2026-12-13 已在 Release 构建做九页实窗验收：中英两种语言、深浅主题、1216×819 与 780×579 两种尺寸、语言切换、日志二次确认均通过，见[R12/R13 实窗验收](R12_WINDOW_ACCEPTANCE.md)。隔离命令行另核对英文、中文与未知选项。未覆盖输入法、高 DPI、多屏、系统显示语言切换后重启、新建节点/规则等写操作 |
| R13 | 用合成标记触发启动、端口、保存与日志错误，检查用户提示、标准错误和落盘字段。复测目录锁、并发、轮转、过期、留存调整与清理取消。对比无关文件、账本和备份。仅在隔离测试子进程验证 panic 事件，不推断所有崩溃均可留档 |

### 本机系统代理与独立端口

[独立代理端口](PROXY_PORTS.md)的自检只使用回环入口。单独运行 `cargo test --locked -p proxyfilter-engine --lib system_proxy::ownership`，可以用内存中的模拟设置验证端口切换、部分写入失败、恢复失败重试和外部应用接管。实际操作系统的写入与还原需在隔离机另行验收。当前程序不提供旧 PAC URL。

每次记录提交号、系统与工具链、命令或手工场景、预期、实际结果，以及失败或未测原因。测试日志和截图需脱敏。

## 规则页与配置档案改版验证记录

基线：`81d569b`（main）+ 已并入的 `d240e80`（来自分支 `desktop-redesign-phase2`，规则页「列表筛选/原规则不在本页」）+ 工作区未提交改动；HEAD `d8b99be556cf81fe9aa2fdb84a1078a50f439e68`（Cascade snapshot，与 `81d569b` 内容一致）。

环境：Windows 11 Pro 10.0.26300（与第二阶段起点补测同机）；rustc 1.99.0 (b940084d7 2026-09-28) x86_64-pc-windows-msvc，LLVM 23.1.1；cargo 1.99.0。以下命令均加 `--locked --offline`。

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo check --workspace --all-targets` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 警告 |
| `cargo test --workspace` | 345 通过 / 0 失败（proxyfilter 182、core 85、engine lib 48、mixed_tcp 17、udp_associate 9、udp_limits 4） |
| `cargo test --workspace --no-default-features` | 204 通过 / 0 失败（proxyfilter 41、core 85、engine 48 + 17 + 9 + 4） |
| `cargo check -p proxyfilter-engine --no-default-features` | 通过 |
| `cargo check -p proxyfilter-engine --all-targets --all-features` | 通过 |
| `cargo test -p proxyfilter-engine --all-features` | 78 通过 / 0 失败 |
| `cargo build -p proxyfilter`（debug） | 通过，**未运行产物** |
| `cargo run -p proxyfilter-core --example rule_preview` | 输出 `hits=unchanged` |

`rule_bench --check`（release，单线程，先更新后查询，查询命中率 80%，单位 µs；不计磁盘、界面与网络；样本 action、rebuild 各 100 次、lookup 2,000 次）：

| 规则数 | 项 | p50 | p95 | p99 | 最大值 | p99 ≤ 100 ms |
| --- | --- | --- | --- | --- | --- | --- |
| 100 | action | 15.100 | 18.600 | 26.500 | 178.400 | 是 |
| 100 | rebuild | 46.300 | 80.900 | 127.400 | 155.900 | 是 |
| 100 | lookup | 0.500 | 0.700 | 0.800 | 0.900 | 是 |
| 1000 | action | 172.400 | 296.400 | 389.900 | 413.200 | 是 |
| 1000 | rebuild | 569.100 | 932.300 | 1006.100 | 1200.700 | 是 |
| 1000 | lookup | 2.100 | 4.700 | 5.700 | 20.100 | 是 |
| 10000 | action | 2701.400 | 3602.000 | 3802.800 | 3839.100 | 是 |
| 10000 | rebuild | 10770.300 | 18366.300 | 25058.100 | 30741.500 | 是 |
| 10000 | lookup | 29.400 | 65.300 | 145.300 | 298.600 | 是 |

9 组 p99 均低于 100 ms。与既有基线（1 万条规则 p99：动作更新 21.37 ms、端口重建 42.88 ms、查询 1.80 ms）相比本次更低；两者为不同次运行、不同提交，只作量级参照，不代表确定的提升比例。

### 未执行项

- **没有启动桌面程序做任何实窗验证**（用户明确要求不要启动）。四种排版样式、快捷栏下拉、编辑器、三种选择器、模板菜单、档案页、行点击/双击/键盘交互、浅深主题与两种窗口尺寸全部**未实窗验证**，须按[规则页与配置档案验收清单](RULES_PAGE.md#验收清单)人工确认。
- 未验证：真实双网卡出口、第三方客户端互操作、高 DPI、多屏。

启动独立实例（不要使用个人配置目录）：

```powershell
cargo run -p proxyfilter -- --data-dir <独立临时目录>
```

## 第三阶段与桌面磨砂重构验证（2026-12-15）

基于基线 `47c17d3` 之后完成的视觉令牌外部化（`resources/theme.json`）、后台配置/网卡/档案异步命令、规则 `::ffff:` 试算对齐、`AdaptiveGroup` 协议兼容性检查、`TaskbarCreated` 托盘恢复、单实例唤醒与 IPv6 `[::1]` 上游集成回归：

- **编译与静态检查**：`cargo fmt --all -- --check`、`cargo clippy --offline --workspace --no-default-features -- -D warnings`、`cargo clippy --offline --workspace --all-targets -- -D warnings` 均零警告通过；`cargo check --offline --workspace --no-default-features` 通过。
- **隔离 Release 构建**：Windows x64 Release（`$env:TEMP\proxyfilter-verify-target\release\proxyfilter.exe`）`17,093,632` 字节，SHA-256 `1F4AAE450E099CF1325EDE9DF79C2DC70B54313E0865988187E5881FF413D913`。
- **DWM 桌面合成截图验收**（`verify_glass.ps1` / `verify_full.ps1`）：
  - **全部 9 页**（Dark Acrylic `1200×780`）、**Dark/Light Acrylic & Mica**（总览、规则、防护、设置含底部后台服务/诊断/关于卡片）、**首次引导弹窗**、**全英文界面**（0 汉字残留）、**`760×540` 窄窗**及 **`125%` 界面缩放**（总览与设置页）均通过视觉检查，无裁切、重叠或低对比度文本。
- **同一进程托盘与转发闭环**：随机空闲端口 HTTP CONNECT 连续回显测试下，关闭前 WS `81.20 MB` → 托盘隐藏 WS `3.07 MB`（转发不中断）→ 同目录二次启动自动唤醒原窗且第二进程返回 0 退出，恢复后 WS `14.23 MB` → 托盘退出命令返回 0 并立即释放监听端口。
- **未覆盖项**：管理员 UAC 提权安装/控制 Windows Service 全流程实机测试、Windows 10（Build `< 22621`）真机、多显示器跨 DPI 拖动、中文输入法候选框位置，以及 GitHub Actions 远程手动 `workflow_dispatch`。

## 品牌图标、JSON 多语言与 Argus 视觉精修验证（2026-12-15）

完成全套品牌图标（[logo.svg](../crates/proxyfilter/resources/logo.svg)、[icon.ico](../crates/proxyfilter/resources/icons/icon.ico)、[build.rs](../crates/proxyfilter/build.rs) Win32 资源嵌入、`WM_SETICON`、3× 超采样托盘图标与统一 `1.8 px` Lucide 图标）、4 语种与外部扩展 JSON 语言包、总览 4 卡 `Sparkline`、26 px 底栏与浅色磨砂对比度精修，并修复 `mixed_tcp::policy` IPv6 SOCKS5 用例在任务退出前采样字节的竞争：

- **全量检查与测试（所有代码修改完成后执行）**：
  - `cargo fmt --all -- --check`、`git diff --check` 通过；
  - `cargo clippy --offline --workspace --no-default-features -- -D warnings` 与 `cargo clippy --offline --workspace --all-targets -- -D warnings` 均零警告通过；
  - `cargo test --offline --workspace --no-default-features`：共 **242** 通过 / 0 失败（`proxyfilter` 70、`proxyfilter-core` 93、`proxyfilter-engine` 48、`mixed_tcp` 18、`udp_associate` 9、`udp_limits` 4）；
  - `cargo test --offline --workspace --all-targets`：共 **449** 通过 / 0 失败（`proxyfilter` 277、`proxyfilter-core` 93、`proxyfilter-engine` 48、`mixed_tcp` 18、`udp_associate` 9、`udp_limits` 4）。
- **最终 Windows x64 Release 产物**：`target\release\proxyfilter.exe` 为 `16,759,296` 字节，SHA-256 `DB65FBEFE1F5FC8004689F3CAF205991EAC2EA0388A74E88746CBD1C296269DE`（含嵌入式 `VERSIONINFO` 与 `ICON` 资源）。
- **两轮 28 张实窗截图视觉复核与托盘闭环**（在随后 1 行设置描述换行微调前的同批 Release 构建 `023F1F2EDB31702D4E2858E013A62CB558B9A51934CCE3C4ADE435798F672B1E` 执行，`icons=1`）：
  - 首轮 QA 检出标题栏/欢迎窗 `svg()` 无着色空白、总览 Card 2/3 数据绑定、`zh-TW` 极少量简体字残余、自定义 JSON 包 `meta.name` 识别及浅色磨砂对比度偏柔问题，已全数修复并通过第二轮 28 张复拍复核；
  - 覆盖 9 页 Dark Acrylic、4 页 Light Acrylic、Dark Mica、欢迎弹窗、`en`、`zh-TW`、`ja-JP`、外部包 `fr-EXT` 键值覆盖与英文兜底、`760×540` 窄窗及 `125%` 缩放，以及 `--headless`（11.50 MB WS / 2.84 MB Priv）、`--minimized`（2.14 MB WS）、托盘最小化（3.36 MB WS）与唤醒回显（26.09 MB WS）和退出释放端口。
- **未覆盖项**：`makensis` 安装包实装（本地缺 NSIS）、真实系统显示语言切换重启、桌面运行期真实崩溃日志 `PF9000` 计数展示、Windows 10/多屏 DPI/IME 及管理员 UAC 提权 Windows Service 全周期实操。

## 引擎、总览拓扑、纯内存日志与体验精修验收（2026-12-15）

完成侧栏收拢至 7 项（移除「网卡出口」、侧栏按钮禁用 `tab_stop` 并在点击后 `window.blur(cx)` 消除切页残留焦点框）、总览 TCP/UDP 拆分数与可视化分流拓扑、`boot_desktop` 会话级统计与默认监听关闭（「代理分流引擎」可持久化自启开关）、`UdpPolicy::FollowRules` / `QuicFallbackPolicy::FollowRules` 统一默认规则转发与下拉框对齐、空规则引导页改版、代理内核（`FlClash`、`v2rayN`、`Clash`、`Xray`、`sing-box`）与 `svchost.exe:53` 防环运行时直连旁路、`windows_peer` 表与路径静态缓冲区复用（借鉴 `ProxyBridge` `g_pidtbl_buf`）、SCM 故障自动重启（`SERVICE_CONFIG_FAILURE_ACTIONS`）以及「设置 → 实时内存日志（10 MiB 上限不落盘）」子页签：

- **全量检查与测试（代码定稿后运行）**：
  - `cargo fmt --all -- --check` 通过；
  - `cargo clippy --offline --workspace --no-default-features -- -D warnings` 与 `cargo clippy --offline --workspace --all-targets -- -D warnings` 均零警告通过；
  - `cargo test --offline --workspace --no-default-features`：**252** 通过 / 0 失败（`proxyfilter` 71、`proxyfilter-core` 99、`proxyfilter-engine` 50、`mixed_tcp` 19、`udp_associate` 9、`udp_limits` 4）；
  - `cargo test --offline --workspace --all-targets`：**464** 通过 / 0 失败（`proxyfilter` 283、`proxyfilter-core` 99、`proxyfilter-engine` 50、`mixed_tcp` 19、`udp_associate` 9、`udp_limits` 4）。
- **隔离 Release 产物**：`$env:TEMP\proxyfilter-verify-target\release\proxyfilter.exe` 为 `17,142,784` 字节，SHA-256 `587F6F7A4F5B738470B01DDEF0D22A4818BBD200FC934D55C4FE075BB3EB4BF7`。
- **Release 实窗与回环流量 QA（11 张 `1200×780` 截图）**：
  - 验证默认启动监听关闭（`已停止`）、7 项侧栏切换至设置无聚焦框残留、规则页空态引导卡、代理分流引擎、高级防护下拉框及自动旁路开关、真实回环 `pwsh.exe` 转发后的 `TCP 1 · UDP 0` 活跃统计与总览「可视化分流拓扑」，以及「设置 → 实时内存日志」内存计数、分类筛选和实时连接/引擎记录（覆盖 Dark Acrylic 简体中文与 Light 英文）；
  - 首轮曾因脚本点击偏移未切入实时内存日志子页签，修正坐标并重采复核通过。
- **未覆盖项**：`FlClash.exe`/`v2rayN.exe`/`svchost.exe:53` 本机真实进程串联实窗未实机抓包（已由核心与路由单测覆盖）、管理员提权现场触发 SCM `SC_ACTION_RESTART` 进程终止恢复、`makensis` 安装包构建及远程 GitHub Actions。

## 配置弹窗、代理组、显式规则优先级与进程快照弹窗验收（2026-12-15）

完成五项核心架构与界面升级：移除侧栏独立「配置管理」页签并将全部档案/TOML 编辑/原生文件对话框导入收归分流规则页 **配置与文件** 弹窗（`AppConfig.schema_version = 4`、`RoutingProfile.profile_version = 2` 向下兼容 v1 与扩展映射）；`ProxyGroup`（`Manual` / `AutoFastest` + `tolerance_ms` / `Failover` / `LoadBalance`）作为一等节点接入核心引擎与代理节点/规则动作选择器；规则编辑器「基本」新增显式 `priority` 整数输入、快捷预设与实时 `shadowed_by` 遮蔽警告（四套列表样式显示权重与遮蔽徽章）；动作节重构 **UDP / QUIC 独立分流策略** 场景卡片与一键防 QUIC 泄漏预设；新增「读取进程」一次性静态冻结快照大弹窗（按实时速率优先、连续滚动条、多选 + `Shift` 连选 + 全选、捕获活跃端口/协议与绑定网卡）。

- **全量检查与测试（全部代码修改完成后运行）**：
  - `cargo fmt --all -- --check`、`git diff --check` 通过；
  - `cargo clippy --offline --workspace --no-default-features -- -D warnings` 与 `cargo clippy --offline --workspace --all-targets -- -D warnings` 均零警告通过；
  - `cargo test --offline --workspace --no-default-features`：**248** 通过 / 0 失败（`proxyfilter` 70、`proxyfilter-core` 97、`proxyfilter-engine` 49、`mixed_tcp` 19、`udp_associate` 9、`udp_limits` 4）；
  - `cargo test --offline --workspace --all-targets`：**460** 通过 / 0 失败（`proxyfilter` 282、`proxyfilter-core` 97、`proxyfilter-engine` 49、`mixed_tcp` 19、`udp_associate` 9、`udp_limits` 4）。
- **隔离 Release 产物**（本机默认 `target\release\proxyfilter.exe` 因运行中进程未覆盖，测试编译至 `$env:TEMP\proxyfilter-verify-target\release\proxyfilter.exe`）：`17,078,272` 字节，SHA-256 `B6F0DFA0FF1B98A351E03CBDFF715481E090DCA026545D70D17135D514031DD0`。
- **实窗多轮视觉 QA（`1200×780` 17 张截图 + `05` / `14–17` 置顶无遮挡复拍）**：
  - 验证移除「配置管理」侧栏（保留 8 个导航项）、经典/卡片/紧凑/流程四套规则列表（含权重徽章、遮蔽标签与单一 `UDP:` 前缀）、**配置与文件** `.toml` 编辑校验弹窗与已存 v2 档案加载、**一次性进程快照**弹窗（72 进程静态采集、5 列布局、速率优先与全选/带入端口按钮）、规则编辑器权重预设 + **UDP / QUIC 独立分流策略**卡片、代理组面板（含 `±60 ms · ≤1200 ms` 容差徽章与分组编辑器成员排序），以及 Dark/Light Acrylic 主题和 `zh-CN` / `en` / `zh-TW` / `ja-JP` 四语种；
  - 本轮由 QA 检出的经典/紧凑表窄列遮蔽重叠、双 `UDP: UDP:` 前缀、`配置与文件` 缺失图标、选中节点行低对比度与默认行英文/日文折行问题均已代码修复并在复拍中复核消除；`en`/`ja-JP` 个别长规则名、长动作胶囊及日文表头 `アプリケーシ...` 存在预期内的省略号截断，功能及文本均清晰可辨。
- **未覆盖项**：`Shift + 点击` 跨行连选与原生 Win32 打开/保存文件对话框未在脚本模拟真实鼠标键盘组合触发（连选逻辑已在 `proc_modal::tests` 单元测试覆盖）；默认 `target\release\proxyfilter.exe` 因进程锁未原地重写；本地改动尚未推送或触发远程打包。

**macOS 桌面适配（本次提交）。** 在 macOS 26.6.2 aarch64 本机实测（rustup stable-aarch64-apple-darwin 工具链，debug 构建），隔离数据目录 + 仅回环端口，未触碰系统路由/代理/启动项。`cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets`、`cargo check --locked -p proxyfilter-engine --no-default-features` 与 `--all-targets --all-features`、`cargo test --locked --workspace`（487 项全过）与 `--no-default-features` 均通过；`cargo clippy --locked --workspace --all-targets` 仅有 macOS 上既有的 Windows 分支死代码警告（`service.rs`、`system.rs`、`app_icons.rs` 测试导入等），本次未新增，严格模式 `-D warnings` 需在 Windows 复核。

- 新增用例：[托盘 macOS 侧](../crates/proxyfilter/src/tray/mac.rs)的图标 PNG 编码与唤醒套接字路径，[界面偏好](../crates/proxyfilter/src/ui/prefs.rs) `window_geometry` 的解析回环与损坏值拒绝。
- 实窗验证（截图见会话记录，未归档）：菜单栏托盘图标与中文/英文菜单、菜单「隐藏到系统托盘」与「打开」互逆且页面状态保留、红绿灯关闭在 `close_to_tray` 开启时隐藏到托盘而非退出、关闭时直接退出（`close_to_tray` 关闭）、同数据目录二次启动唤醒已有实例并静默退出（退出码 0）、崩溃残留的唤醒套接字被安全替换、托盘「退出」完全结束进程并清理套接字、最小化到 Dock 后经托盘召回（`deminiaturize`）、`--minimized` 后台启动再召回、标题栏拖动与双击缩放/还原循环、`window_geometry` 跨重启精确恢复、三次连续隐藏/打开往返无渲染异常、760×540 窄窗全部六个页面适配（分段控件换行不挤压）、浅色/深色与简体中文渲染。未覆盖项：Windows 实窗与高 DPI 复核、macOS 多显示器几何夹取的实机遍历、Dock 图标点击唤醒（`on_reopen` 已接线但未以 .app 包形式实机触发，CLI 启动无 Dock 图标）。注：macOS「点击壁纸显示桌面」会把窗口推向屏外，属系统行为；托盘召回会自动把 frame 夹回屏幕可见区（无 Dock 图标时用户没有其它还原路径）。

## Windows TUN 出站防回环、进程归属与协议栈验证（2026-12-16）

基于主线 `f9a0b61` 完成三组引擎修复与文档同步：Windows TUN 出站物理网卡钉选（`OutboundGuard::WindowsUnicastIf { v4, v6 }`，安装分裂路由前通过 `GetBestRoute2`/`ConvertInterfaceLuidToIndex` 发现物理默认出口并拒绝回环、零/自身 LUID 或零索引，非回环出站按 `IP_UNICAST_IF` 网络字节序 / `IPV6_UNICAST_IF` 主机字节序绑定，跳过回环目标与显式 `DirectNic`/`via_nic` 覆盖，并补 macOS `BoundInterface(0)` 拒绝）；Windows 非回环 `SYN_SENT | ESTABLISHED` TCP 与 `GetExtendedUdpTable` UDP 进程归属（保持 `lookup_tcp_peer` 严格回环 `ESTABLISHED`，新增 Linux `/proc` `udp_owner`，并修复 WinDivert `self_pid` 豁免与进程规则归属）；TUN 协议栈拆出 `tun/upstream.rs`，补齐无认证 SOCKS5 `UDP ASSOCIATE` 中继（含中继主机校验、上游防环、HTTP/无 UDP/缺失节点严格 fail-closed 阻断与失效/空闲会话回收）及 TCP `pending_rx`/通道余量背压、半关闭排空与客户端 RST 退出。

- **验证环境**：Windows 11 26H2（`10.0.26300.10253`，x86_64）；`rustc 1.98.0 (88d9e12ae 2026-08-18)`、`cargo 1.98.0 (797e8a9bc 2026-08-05)`、`stable-x86_64-pc-windows-msvc`；VS 2022 Build Tools `17.14.37614.0`（MSVC `14.44.35207`）、Windows SDK `10.0.26100.0`。
- **全量检查与测试（全部代码与文档定稿后执行，零改动 `Cargo.toml`/`Cargo.lock`）**：
  - `git diff --check` 与 LF 行尾检查通过（全部变更文件 0 处 CRLF）；
  - `cargo fmt --all -- --check` 通过；
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` 零警告通过；
  - `cargo check --locked -p proxyfilter-engine --no-default-features` 通过；
  - `cargo check --locked -p proxyfilter-engine --all-targets --all-features` 通过；
  - `cargo test --locked --workspace --no-default-features`：**298** 通过 / 0 失败（`proxyfilter` 72、`proxyfilter-core` 101、`proxyfilter-engine` 90、`mixed_tcp` 22、`udp_associate` 9、`udp_limits` 4）；
  - `cargo test --locked --workspace`：**509** 通过 / 0 失败（`proxyfilter` 283、`proxyfilter-core` 101、`proxyfilter-engine` 90、`mixed_tcp` 22、`udp_associate` 9、`udp_limits` 4）；
  - **新增引擎专项测试**：共 22 项，其中 Windows 可运行的 **20/20** 全部通过（WS1 5 项 + WS2 6 项 + WS3 9 项，涵盖 `IP_UNICAST_IF` 实测绑定、路由谓词、`SYN_SENT`/UDP 精确与歧义归属、`MockTunDevice` SOCKS5 `UDP ASSOCIATE` 中继与 fail-closed、1.2 MiB TCP 背压与同时关闭排空、失效 UDP 会话回收、客户端 RST 退出与上游防环）；另 2 项条件编译测试分别为 macOS `bound_interface_rejects_zero_index_on_macos` 与 Linux `udp_owner_prefers_exact_and_rejects_ambiguous_wildcards`。
- **未覆盖项**：
  - 管理员提权下加载真实签名 `wintun.dll` 与 `WinDivert.dll`/`WinDivert64.sys` 的实机抓包端到端验收（所有本地单测均使用隔离回环或 `MockTunDevice`，未修改宿主机路由表、系统代理或加载驱动）；
  - Linux 与 macOS 真实宿主机及 GitHub Actions 远程 `workflow_dispatch` 运行（本次新增的 1 项 Linux 与 1 项 macOS 平台专项测试未在对应系统实跑）；
  - L8 WinDivert 的独立 UDP 中继与 IPv6 中继监听尚未实现；TUN IPv6 与真实双物理网卡出口未覆盖；FakeIP DNS 应答见文末“内置 DNS 与 FakeIP 验证（2026-12-20）”。

## 默认 TUN、按系统列模式与合并 PR #1 验证（2026-12-16）

本轮在 `ef5ac0a`（默认改为 TUN、引擎页按系统列模式与选择指南）上合并 PR #1（`d284076`，Windows TUN 出口钉选、UDP 进程归属、SOCKS5 UDP 中继与 TCP 背压）。合并时保留 macOS libproc 进程归属，以及 UDP 按“已连接且远端相符 > 同地址未连接 > 通配绑定”分档、同档多进程返回未知的查询接口（`lookup_udp_owner(local, remote)`）；其余 Windows 与协议栈实现采用 PR 版本。

- **环境**：Ubuntu 24.04 容器（root），`rustc 1.97.0`；Windows、macOS 只做交叉编译检查。
- `cargo fmt --all --check` 通过；`cargo clippy --workspace --all-targets` 无新增警告（剩余均为合并前已有的未使用项）。
- `cargo test --locked --workspace`：**509** 通过 / 0 失败（`proxyfilter` 285、`proxyfilter-core` 102、`proxyfilter-engine` 87、`mixed_tcp` 22、`udp_associate` 9、`udp_limits` 4）。
- `cargo test --locked --workspace --no-default-features`：**299** 通过 / 0 失败。
- 新增测试：`a_fresh_profile_opens_no_port_and_saved_choices_are_kept`（新配置默认 TUN、不开 PAC 与自动启动，缺字段按 TUN 读取，旧配置保留原模式）、`each_system_lists_only_its_modes_with_tun_first`、`planned_alternatives_are_explained_in_every_language`、`tun_is_the_default_the_port_is_opt_in_and_pac_stacks_on_it`。
- 交叉编译：`cargo check -p proxyfilter --target x86_64-pc-windows-msvc`、`cargo check -p proxyfilter-engine -p proxyfilter-core --tests --target x86_64-pc-windows-msvc` 与 `--target x86_64-apple-darwin` 均通过。
- **Linux 网络命名空间实测**（两个独立 netns 加 veth，服务端 `203.0.113.5`，不碰宿主机路由）：TUN 直连 HTTP 与 UDP 回显正常；按进程 TCP 规则生效；按进程 UDP 规则拦住 `python3.13`、放行复制改名的解释器；停止后 `ip rule` 恢复到三条默认规则，表 1898 与 TUN 网卡均已删除。
- **界面**：Xvfb 下截图核对英文与简体中文引擎页：顶部“当前模式 · TUN”不显示端口；TUN 排第一并带“推荐”“不开端口”；底部指南列出 Linux 已调研的 nftables 与 eBPF 方案并推荐 TUN；打开“本地代理端口”后切到 Mixed，卡片出现地址、测试与系统代理行，标题栏显示 `Mixed · 127.0.0.1:17890`。
- **未覆盖**：Windows 管理员实机加载 `wintun.dll` / WinDivert 与 macOS `utun` 的端到端抓包；TUN 走 SOCKS5 上游的 UDP 中继只跑了 PR 自带的模拟设备测试，未在 netns 中接真实 SOCKS5 上游。

## macOS 适配与托盘完善验证（2026-12-16，PR #2）

本轮修复：macOS 回环进程归属回归（合并漏掉 macOS 分支）、托盘召回前置激活应用本体、About 页权限文案分平台、托盘图标按系统外观自适应明暗（含 Devin Review 发现的「外观翻转不重绘」——外观回调改走 `repaint()` 强制重绘）与 `--service` 在非 Windows 报 PF0008 专属错误。

- **环境**：macOS 26.6.2（aarch64），`rustc 1.99.0 (b940084d7 2026-09-28) stable-aarch64-apple-darwin`；隔离目录 `/tmp/pf-edge`，回环端口。
- `cargo fmt --all -- --check` 通过；`cargo test --locked --workspace` 全绿（含新增 `tile_tone_flips_bitmap_at_fixed_status` 回归测试）；`mixed_tcp` 偶发并发负载 flaky 为既有问题，隔离运行必过。
- 归属回归复现与修复：HEAD 上 5/5 必失败、修复后 3/3 通过；`rank()` 反向四元组不匹配由既有单测 `decodes_tcp_and_udp_records` 断言（服务端已 accept 套接字不会被当客户端）。
- 实窗验证：托盘召回压过 Chrome 到最前（菜单栏切换为 proxyfilter）；浅色/深色菜单栏双向切换托盘图标即时重绘且无需引擎状态变化；非法配置键被拒绝并显示 PF3003 启动失败页（非崩溃）。
- **未覆盖**：Windows 实窗复核（托盘改动在共享模块）；严格 `clippy -D warnings` 需 Windows 复核。

## Linux/KDE 桌面、托盘与单实例唤醒验收（2026-12-16）

本次补齐 Linux StatusNotifier 托盘、抽象 Unix socket 单实例唤醒、X11 隐藏/恢复与置顶、Linux 窗口图标和 `app_id`、XDG 数据目录/旧目录迁移、Linux 字体回退，以及 Linux 设置页平台项裁剪；同时修复自绘关闭按钮不走 `close_to_tray` 的问题。X11 ClientMessage 在短连接关闭前做一次 round-trip，避免 KWin 偶发收不到 `_NET_WM_STATE` 或激活请求。高分辨率 X11 虚拟显示器会从根屏幕尺寸推导量化缩放，但不覆盖显式 `Xft.dpi`、`GDK_SCALE` 或 `GPUI_X11_SCALE_FACTOR`；无合成器时不再退回系统标题栏，而是用 X Shape 裁掉客户端阴影预留，保持全窗口自绘且无黑边。合成器状态和形状连接按窗口生命周期缓存，形状请求只刷新 void 请求，不在界面线程等待服务器往返。Linux 页面进入动画在普通 X11 下可能停在首帧导致页面空白，当前 Linux 使用即时切页。

- **检查**：`cargo fmt --all -- --check`、`git diff --check`、`cargo check --workspace --all-targets` 与 `cargo check -p proxyfilter --no-default-features` 通过；`cargo test -p proxyfilter --features desktop` **297** 通过 / 0 失败。
- **隔离实窗验证**：KDE Plasma X11（2560×1920、192 DPI、无 `_NET_WM_CM_S0` 合成器），debug 构建，独立数据目录与回环配置 `127.0.0.1:17890`，未启动监听，未更改路由、DNS、系统代理、启动项或驱动。StatusNotifier 注册为 `org.kde.StatusNotifierItem-<pid>-1`；自绘关闭按钮在 `close_to_tray` 开启时保持进程存活并将同一窗口置于 `_NET_WM_STATE_HIDDEN, _NET_WM_STATE_SKIP_TASKBAR`；二次启动唤醒返回 `0` 并恢复聚焦原窗口，恢复后只剩 `_NET_WM_STATE_FOCUSED`（`SKIP_TASKBAR` 已清除）。无合成器黑边复测中窗口仍使用自绘最小化、最大化、关闭按钮，`_GTK_FRAME_EXTENTS` 为缩放后的 40 px 但 X Shape 已裁掉不可见预留；设置页在动画开关开启时也能完整渲染。
- **归档截图**：[Linux 主窗口](acceptance/linux-kde-overview.png)、[Linux 设置页](acceptance/linux-kde-settings.png)、[KDE 托盘图标](acceptance/linux-kde-tray.png)。设置页在 Linux 不显示 Windows 专属的窗口材质、内存裁剪和 SCM 服务卡片，托盘开关可用。
- **未覆盖**：Wayland 原生会话（无统一隐藏/激活协议，当前只能退化为最小化/尽力激活）、GNOME AppIndicator 宿主、Windows/macOS 回归实窗、高 DPI 多显示器遍历。

## 三端不注入按程序重定向验证（2026-12-16）

在 Linux x86_64 容器里验证，不是 Windows 或 macOS 真机。

- `cargo fmt --all -- --check`、`cargo test --locked --workspace`（应用 288、核心 102、引擎 117/22/9/4，`redirect_netns` 2 项默认忽略）和 `--no-default-features`（应用 73，其余同上）通过。`cargo clippy --locked --workspace --all-targets` 没有新增警告。
- 交叉检查：`cargo clippy -p proxyfilter-engine -p proxyfilter-core --tests --target x86_64-pc-windows-msvc` 无警告；`x86_64-apple-darwin` 和 `aarch64-apple-darwin` 只剩原有的 `unix_nic.rs`、`wfp.rs` 两条未使用警告；`cargo check -p proxyfilter --tests --target x86_64-pc-windows-msvc` 只有原有的 `main.rs` 一条。
- **Linux 隔离网络命名空间实测**：先 `cargo test -p proxyfilter-engine --test redirect_netns --no-run`，再用 root 运行 `scripts/netns/redirect-test.sh <生成的 redirect_netns 测试程序>`。脚本建两个临时网络命名空间，用 veth 相连，对端 `203.0.113.5` 跑 TCP/UDP 回显（`scripts/netns/echo_server.py`），测试进程用 `nsenter` 进入应用侧命名空间，所以能看到 cgroup v2。`nft_redirect_end_to_end` 与 `ebpf_redirect_end_to_end` 各自验证：直连 TCP 回显、UDP 回显且回包来源是原服务器地址、按程序拦截（Python 被拦、改名复制的解释器放行）、运行中热替换规则、停止后 `inet proxyfilter` 表、策略路由 1897 和 bpf link 全部消失、再次启动正常。两项通过，跑完后宿主 `ip rule`、`ip route` 和 `nft list tables` 与跑前一致。测试内核没开 IPv6，v6 路径未覆盖。
- **macOS pf / Network Extension**：Rust 部分有单元测试（`DIOCNATLOOK` 请求与应答布局、pf 规则文本与令牌解析、NE 回环桥接的 TCP/UDP、主机名解析、错误令牌拒绝），Swift 扩展与启动器本环境没有 Xcode，未编译。
- **Windows WFP 内核重定向**：用户态与驱动共用的 IOCTL 和上下文格式有单元测试；驱动 C 源码本环境没有 WDK，未编译。
- **未覆盖**：macOS 真机上的系统扩展激活与 pf 锚点、Windows 测试签名加载驱动和 Driver Verifier、三端 IPv6，以及和 Docker、其他 VPN 等改防火墙软件的共存。

## 三端遗留项审查与原生窗口外框验证（2026-12-18）

分支 `claude/audit-three-platforms`，基于 PR #5 头 `946210d`。在 Ubuntu 24.04 x86_64 容器里验证，cargo/rustc 1.97.0，不是 Windows 或 macOS 真机。

- `cargo fmt --all -- --check` 通过。`cargo clippy --locked --workspace --all-targets -- -D warnings` 与 `--no-default-features` 均无警告。
- `cargo test --locked --workspace`：应用 432、分发 5、核心 96、引擎 211、`mixed_tcp` 19、`udp_associate` 9、`udp_limits` 4，全部通过；`redirect_netns` 2 项按原样默认忽略。
- 交叉检查：`x86_64-pc-windows-gnu` 全工作区 `clippy --all-targets -D warnings` 无警告（只缺 rc.exe，跳过 .ico 嵌入）；`aarch64-apple-darwin` 用 clang 头文件桩与空 Metal 着色器文件做类型检查，全工作区 `clippy --all-targets -D warnings` 无警告。这两项只证明能编译，不代表界面在真机上的样子。
- 新增测试：`every_icon_named_in_sources_is_bundled` 扫描源码里所有 `AssetIcon::`/`IconName::` 名称并逐个核对图标白名单（去掉 `ChevronsUp` 时确认会失败）；`direct_nic::unix_routes` 4 项核对 Linux/macOS 路由命令、网关族匹配与默认网关解析；设置页 `sentences_join_per_script` 核对中日文句子不加空格、英文句子加一个空格。
- **DirectNIC Linux 路由实测**：在 `unshare -rn` 隔离命名空间里建 veth 网卡并配默认网关，按程序生成的命令执行 `ip -4 route show default dev <网卡>`、`ip -4 route add … proto static metric 1`、重复添加（返回 File exists，程序记为未安装且不会删除已有路由）、`ip -4 route del …`，结果与预期一致，宿主路由表未改动。macOS `route` 命令只做了文本核对。
- **界面实窗**：Xvfb + Openbox（服务端装饰）下运行调试版，独立 `--data-dir`，只有一条示例规则，Wi-Fi 用临时目录里的假 `nmcli` 提供合成网卡与热点，不读本机网络。逐页截取浅色与深色主题的全窗口截图，含添加规则、添加节点、配置与文件、批量删除确认等对话框，共 35 张。
- **未覆盖**：Windows 原生标题栏的深色模式与贴靠布局、macOS 红绿灯与拖动区域、GNOME Wayland 下回退到客户端装饰时的自绘按钮、KDE 服务端装饰、真实无线网卡的扫描与连接、DirectNIC 双网卡在三端真机上的实际分流。

## 三端自绘窗口外框与六平台打包验证（2026-12-18）

分支 `claude/audit-three-platforms`，基于 `1ce0dc8`。Ubuntu 24.04.5 x86_64 容器，内核 6.18，cargo/rustc 1.97.0，不是 Windows 或 macOS 真机。

- `cargo fmt --all -- --check` 通过。`cargo clippy --locked --workspace --all-targets -- -D warnings` 与 `--no-default-features` 均无警告。
- `cargo test --locked --workspace` 共 781 项通过（应用 436、分发 6、核心 96、引擎 211 等），`redirect_netns` 2 项按原样默认忽略。新增：旧数据目录迁移 3 项（会移动、新目录已存在时不动、旧目录被运行中的实例锁住时不动），Windows ARM64 与 Linux `.rpm` 更新文件名，六个打包目标都在手动工作流里且不签名、不发布。
- 交叉检查：`x86_64-pc-windows-gnu` 与 `aarch64-apple-darwin` 全工作区 `clippy --all-targets -D warnings` 无警告（做法同上一节）。Windows ARM64 没有做交叉编译。
- 打包：`installer/unix/check.sh` 与 `smoke-test.sh`（10 项，含真实 `dpkg-deb`、`rpmbuild`，macOS 便携 `.zip` 内的 `.app`）通过。用真实调试版程序打出 Linux x64 的 `.deb`、`.rpm`、`.tar.gz` 和原始文件，`.rpm` 依赖写入 `glibc >= 2.39`（本机构建），用 `rpm --root` 装进临时目录后文件与输入一致、卸载干净，解压后的便携程序 `--version` 正常。Linux 上的 `makensis` 能分别编出 x64 和 ARM64 安装包（用假程序），`ARCH=x86` 会被拒绝。`.pkg`、`.dmg`、Windows 真实安装包和手动工作流本身都没有运行。
- **自绘外框实窗**（独立 `--data-dir`、`unshare -n`、假 `nmcli`）：X11 Xfwm4 开/关合成器、X11 Openbox 无合成器、Wayland 嵌套 Mutter 46.2、Weston 13、无头 Sway 下都只有应用自己的一套标题栏和三个按钮；Openbox 下 `_MOTIF_WM_HINTS=0x2,0,0,0,0`，拖动、边角缩放、最大化/还原、双击、最小化、关闭到托盘和唤醒均正常。设置“使用系统窗口外框”后重启，Xfwm4 画系统标题栏，应用不再画按钮。详见[实窗验收](R12_WINDOW_ACCEPTANCE.md#三端自绘窗口外框2026-12-18)。
- **未覆盖**：Windows 贴靠布局与自绘按钮、macOS 红绿灯位置、KDE Plasma Wayland 与 GNOME 原生会话、`.pkg`/`.dmg`/NSIS 在真机上的安装与卸载、Windows ARM64 上的构建和 Wintun。

## TUN 句柄预算与空闲连接缓冲（2026-12-20）

分支 `feat/finish-duet-gaps`，Windows 开发机，只跑单元测试，未做真实流量压测。

- **句柄口径**：中继类引擎（Mixed、nft、eBPF、pf、WinDivert）每条流同时占用「入站 + 出站」2 个文件句柄，TUN 的协议栈在进程内转发，每条流只占 1 个出站句柄。`max_concurrent_flows` 的实际上限现在按 `(软上限 - 保留) / 每流句柄数` 计算：中继 2，TUN 1，TUN 的 TCP 另受 4096 条内存上限约束，UDP 只受句柄预算约束。
- **测试**：`limits::tests::tun_holds_one_handle_per_flow_and_relays_two`、`tun_gets_twice_the_descriptor_budget_of_a_relay` 以及原有 4 项共 6 项通过。
- **空闲连接缓冲**：仓库里 TUN 的 smoltcp 收发缓冲仍是 2×64 KiB（每流 128 KiB），没有改成更小的值。协作会话里提到过的各引擎空闲连接内存（Mixed 约 50→7 KB、nft 26→5 KB、eBPF 20→4 KB、TUN 35→25 KB）是当时的汇报数字，本仓库没有复测，不作为承诺。
- **未覆盖**：高并发下的真实描述符耗尽、不同系统软上限（Windows、macOS 256、Linux 1024）下的实测。
## TUN 两层自适应缓冲与设置模态框（2026-12-20）

分支 `feat/finish-duet-gaps`，Windows 开发机。

- **两层无损缓冲**：第一层 `smoltcp` 环形缓冲默认从每方向 64 KiB 改为 16 KiB（`Adaptive` 档，4096 条并发 TCP 最坏 128 MiB，约为旧版 512 MiB 的 1/4；`LowMemory` 档 8 KiB / 64 MiB；`HighThroughput` 档 64 KiB / 512 MiB；`Custom` 档 4–256 KiB）。第二层 `AdaptiveStagingBuffer` 闲置时占 0 字节，突发时按需倍增至上限（达到上限后通过通道背压不丢字节），闲置到期后自动归零或无损减半。
- **低延迟与减分配**：共享 32 KiB 接收暂存缓冲并按实际长度拷贝，避免小包固定占 16 KiB；默认开启低延迟模式（关闭 `smoltcp` Nagle 算法）；存在活跃 TCP 流时 `run_stack_loop` 空闲唤醒间隔由 5 ms 降为 1 ms。
- **设置模态框**：引擎页 TUN 卡片新增「TUN 设置」模态框（参考 Clash Verge / Mihomo，仅暴露实际生效项：网卡名、MTU 及 1280/1400/1500/9000 快捷按钮、IPv6 接管、绕过局域网与组播、缓冲档位、低延迟模式、自定义上下限与收缩延迟、并发流上限、最坏环形缓冲内存对比），接入四语言 `tun_modal` 目录。
- **测试**：`cargo fmt --all`、`cargo clippy --locked --workspace --all-targets -- -D warnings` 0 警告；`proxyfilter-core` + `proxyfilter-engine`（193 项通过，含 3 项新增 `AdaptiveStagingBuffer` 无损/缩容/回环测试与原有 `tcp_backpressure_delivers_all_bytes_and_fin_without_drops`）；无界面 `proxyfilter` 90 项通过；桌面端 `proxyfilter --bins` 462 项通过（含全部四语言 `i18n` 校验）。
- **未覆盖**：真实虚拟网卡（Wintun/utun/Linux tun）高带宽吞吐与内存驻留曲线压测、实窗下模态框视觉与读屏焦点的手工验收。

## 内置 DNS 与 FakeIP 验证（2026-12-20）

测试只使用回环套接字，上游解析器是进程内 `127.0.0.1:0` 的模拟服务；没有修改任何主机路由、DNS、系统代理或驱动。

- **已验证（单元与回环）**：DNS 报文解析与构造（压缩指针、指针环/前向指针、超长/非法标签、截断、非零 opcode、响应位、多问题）；地址池分配、同域名稳定、v4/v6 共用一个映射、LRU 淘汰与地址回收、容量钳制与不重复、闲置过期；TUN 地址保留；A/AAAA/HTTPS/SVCB/PTR 应答；UDP 与 TCP（含流水线）回环监听；普通模式转发与上游不可达时的 SERVFAIL；直连流量经上游解析真实地址；Mixed 中域名规则对 FakeIP 目的地生效（命中阻止规则、允许规则直连到模拟站点）；池内未映射地址被拒绝且计数；配置校验与旧配置兼容。
- **未验证**：真实 TUN 设备上的 53 端口劫持抓包、IPv6 ULA 路由、Windows/macOS/Linux 的出站防回环对上游查询的实际效果、浏览器/系统解析器的真实行为、DoH/DoT 客户端、长时间运行与大规模映射的内存表现。TUN 的 TCP/UDP 53 劫持和 FakeIP 还原写在数据面代码中，只有函数级单元测试，没有真实网卡验证。

## 独立 DirectNic 路径验证（2026-12-20）

分支 `feat/direct-nic-independent`（基于 `5c374fc`，保留前序提交 `cb608d7`、`ba5e296`）。宿主机 Windows（`rustc/cargo 1.99.0`，`CARGO_TARGET_DIR=C:\pf-target-nic`，`-j 4`），外加 WSL2 Kali Linux（内核 `6.18.58.1-microsoft-standard-WSL2`，`nftables v1.1.7`，`iptables v1.8.13 (nf_tables)`，未安装 `cargo`）。未修改宿主机路由、DNS、系统代理或驱动，未在单元测试中执行真实 `ip`/`nft`/`pfctl`。

- **代码与检查**：`cargo fmt --all` 与 `git diff --check` 通过；`cargo clippy --locked --workspace --all-targets -j 4 -- -D warnings` 零警告通过。
- **Windows 无窗口工作区测试**（`cargo test --locked --workspace --no-default-features -j 4`）：`proxyfilter` 90/90、`distribution` 9/9、`proxyfilter-core` 111/111（含新增 `independent_nic_path` 导出剥离与导入保留测试）、`proxyfilter-engine` 库 218/218（含 `independent_nic` 假命令单测、`PF_ANCHOR` 统一、`0x1898` 旁路与 `local/broadcast/multicast` 跳过、`meta skuid`/`--uid-owner`/`user` 渲染、`nft -> iptables` 运行时回退、退出 PID 裁剪与 `has_relay_only_nic_rules`）、`mixed_tcp` 19/19、`proxy_chain` 4/4、`udp_associate` 9/9 通过；`redirect_netns` 与 `route_exits` 为 Linux 忽略项（各 0 执行）。**既有失败**：`udp_limits` 3 通过 / 1 失败（`udp_unavailable_nic_does_not_fall_back_or_log_private_direct_data` 第 241 行 `blocked_connections` 为 `0` 而非 `1`，复跑仍复现；本分支未改动 `mixed/udp` 或 `telemetry`，未越界修改）。
- **多语言与硬编码审计**（`cargo test --locked -p proxyfilter --bins i18n -j 4`）：38/38 通过（含 `i18n::directnic::catalog_pairs_are_complete` 与 `all_window_and_command_line_copy_uses_catalogs`；桌面端其余 424 项未在本次运行）。
- **Linux 隔离 `netns` 实测**（WSL2，`scripts/netns/independent-nic-test.sh`）：发现 WSL2 `6.18.58` 内核未启用 `CONFIG_NFT_SOCKET`（`socket cgroupv2 level 2` 在 `nft -f -` 时报 `No such file or directory`，`meta skuid` 通过 `nft -c -f -`），但启用了 `CONFIG_NETFILTER_XT_MATCH_CGROUP=m`；据此补入 `nft -f -` 失败且存在 `cgroup` 与 `iptables` 时的自动回退。脚本使用双 veth 隔离命名空间验证 `iptables`/`ip6tables -m cgroup --path` + `fwmark 0x2e1c0001` / 表 `41001` / 优先级 `18001`：未标记流量走 `srv1:198.18.1.2` 与 `srv1:fd98:1::2`，进入临时 cgroup 后走 `srv2:198.18.2.2` 与 `srv2:fd98:2::2`（源地址已由 `MASQUERADE` 改写）；撤销后 `pf_direct_nic` 与临时 cgroup/表/规则清理干净，哨兵 TUN 规则 `1899/0x1898/1898` 完好保留，宿主无残留。
- **未覆盖与限制**：WSL 未安装 `cargo`，未在 Linux 交叉或原生编译 Rust 测试二进制（`independent-nic-test.sh` 运行的是生成规则的等价 shell 命令）；未在 `CONFIG_NFT_SOCKET=y` 内核验证原生 `nft socket cgroupv2` 运行时；未在真实双物理网卡上验证长连接存活、主程序退出保持与严格 `rp_filter=1` / systemd cgroup 委派；未在 macOS 真机验证 `pf` 锚点（且 `pf` 按二进制规则明确报 `Unsupported`）；Windows 无可靠无驱动独立路径（明确报 `Unsupported` 并保留中转路径，测试未加载驱动）；`RoutingRule` 尚未向配置/UI 暴露 UID 字段（仅策略渲染层支持）。

## 配置与档案静态加密验证（2026-12-20）

分支 `feat/profile-encryption`，基于 `daaf471`，Windows 开发机，`$env:CARGO_TARGET_DIR='C:\pf-target-crypt'`。

- **格式与安全边界**：版本化信封（魔法头 `PFENC\0` + 版本/算法/文档域 + 文件头内 Argon2id 参数 + 32 字节主盐 + 每写入随机 32 字节 `file_salt` + 24 字节随机 `nonce` + XChaCha20-Poly1305，整头作 AAD），经 HKDF-SHA256 派生每文件子密钥；内存只存 `Zeroizing` 派生主密钥并在退出/`clear()` 时清零，不保留明文口令。`config.toml`、`config.toml.bak` 与 `profiles/*.toml(.bak)` 全覆盖；`preferences.toml` 与 `ui_prefs.toml` 保持明文以供解锁前加载语言和主题。
- **静态检查**：`cargo fmt --all`、`git diff --check`（退出码 `0`）以及 `cargo clippy --locked -j 4 -p proxyfilter-core -p proxyfilter --no-deps --all-targets -- -D warnings` 均零警告零错误通过；全工作区 clippy 另有一条既有无关警告 `crates/proxyfilter-engine/src/limits.rs:73`（Windows 下 `flows_for_soft_limit` 未使用，本分支未触及）。
- **测试**：
  - `cargo test --locked -j 4 --workspace --no-default-features`：**446** 通过 / 0 失败（`proxyfilter` 94、`distribution` 9、`proxyfilter-core` 117、`proxyfilter-engine` 190、`mixed_tcp` 19、`proxy_chain` 4、`udp_associate` 9、`udp_limits` 4）；
  - `cargo test --locked -j 4 -p proxyfilter --bins`：**465** 通过 / 0 失败（含四语种 `encryption` 词表完整性、硬编码文案审计、图标打包检查）。
  - 新增专项测试：核心层 6 项（往返与随机盐/nonce 及文档域隔离、全段比特翻转与截断检测且原件无损、启用/停用/备份流且拒绝降级或覆盖、损坏加密主件仅从同密钥加密备份只读恢复、更改口令全量重加密含备份、注入故障回滚验证启用/更改/停用原子性）；应用层 3 项（`PROXYFILTER_PASSPHRASE_FILE` 解析与 `PF1046` 拒绝、`PF1048` 四语种一致、`UnifiedCore` 全生命周期启用/退出清零/PF1040/PF1041/重加密/停用）。
- **未覆盖**：桌面端解锁窗口、设置页加密卡片/弹窗与导出明文确认框的真实窗口视觉截图复核；管理员 SCM 真实服务进程配合 `PROXYFILTER_PASSPHRASE_FILE` 启停；Unix/macOS 终端隐藏回显（`termios`）与跨平台编译；`--elevated-verify` 提权重启路径尚未自动接入 `PROXYFILTER_PASSPHRASE_FILE`（加密配置下会安全退回启动错误页）。

## 全引擎、协议与百万级规模 Release 基准（2026-12-20）

分支 `feat/perf-and-engine-bench`（基于 `1028c34`），Windows x86_64，`--release`，`debug_assertions=false`。仅使用 `127.0.0.1:0`、临时目录与内存 `TunDevice`，未修改宿主机路由、DNS、系统代理、驱动或服务。

复现命令：

```sh
cargo run --locked --release -p proxyfilter-core --example rule_bench -- --check
cargo run --locked --release -p proxyfilter-core --example scale_bench
cargo run --locked --release -p proxyfilter-engine --example engine_bench
```

### 1. 规则引擎、百万级查找与核心组件（`rule_bench` + `scale_bench`）

- **`rule_bench -- --check`（9 组均通过 `p99 <= 100 ms`）**：100 条规则动作更新/端口重建/查询 p99 为 0.109 / 0.379 / 0.002 ms；1,000 条为 1.699 / 3.448 / 0.009 ms；10,000 条为 10.342 / 24.473 / 0.058 ms（对比旧基线 `8bb9fda` 的 21.37 / 42.88 / 1.80 ms，查询 p99 约快 30 倍）。
- **百万级索引查找与内存**（每组执行 1,000,000 次 `preview()` 判定，含命中与未命中；10 万混合规则限 5,000 次以控制耗时）：

| 规模与分布 | 构建耗时 | 吞吐（次/s） | 平均 / p50 / p99 / max | 进程增量（WS / Private） |
| --- | --- | --- | --- | --- |
| 精确域名 10,000 | 0.01 s | 1.68M | 594 ns / 0.6 µs / 1.1 µs / 108.9 µs | +9.2 / +9.2 MiB |
| 精确域名 100,000 | 0.12 s | 1.72M | 582 ns / 0.6 µs / 0.9 µs / 42.6 µs | +84.7 / +86.4 MiB |
| 精确域名 1,000,000 | 1.91 s | 1.71M | 584 ns / 0.6 µs / 0.8 µs / 59.8 µs | +905.1 / +923.4 MiB |
| 后缀域名 100,000 | 0.12 s | 1.49M | 671 ns / 0.7 µs / 1.1 µs / 23.9 µs | +84.9 / +87.5 MiB |
| 后缀域名 1,000,000 | 2.14 s | 1.48M | 674 ns / 0.7 µs / 1.1 µs / 140.3 µs | +903.9 / +924.1 MiB |
| IPv4 CIDR 100,000 | 0.11 s | 2.13M | 470 ns / 0.5 µs / 0.7 µs / 149.8 µs | +75.8 / +79.2 MiB |
| 混合含 10% glob 10,000 | 0.017 s | 44,107 | p50 16.2 µs / p99 67.3 µs / max 1.07 ms | 未单列 |
| 混合含 10% glob 100,000 | 0.236 s | 965 | p50 974.9 µs / p99 2.26 ms / max 2.74 ms | 未单列 |

> 注：100 万条独立 `RoutingRule` 结构体（各自携带 `id`、字段 `Vec` 与索引）实占约 924 MiB 私有内存；与 [ENGINES_AND_ROUTING.md](ENGINES_AND_ROUTING.md) 中早先记录的紧凑域名列表口径（约 210 MB）不同。另含 10% 无主机条件进程通配符（`worker-*-*.exe`）的规则无法进精确索引，会进入 `HostIndex::always` 线性扫描，10 万规模下查询 p99 升至 2.26 ms。此外构造时发现 `RuleEngine::new` 若遇到非法 CIDR（例如 `10.256.x.0/24`）会静默回退，已在基准内修正网段并补全 `rule_id` 断言。

- **配置加密**（`Argon2id` `64 MiB / 3 / 1` + `HKDF-SHA256` + `XChaCha20-Poly1305`）：`SessionKey::generate`（n=5）p50 **219.5 ms** / max **222.2 ms**；`PersistenceStore` 全链路保存（含 TOML 序列化 + 加密 + 原子写盘与备份）与读取（解密 + 反序列化）均值：100 条（18 KiB）保存 22.97 ms / 读取 3.37 ms；1,000 条（174 KiB）保存 90.24 ms / 读取 33.76 ms；10,000 条（1.76 MiB）保存 805.40 ms（2.1 MiB/s）/ 读取 340.66 ms（4.9 MiB/s）。
- **IPC 帧编解码**：`encode_request`/`decode_request`/`encode_response`/`decode_response`（Ping/Pong）1,000,000 次往返耗时 **2.828 s**（0.35M rt/s，2,828 ns/rt）。

### 2. 全引擎可用性与回环吞吐/延迟（`engine_bench`）

- **10 种注册引擎状态（Windows x86_64 非提权）**：`MixedInbound` 为 `Real / Ready`；`WinDivert`、`Tun`、`WfpCalloutRedirect`、`WfpFirewall`、`DirectNic` 为 `NeedsElevation`（`Tun` 的进程内 `TunStack` 已用内存 `TunDevice` 实测）；`NftRedirect`、`EbpfRedirect`、`PfRedirect`、`NetworkExtension` 为 `UnsupportedOs`（已在 GitHub Actions 的 Linux netns / macOS 编译测试中覆盖正确性）。
- **TCP/UDP 与上游协议回环成绩**（回显双向各传指定 MiB；表格同时列单向与双向速率）：

| 链路 | 握手 / RTT（p50 / p95 / p99 / max） | 吞吐（单向 / 双向） |
| --- | --- | --- |
| Direct TCP 基线 | 64 B ping：0.071 / 0.103 / 0.132 / 0.214 ms | 1 流 64 MiB：106.6 / 213.3 MiB/s；8 流 128 MiB：1,781.7 / 3,563.4 MiB/s |
| Mixed HTTP CONNECT | 握手：2.405 / 3.309 / 14.054 / 22.432 ms；ping：0.129 / 0.194 / 0.252 / 0.517 ms | 1 流 64 MiB：118.4 / 236.8 MiB/s；8 流 128 MiB：614.7 / 1,229.5 MiB/s |
| Mixed SOCKS5 TCP | 握手：2.324 / 3.188 / 21.358 / 24.675 ms | 1 流 64 MiB：122.1 / 244.1 MiB/s |
| Mixed SOCKS5 UDP | 512 B RTT：0.136 / 0.204 / 0.299 / 0.730 ms | — |
| Upstream SOCKS4a | 握手：0.866 / 11.301 / 21.074 / 22.867 ms | 1 流 64 MiB：146.1 / 292.3 MiB/s |
| Upstream SOCKS5+auth | 握手：1.032 / 15.215 / 18.814 / 26.149 ms | 1 流 64 MiB：149.6 / 299.3 MiB/s |
| Upstream HTTP+Basic | 握手：0.770 / 1.156 / 1.292 / 24.018 ms | 1 流 64 MiB：133.1 / 266.1 MiB/s |
| Upstream HTTPS (TLS) | 握手：3.687 / 23.417 / 28.796 / 28.796 ms（n=50，回环测试证书） | 1 流 64 MiB：120.0 / 240.1 MiB/s |
| SS `Aes128Gcm` | UDP 512 B：0.098 / 0.158 / 0.205 / 0.303 ms | TCP 64 MiB：126.3 / 252.6 MiB/s |
| SS `Aes256Gcm` | UDP 512 B：0.106 / 0.160 / 0.200 / 0.291 ms | TCP 64 MiB：113.3 / 226.7 MiB/s |
| SS `Chacha20IetfPoly1305` | UDP 512 B：0.106 / 0.161 / 0.207 / 0.313 ms | TCP 64 MiB：116.5 / 233.0 MiB/s |
| 三跳 `HTTPS→S5→SS` | 握手：5.577 / 27.644 / 32.569 / 32.569 ms（n=30） | 1 流 32 MiB：87.6 / 175.2 MiB/s |

- **FakeIP 与内置 DNS**：`198.18.0.0/15` 实际可用容量按协议保留规则钳制为 `131,069`；1,000,000 次 `map+lookup`（含 119,699 次 LRU 淘汰）耗时 **1.319 s**（**0.76M ops/s**）。UDP 串行 RTT（n=1,000）p50 **0.083 ms** / p95 **0.120 ms** / p99 **0.160 ms** / max **0.406 ms**；UDP 64 并发 32,000 次查询耗时 0.373 s（**85,888 QPS**）；TCP 串行 1,000 次查询耗时 0.060 s（**16,624 QPS**）。
- **服务 IPC（真实 Windows 命名管道）**：`Ping` 串行 RTT（n=500）p50 **0.546 ms** / p95 **0.699 ms** / p99 **0.827 ms** / max **1.432 ms**；16 客户端并发 4,000 次耗时 1.373 s（**2,914 req/s**）。
- **内存 `TunStack` 两层自适应缓冲（8 MiB 完整回显，零丢包）**：

| 档位 | 传输字节 | 耗时 / 单向吞吐 | 首字节延迟 | 峰值 Ring / Stage | 空闲收缩后 Stage | grow / shrink |
| --- | --- | --- | --- | --- | --- | --- |
| `LowMemory` | 8,388,608 / 8,388,608 | 0.05 s / 172.71 MiB/s | 6.49 ms | 16 KiB / 128 KiB | **0 KiB** | 4 / 1 |
| `Adaptive` | 8,388,608 / 8,388,608 | 0.05 s / 161.97 MiB/s | 3.19 ms | 32 KiB / 256 KiB | **0 KiB** | 5 / 1 |
| `HighThroughput` | 8,388,608 / 8,388,608 | 0.05 s / 154.63 MiB/s | 5.49 ms | 128 KiB / 1024 KiB | **0 KiB** | 7 / 1 |

- **未覆盖**：真实 WinDivert / Wintun / WFP / eBPF / pf / NetworkExtension 驱动数据面吞吐；跨公网或局域网独立物理机带宽与第三方 HTTPS / Shadowsocks 服务端；Linux / macOS 同套件 `--release` 基准；1 小时以上耐力压测与句柄耗尽测试。

## 核心规则索引与全引擎数据面深度优化前后对比（2026-12-20）

分支 `feat/perf-engine-opt`（基于 `2cd3da6`），同一台 Windows x86_64 开发机，`--release`（`debug_assertions=false`），全量 `proxyfilter-core`（145/145）与 `proxyfilter-engine` 单测及集成测试（`dns_fakeip` 6/6、`mixed_tcp` 19/19、`proxy_chain` 4/4、`udp_associate` 9/9、`udp_limits` 4/4）与 `clippy --all-targets -- -D warnings` 全部通过。

### 优化要点

1. **零分配规则判定与通配符三元组索引**（`rules/{filters,host_index,index}.rs`）：
   - `Normalized` 改用 `Cow<'a, str>`，常规小写域名/进程名查询实现 **0 次堆分配**；`Filters` 改为紧凑 `Box<[_]>` + 4 字节 `PortRange` 并收缩 `Ranks`，100 万独立规则节省约 **138 MiB** 私有内存。
   - 消除 `HostIndex::candidates()` 每次查询对 `always` 的整表克隆与 `sort_unstable()`，改为按已排序桶单调上界 `rank < best` 零分配归并剪枝；为进程通配符与域名 `*keyword*` 建立高区分度 ASCII 3 字节三元组（trigram）索引。
2. **数据面低延迟与自适应大块转发**（`mixed*`、`transparent*`、`windivert_engine.rs`、`upstream/shadowsocks.rs`、`dns.rs`）：
   - 全引擎接入与出站拨号开启 `TCP_NODELAY`；`dns::resolve_direct` 为纯 IP 字面量补齐免 `getaddrinfo` 直返快路径。
   - `Mixed` 握手完成后剥离 `8 KiB BufReader`（完整保留流水线早期字节与 53 端口 DNS 帧校验），并将 `Mixed` / `transparent` / `Tun` / `WinDivert` 转发缓冲升级为 `16 KiB → 64/128 KiB` 零延迟动态自适应扩容。
   - 重写 `ShadowsocksStream`：接收端从 `18 B / 4 KiB` 窄读改为 `0 → 64 KiB` 连续滑窗单次大读 + 原地解密直拷（已解密字节立即返回，不阻塞交互小包），发送端支持最多 4 帧（约 64 KiB）合并写，UDP `seal_packet` 合并为单次堆分配。
3. **TUN 栈、内置 DNS 与 Windows 进程/IPC 瓶颈消除**（`tun/{stack,upstream}.rs`、`dns/{service,server}.rs`、`process/{windows_peer,resolver}.rs`、`ipc/windows.rs`）：
   - `TunStack` 修复 `VecDeque` 环绕时单步仅发首片的截断，每步拉包上限提至 256 并执行最多 3 轮桥接推进；低延迟档禁用 `smoltcp` 10 ms 延迟 ACK；上行空闲单包零拷贝直写、多包自动合并至 64 KiB。
   - 内置 DNS UDP 增加同步零克隆 `handle_local` 快路径并补齐 Windows `WSAECONNRESET` 补发保护。
   - Windows 进程归属加入经 `GetProcessTimes` 创建时间戳校验的 `PID_CACHE`（防 PID 复用伪造）与单次 `GetExtendedTcpTable` 批量扫描；Windows 命名管道 IPC 将每次 `arm()` 创建并 `join` 4 个看门狗线程 + 每请求新建工作线程重构为全局单一定时器最小堆线程 + 原子 `Mutex/Condvar` 按需复用工作线程池，并缓存进程 SDDL。

### 优化前后实测对照

| 指标 | 优化前（`2cd3da6`） | 优化后（`feat/perf-engine-opt`） | 提升幅度 |
| --- | --- | --- | --- |
| `rule_bench` 1 万规则查询 p50 / p99 | 17.6 µs / 58.4 µs | **0.8 µs / 1.3 µs** | **p99 降低 45×**（动作热更 p99 10.34→5.50 ms） |
| 10 万混合规则（含 1 万 glob）查找 | 965 次/s（p50 974.9 µs / p99 2.26 ms） | **1,200,136 次/s（p50 0.8 µs / p99 1.1 µs）** | **吞吐 1,244×，p99 降低 2,051×** |
| 100 万精确域名规则查找 / 私有内存 | 1.71M/s（584 ns） / +923.4 MiB | **2.43M/s（411 ns，p99 0.6 µs） / +785.4 MiB** | **吞吐 +42%，省 138 MiB** |
| 100 万后缀域名规则查找 / 私有内存 | 1.48M/s（674 ns） / +924.1 MiB | **2.01M/s（499 ns，p99 0.7 µs） / +785.5 MiB** | **吞吐 +36%，省 139 MiB** |
| 10 万 IPv4 CIDR 规则查找 / 私有内存 | 2.13M/s（470 ns） / +79.2 MiB | **2.67M/s（374 ns，p99 0.6 µs） / +66.0 MiB** | **吞吐 +25%，省 13 MiB** |
| Mixed HTTP 单流 / 8 并发（单向） | 118.4 / 614.7 MiB/s | **298.9 / 695.2–787.6 MiB/s**（双向最高 1,575 MiB/s ≈ 13.2 Gbps） | **单流 2.52×，ping p99 0.252→0.189 ms** |
| Mixed SOCKS5 单流 / 8 并发（单向） | 122.1 MiB/s / 未单列 | **191.9–220.9 / 662.6–803.3 MiB/s**（双向最高 1,607 MiB/s ≈ 13.5 Gbps） | **单流 1.6–1.8×** |
| Upstream SOCKS5+auth 单流（单向） | 149.6 MiB/s | **358.1 MiB/s**（双向 716.2 MiB/s ≈ 6.0 Gbps） | **2.39×** |
| Upstream HTTP+Basic 单流（单向） | 133.1 MiB/s | **195.9–251.0 MiB/s**（双向最高 502 MiB/s） | **1.47–1.89×** |
| Upstream HTTPS (TLS) 单流（单向） | 120.0 MiB/s | **255.3 MiB/s**（双向 510.7 MiB/s ≈ 4.28 Gbps） | **2.13×** |
| Shadowsocks `Aes128Gcm` 单流 / 8 并发 | 126.3 MiB/s / 未单列 | **220.4 / 591.9–709.3 MiB/s**（8 流双向最高 1,419 MiB/s ≈ 11.9 Gbps） | **单流 1.75×** |
| Shadowsocks `Aes256Gcm` / `Chacha20` 单流 | 113.3 / 116.5 MiB/s | **192.4 / 190.5–200.8 MiB/s** | **1.70× / 1.72×** |
| 三跳 `HTTPS→S5→SS` 单流（单向） | 87.6 MiB/s（握手 p50 5.58 ms） | **168.8 MiB/s**（双向 337.6 MiB/s ≈ 2.83 Gbps，握手 p50 **4.80 ms**） | **1.93×** |
| FakeIP DNS UDP 串行 p50 / 64 并发 QPS | 0.083 ms / 85,888 QPS | **0.062 ms（最快一轮 0.034 ms） / 92,183 QPS**（TCP 17,345 QPS） | **延迟降 25%，QPS +7%** |
| Windows 命名管道 IPC 串行 p50 / 16 并发 | 0.546 ms（p99 0.827 ms） / 2,914 req/s | **0.070 ms（最快一轮 0.062 ms，p99 0.173 ms） / 10,211 req/s** | **延迟降 7.8×，吞吐 3.5×** |
| 内存 `TunStack`（`LowMemory` / `Adaptive` / `HighThroughput`） | 172.7 / 162.0 / 154.6 MiB/s（8 MiB） | **419.3 / 323.3（8 MiB 轮 534.6） / 305.5 MiB/s**（32 MiB 零丢包，空闲 Stage 均回 **0 KiB**） | **约 2.0–3.3×** |

## `main` `caaa863` 同步验证与审计收口（2026-12-21）

基线：`caaa8632a5aeaed88d17485da11e0923a0cf4e44`（PR #37 合并提交，远端 `origin/main`）。工具链：Windows 11 Pro 10.0.26300 x64，rustc / cargo 1.99.0 MSVC，构建目录 `C:\pf-target-sync`，`-j 4`。测试使用普通单元与回环端口，未修改宿主路由、DNS、系统代理、启动项或驱动。

| 检查 / 测试 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check`、`git diff --check`、文档全量相对链接检查 | 通过；`docs/` 下 0 个失效相对链接 |
| `cargo clippy --locked --workspace --all-targets -j 4 -- -D warnings` | 通过，0 警告 |
| `cargo clippy --locked --workspace --all-targets --no-default-features -j 4 -- -D warnings` | 通过，0 警告 |
| `cargo test --locked --workspace -j 4` | 1019 通过 / 0 失败（`proxyfilter` 510、分发 9、核心 167、引擎 289、DNS/FakeIP 6、Mixed TCP 20、代理链 4、UDP 9、限速 4；`redirect_netns` 与 `route_exits` 在 Windows 为 0 项） |
| `cargo test --locked --workspace --no-default-features -j 4` | 617 通过 / 0 失败（`proxyfilter` 108、分发 9、核心 167、引擎 289、DNS/FakeIP 6、Mixed TCP 20、代理链 4、UDP 9、限速 4） |
| `cargo test --locked -p proxyfilter-engine --lib process::tests::ipv6_owner_lookups_accept_native_v6_tuples_and_reject_v4_mismatch -- --exact` | 修复后通过；连续 5 次复跑均通过 |

**修复。** `process::lookup_udp_owner` 过去只把本地地址规范化，不用远端地址校验地址族。Windows UDP 表没有远端列，因此 IPv6 本地端点与 IPv4 远端组成的混合元组会落到 IPv4 表，按端口误认无关进程。现在在平台分支前拒绝 `local.is_ipv4() != remote.is_ipv4()`，并在 `ipv6_owner_lookups_accept_native_v6_tuples_and_reject_v4_mismatch` 增加反向 IPv4→IPv6 断言。该断言在修复前可复现 Windows CI 的 `PF process` 失败，修复后本地连续复跑通过。

**本轮追加修复。** `config::validate::valid_host` 只接受未加括号的 IP 字面量，导入格式里的 `[::1]` 会落到域名规则并被拒绝；现在仅当括号内是真 IP 时接受，并新增 `node_host_validation_accepts_bracketed_ipv6_and_rejects_malformed_brackets` 覆盖四种畸形写法。`transparent::udp::open_session` 的 UDP/QUIC 策略拒绝已调用 `flow.block()`，但缺少内存日志；现在补结构化说明，不写目标地址以外的敏感内容。四语 `shell.json` 新增 `caption_restore`，标题栏最大化按钮按 `is_maximized()` 切换“最大化 / 还原”的读屏标签，避免读屏器在还原状态仍听到“最大化”。以上分别通过 `proxyfilter-core` 1 项、`proxyfilter` 标题栏 1 项与引擎透明代理 6 项测试。

**审计收口。** [长期清单](REAL_DEVICE_TESTING.md) A 部分的代码层面条目已全部勾选；逐项核对使用 `caaa863` 源文件、PR #35–#37 提交与本分支 `3219583`；A2 里最大化按钮按窗口状态读“最大化 / 还原”是本分支新增，不在 `caaa863` 中。A1 中引擎修复、A2 中文案与读屏、A3 中三端小修均有实现；A4 的 11 处失效链接已由 `36d196f` 修复，本轮全量扫描 `docs/` 再确认 0 个失效相对链接。B 部分与 C 部分保留为未覆盖或待拍板，不用静态扫描代替真机验收。

**审计后续修复。** PR #41 审计列出的第 1–4 项已在本分支修复：节点地址 `[::1]` 在读入配置和导入时去掉方括号，诊断隧道、自环校验与节点表格都按裸地址处理，表格不再显示 `[[::1]]`；启动错误窗口的最大化按钮同样按窗口状态读“最大化 / 还原”；上一段的基线归属已更正。

**远端检查。** 2026-12-20 的定时 `PR Full Check`（run `50689514941`，提交 `9e8a538`）首次在 `Full Windows desktop` 的上述 IPv6 用例失败；重跑失败任务后 8 个任务全部通过（Windows / macOS / Ubuntu 桌面、三平台无窗口、Linux 数据面）。PR #37 源分支 `e6ea1f6` 的 `PR Full Check` 与 `PR Check` 均通过；合并提交 `caaa863` 只触发了 `Security`，未执行该合并提交的完整工作流。未经维护者授权没有手动触发远程工作流。

**本轮纳入验证的改动。** PR #36 与 #37 的自动故障转移、失败原因分类、残留清理、PPX 逐条导入报告、DirectNIC 异系统网卡回退、规则/连接/节点表格与窄窗修复、图表绘制不走 GPUI shape cache，以及四语文案均在上述本地测试与远端检查覆盖范围内；表格、弹窗、窄窗与托盘的真实桌面交互仍按[长期清单](REAL_DEVICE_TESTING.md)保留为未覆盖。

**未覆盖。** 未在 `caaa863` 手动运行远程 `workflow_dispatch` 的 `test` / `build`；未做真实驱动、双物理网卡、第三方代理与上游、实体读屏器、多屏混合 DPI、输入法组合输入、系统语言切换重启、1 小时耐力压测及安装包实装。上述项目不能由单元测试或静态扫描替代。

## 分流排查：域名规则、分片、重置与 Windows 规则顺序（2026-12-23）

基线：`main` `8a01e41`。环境：Ubuntu 24.04.5 LTS 容器，内核 6.18（IPv6 关闭），rustc 1.97.0，`--no-default-features` 无窗口版。应用、服务器和 7 种代理节点（SOCKS5、带认证 SOCKS5、HTTP、带认证 HTTP、HTTPS、Shadowsocks、不可用节点）放在两个网络命名空间里，应用一侧有两块网卡，用真实 TCP/UDP/TLS/QUIC 流量逐项比对出口地址。

| 50 项分流用例 | 修复前不符合 | 修复后不符合 |
| --- | --- | --- |
| TUN | 14 | 0 |
| nftables | 12 | 0 |
| eBPF | 11 | 0 |
| 指定网卡（含 4 项路由专项） | 14 + 4 | 0 |
| TUN / nftables / eBPF 启用 FakeIP | 未测 | 0 |

- **本机检查**：`cargo fmt --all -- --check`；`cargo clippy --locked --workspace --all-targets -- -D warnings`，默认特性与 `--no-default-features` 各一次；`cargo test --locked --workspace --no-default-features`；`scripts/netns/run-all.sh`（新增按站点名判定的两行）。全部通过。
- **Windows**：引擎与核心用 `x86_64-pc-windows-gnu` 交叉 clippy，无警告。
- **压力**：100 并发 2000 个短连接无失败。端口规则走代理、服务器先开口且配有域名规则时，每个连接多等 100 毫秒。
- **未覆盖**：默认特性的测试（本机缺 `libxkbcommon`，由 CI 运行）、IPv6 实测、Windows 与 macOS 真机。WFP 防火墙和 WinDivert 的改动只有单元测试与交叉检查。

## Windows 11 切换窗口材质的黑闪（2026-12-23）

对象：PR #49 的提交 `37fdc21` 并入 `main` `f4f3d44` 后的版本。环境：Ubuntu 24.04 容器。

- **原因**：切到亚克力时先启用 Windows 10 的旧模糊接口，再关掉它，再设置系统材质，一次切换改了三次合成状态。对照 `gpui-fast-windows 0.1.12` 源码确认：`Blurred` 走旧接口，`MicaBackdrop` 只写 `DWMWA_SYSTEMBACKDROP_TYPE`，渲染器只区分 `Opaque` 与其他值。
- **新增测试**：`system_backdrops_never_use_the_legacy_blur`、`gpui_only_hears_about_opacity_changes_with_system_backdrops`。
- **本机检查**：`cargo fmt --all -- --check`；默认特性与 `--no-default-features` 的 clippy 和全部测试；桌面程序用 `x86_64-pc-windows-gnu` 交叉 clippy，无警告。
- **未覆盖**：Windows 11 实机的切换观感。从纯色切到亚克力仍会先写一次云母再写亚克力，是否看得出来需实机确认。

### 一并修复：macOS 启动子进程时认不出连接的程序

`Full desktop (macos-15)` 两次都失败在原有用例 `async_resolve_answers_through_the_lookup_thread`（得到 `None`），两次都与另一个启动子进程的用例同时发生。macOS 上，子进程在 exec 完成前共享父进程的全部套接字和映像，按套接字查所有者会得到两个同等的 PID，过去一律当作无法判断。实际使用中，程序启动子进程的瞬间也可能认不出，按程序的规则会漏。

现在这些 PID 运行的是同一个程序时，返回启动其他进程的那一个；程序不同或读不到路径时仍不猜，只对这几个 PID 重查一次。新增 `a_shared_socket_names_an_owner_only_within_one_program`（三端运行）和 `starting_children_does_not_hide_the_owner`（仅 macOS，边启动子进程边查 150 次）。本机只能做 `aarch64-apple-darwin` 交叉 clippy，macOS 用例由 CI 运行。

## 弹窗改大小与可调列宽（2026-12-24）

分支 `claude/resizable-dialogs-columns`，基于 `main` `66cbf9f`。Ubuntu 24.04 容器，rustc 1.100.1。行为说明见[设计规范](UI_DESIGN_SYSTEM.md)。

- **本机检查**：`cargo fmt --all -- --check`；默认特性与 `--no-default-features` 的 `cargo clippy --locked --workspace --all-targets -- -D warnings` 和 `cargo test --locked --workspace`，全部通过。
- **真实窗口实测**（Linux X11，Xvfb + openbox，软件渲染，深浅主题，1360×860 与 760×560）：拖列边改宽、双击适应内容、横向滚动、重开保留；弹窗拖角改大小、双击恢复；看过选择程序、配置与档案、批量导入、TUN 设置、加密、删除确认、快捷键、欢迎页。
- **未覆盖**：Windows 与 macOS 真机（由 CI 编译和测试）；更新可用、更新下载、系统代理确认、提权和代理端口确认这几个弹窗在本机触发不了或没有点到，只经过编译和测试。

## Windows 旧系统与安装包（2026-12-26）

- **环境**：Ubuntu 24.04，stable 1.100.1 与 nightly-2026-12-26，MinGW-w64 13，NSIS 3.09，Wine 9.0。没有 Windows 机器。
- **导入表**：MinGW 交叉构建的图形版依赖 `bcryptprimitives!ProcessPrng`、`dcomp.dll`、`icuuc.dll`、`GetDpiForWindow` 等，Windows 7/8.1 无法加载；`DWriteCreateFactory(IDWriteFactory5)` 要求 Windows 10 1703（build 15063）。无图形版按 `*-win7-windows-gnu` 构建，`installer/check-win7-imports.sh` 通过（x64、x86）。
- **命令行版试跑**（Wine 的 Windows 7 模式，x64）：切换引擎、加阻断规则、导出配置、无窗口监听、HTTP 与 SOCKS5 转发、阻断返回 403、`status`、按时退出，均正常。x86 只跑了 `--version` 与 `--help`。
- **安装包**（Wine，内装的是命令行版程序）：静默安装、旧安装包覆盖升级（默认和自定义目录）、静默卸载保留配置；Windows 7、8.1、32 位下拒绝安装且退出码为 2；改一个字节或截断后弹出完整性错误，带 `/NCRC` 也不安装；中文环境的语言选择与欢迎页。
- **未覆盖**：真实 Windows 7/8.1/10/11、ARM64 上的系统检查、WinDivert/Wintun/WFP 在旧系统上的加载与拦截、x86 转发、`release-windows7` 工作流任务（尚未运行）、MSVC 构建出的安装包。

### 合并成一个 Windows 安装包（同日）

- 图形版最低版本改为 Windows 10 1803：`gpui_renderer_d3d11` 创建的是 `IDXGIFactory6`，微软文档标明需要 1803。此前按 1703 写的门槛偏低。
- `build-setup.sh` 用四个便携 ZIP 合成一个 `windows-setup.exe`。本机验证时，图形版位置用无图形程序代替。
- Wine：Windows 7、8.1、32 位 Windows 7 装命令行版；Windows 10 装图形版；先按 Windows 7 装、再按 Windows 10 覆盖安装后不留命令行版说明文件；XP 拒绝且退出码 2；命令行版提示点取消不写任何文件；静默卸载无残留；损坏的安装包带 `/NCRC` 也不安装。
- **未覆盖**：真实图形版程序装进合并包、ARM64、`release-windows-setup` 工作流任务（尚未运行）。


## Windows 分流测速（2026-12-29）

- **环境与范围**：GitHub Actions `windows-latest`，对比对象为 mihomo v1.19.36。测试节点是本机 `127.0.0.1` 上的 SOCKS5 服务，规则把 `198.51.100.0/24` 交给它，所以只量到本程序自己的开销；量不到实体网卡、真实节点与线路、杀毒软件。测速脚本是一次性的，未保留在仓库。
- **口径**：建连为「连上并收到第一个回应」的中位耗时，吞吐单位 MB/s。「改前」为 `main` `c1335e36`。不同运行落在不同的虚拟机上，只能比较同一张表内的数字。

运行 52596280730，每项 3 次取中位数：

| 模式 | 建连 ms | 往返 ms | 单连接下载 | 单连接上传 | 8 连接下载 | UDP 往返 ms |
|---|---:|---:|---:|---:|---:|---:|
| 直接连测试节点（上限） | 0.24 | 0.02 | 10382 | 8471 | 23657 | 0.03 |
| mihomo TUN | 0.58 | 0.06 | 1407 | 1229 | 1108 | 0.09 |
| TUN（系统协议栈） | 0.60 | 0.06 | 1435 | 796 | 1099 | 0.09 |
| TUN（回退的 smoltcp 栈） | 0.54 | 0.07 | 1785 | 901 | 1051 | 0.08 |
| WinDivert 改前 | 15.5 | 0.13 | 74 | 15 | 72 | 0.17 |
| WinDivert 改后 | 2.8 | 0.10 | 181 | 49 | 167 | 0.19 |
| WinDivert 改后但逐包收发 | 5.0 | 0.10 | 60 | 29 | 54 | 0.17 |

运行 52577156768（TUN 改前、代理链和 Mixed；代理链 2 次取中位数）：

| 模式 | 建连 ms | 往返 ms | 单连接下载 | 单连接上传 | 8 连接下载 |
|---|---:|---:|---:|---:|---:|
| TUN 改前 | 31.6 | 15.3 | 151 | 233 | 114 |
| mihomo TUN | 0.78 | 0.08 | 1114 | 854 | 901 |
| TUN 代理链 | 1.4 | 0.13 | 890 | 677 | 817 |
| mihomo TUN 代理链 | 1.3 | 0.15 | 1056 | 971 | 865 |
| Mixed 改前 | 4.0 | 0.03 | 2964 | 481 | 3056 |
| Mixed 改后 | 7.3 | 0.04 | 2922 | 396 | 4260 |
| mihomo Mixed | 0.7 | 0.05 | 1457 | 805 | 2714 |

- **功能**：同一环境下对 TUN（两种协议栈）、WinDivert、Mixed 实测代理规则、代理链、阻断、直连下载校验、代理 UDP 和 300 个并发连接，全部通过；停止与强杀后路由表、网卡、系统代理和 DNS 与启动前一致。NDIS 引擎切换在该机器上启动失败（`PF1016`），由仓库的 `host_engines` 测试另行覆盖。
- **缓冲与 MTU**：smoltcp 栈在 MTU 1500 时把环形缓冲从 16 KiB 加大到 64–256 KiB，上传从约 160 掉到 20–70 MB/s。默认 MTU 已改为 9000。
- **仍落后于 mihomo**：
  - 查发起程序的耗时随系统连接表里的残留条目增加（实测 3800 行约 3 ms，11000 行约 7 ms）。上表的 Mixed 建连是在压测堆满连接表之后量的；清空后复测见下文，约 1.2 ms。
  - WinDivert 吞吐远低于 TUN，大流量建议用 TUN。
  - 节点不支持 UDP 时，发往它的其他 UDP 会回 ICMP 端口不可达，但开着 Windows 防火墙时程序收不到，只能等超时；DNS 查询不受影响（改经 TCP 发出），Mixed 端口的 SOCKS5 UDP 除外。

### 中继接收缓冲（同日后续）

上表里经代理的上传偏慢，原因是中继接受的连接接收窗口停在约 64 KiB。放大到 1 MiB 后（运行 52671412192 用 4 MiB 测得，每项 2 次取中位数；单位 MB/s）：

| 模式 | 16 MiB 分块上传 改前 → 改后 | 单条长连接上传 改前 → 改后 | mihomo（分块 / 长连接） |
|---|---:|---:|---:|
| TUN | 915 → 1055 | 1262 → 1752 | 1240 / 1541 |
| Mixed | 473 → 1290 | 3881 → 5016 | 1466 / 2579 |
| WinDivert | 66 → 92 | 80 → 86 | 无此模式 |

分块上传每块新建一条连接，把建连开销算了进去；传大文件更接近长连接那一列。改为 1 MiB 后在另一台较慢的机器上复测（运行 52675686278）：TUN 分块 355 → 491、长连接 489 → 646（4 MiB 为 685，mihomo 693）。

Mixed 建连复测（运行 52681292770）：每项之间停 130 秒等连接表清空，按「旧、1 MiB、1 MiB、旧」顺序跑。建连中位 1.16–1.18 ms，与缓冲大小无关；分块上传旧 594 / 768，1 MiB 为 1219 / 1221 MB/s。这台机器较慢（直连测试节点建连 0.47 ms），mihomo Mixed 在同类机器上建连 1.1 ms。

## Linux TUN 上传测速（2026-12-31）

- **环境与范围**：一台 4 核云端虚拟机（Ubuntu 24.04），两个网络命名空间用 veth 相连；对端用 mihomo v1.19.36 做 SOCKS5 节点（代理链为两个串联），另一端跑 `iperf3`。对比对象为同一版本的 mihomo TUN（`system` 栈，`mixed` 栈结果相近）。只量到本机转发开销，量不到实体网卡、真实线路，**也量不到 Windows 默认的 TUN 路径**：Windows 的 TCP 走系统协议栈，不经过本次改动的 `smoltcp` 收包路径。
- **改动**：`smoltcp` 不再重复校验从 TUN 读入的 TCP 校验和（内核交给网卡前已经算好；建连的 SYN 仍单独校验）；Linux/macOS 读包缓冲区不再每包清零。改前整个协议栈线程约占满一个核，其中约 17% 花在这次校验上。

单位 MB/s，5 轮交替运行取中位数（改前为 `main` `a6972d2f` 的 TCP 路径）：

| 项目 | 改前 | 改后 | mihomo |
|---|---:|---:|---:|
| 单连接上传 | 732 | 869 | 931 |
| 8 连接上传 | 673 | 858 | 800 |
| 16 MiB 分块上传（每块新建连接） | 736 | 920 | 666 |
| 单连接下载 | 657 | 690 | 674 |
| 两跳代理链：单连接上传 | 731 | 815 | 835 |
| 两跳代理链：8 连接上传 | 764 | 856 | 664 |
| 两跳代理链：分块上传 | 761 | 883 | 588 |

- **仍落后**：单连接上传比 mihomo 慢约 7%；代理链单连接下载慢约 13%（627 对 719）；同样流量下本程序 CPU 时间多约两成。

## Windows TUN 建连与上传复测（2027-01-01）

- **环境与范围**：同「Windows 分流测速」（GitHub Actions `windows-latest`，本机 SOCKS5 测试节点，mihomo v1.19.36）。只量到本机转发开销。不同运行分到的机器快慢可差一倍，只比较同一次运行里的数字。测试开关只在临时分支 `perf/split-speed` 上。
- **修复**：Windows 系统协议栈的 TCP 连接上限曾沿用用户态协议栈的 4096，且把已关闭、还在 10 秒宽限期里的连接也算在内。修复前每秒约 487 个新连接就到顶，之后的新连接被拒绝（运行 53088641772，同一次里 mihomo 为 2974 个）。

建连复测（运行 53096729603，head `e103d796`，3 轮交替取中位数，每步之间停 135 秒；分块上传和长连接在连续建连之后测，系统连接表里留有大量 `TIME_WAIT`）：

| 项目 | 本程序 | mihomo（默认） | mihomo（总是查进程） | 本程序（测试开关：不查进程） |
|---|---:|---:|---:|---:|
| 每秒新建连接 | 2573 | 4226 | 526 | 3890 |
| 建连中位（连接表空闲时，ms） | 0.62 | 0.58 | 0.85 | 0.49 |
| 64 KiB 分块上传（MB/s） | 9 | 104 | 7 | 62 |
| 1 MiB 分块上传 | 124 | 489 | 86 | 292 |
| 16 MiB 分块上传 | 710 | 1129 | 627 | 1110 |
| 单条长连接上传 | 1497 | 1544 | 1538 | 1511 |
| 8 连接上传 | 996 | 1454 | 1388 | 919 |
| 单连接下载 | 1488 | 1491 | 1508 | 1418 |
| CPU 时间（秒） | 31 | 52 | 73 | 23 |

多连接上传复测（运行 53103263908，只测上传，5 轮取中位数，单位 MB/s）：

| 同时上传的连接数 | 1 | 2 | 4 | 8 |
|---|---:|---:|---:|---:|
| 本程序 | 671 | 599 | 495 | 485 |
| mihomo | 702 | 783 | 512 | 762 |

mihomo 在这次运行里波动很大（8 连接有两轮只有 42 和 82 MB/s）。

- **结论**：
  - 建连上限问题已修好。
  - 短连接上传的差距来自查发起程序：连接记录要显示程序名，所以每条新连接都查一次系统连接表；mihomo 默认只在规则用到进程时才查。让它总是查时，比本程序慢。连接表空闲时每条连接只多约 0.1 ms，系统里刚建过几万条连接时多约 6 ms。
  - **仍落后**：多连接同时上传比 mihomo 慢约三成（两次运行分别为 996 对 1454、485 对 762）。已试过并排除：查进程、Wintun 发送环写满（只有首轮丢过几百个包，满了重试、环扩到 32 MiB 都没有变化）、收发包线程占满（大部分时间在等包）；套接字和转发缓冲大小在第一轮试过也没有变化。原因还没查到。

## Windows TUN 与端口代理上传：根因和修复（2027-01-01）

上一节里“多连接上传慢约三成”的原因已查实并修好。环境同上，单位 MB/s，3 轮交替取中位数，列为同时上传的连接数。

- **TUN**：收包线程在 Wintun 队列一空就睡，唤醒的延迟限制了吞吐（线程、阻塞转发只有小幅影响；加大转发线程数没有变化）。改为 5 毫秒内收到 32 个包以上时，收完后继续轮询 200 微秒再睡（运行 53131066571）：

| TUN | 1 | 2 | 4 | 8 | CPU 时间（秒） |
|---|---:|---:|---:|---:|---:|
| 改前（立即睡眠） | 1379 | 1170 | 920 | 889 | 20 |
| 轮询 50 微秒 | 1936 | 1673 | 1416 | 1380 | 33 |
| **轮询 200 微秒（采用）** | 2176 | 1930 | 1511 | 1486 | 33 |
| 轮询 500 微秒 | 2042 | 1752 | 1480 | 1477 | 33 |
| mihomo TUN | 1363 | 1310 | 1418 | 1357 | 39 |

  低速时不轮询：每毫秒发 1 KiB、持续 10 秒，本程序改前改后都用 0.3 秒 CPU，mihomo 0.3 秒；去掉“32 个包”的门槛则要 1.7 秒。

- **端口代理**：转发线程固定为 2 个，4 个以上连接上不去。改为按核数（2～8）开线程（运行 53125049165）：

| 端口代理 | 1 | 2 | 4 | 8 |
|---|---:|---:|---:|---:|
| 改前（2 线程） | 3682 | 5258 | 5221 | 5199 |
| 改后 | 3739 | 5248 | 6607 | 6574 |
| mihomo mixed | 1604 | 2120 | 2719 | 2710 |

- **Linux 本机对照**（4 核虚拟机，端口代理经 SOCKS5，不开 TUN）：8 连接 4350 → 5500，mihomo 约 6250。mihomo 在 Linux 用 `splice` 零拷贝转发（`strace` 确认），同样数据量本程序 CPU 时间约为两倍；本程序还没有用 `splice`。
- **仍未改**：
  - 每条新连接都查发起程序（连接记录要显示程序名）。系统连接表很大时建连明显变慢：Linux TUN 本机测得每秒约 3000 个新连接，mihomo 默认 7400 个；mihomo 设为总是查进程时只有 742 个。
  - 阻塞线程转发在 Windows 端口代理上还能快约四成（9272），但每条连接要两个系统线程，连接多时不可用，没有采用。

## Linux 建连与转发、裸套接字中继（2027-01-01）

环境：4 核云端虚拟机（Ubuntu 24.04），mihomo 由源码 `d3dadab` 构建，本机 SOCKS5 测试节点。只量到本机开销。

- **建连**：查发起程序原来每批都读 `/proc/net/tcp`。系统里刚关掉很多连接时表很大，单条新连接多等约 8 ms。现在用 `NETLINK_SOCK_DIAG` 按地址查单个套接字。两个网络命名空间、开真实 TUN：

| 项目 | 改前 | 改后 | mihomo（不查进程） |
|---|---:|---:|---:|
| 每秒新建连接 | 3113 | 8609 | 8368 |
| 64 KiB 分块上传（MB/s） | 7 | 83 | 119 |
| 1 MiB 分块上传 | 95 | 604 | 518 |
| 16 MiB 分块上传 | 587 | 893 | 977 |

- **端口代理转发**（不开 TUN）：单个方向传过 1 MiB 后改用 `splice`。单位 MB/s，3 轮中位数：

| 同时上传的连接数 | 1 | 2 | 4 | 8 | CPU 时间（秒） |
|---|---:|---:|---:|---:|---:|
| 改前 | 2221 | 3850 | 5118 | 5540 | 35 |
| 改后 | 3778 | 4396 | 5980 | 6306 | 18 |
| mihomo | 3697 | 4626 | 6069 | 6254 | 20 |

- **未改**：Windows 上查发起程序要读整张连接表，公开接口没有按单个连接查的办法，系统刚建过大量连接时建连仍偏慢。
- **Windows 对照**（运行 53151185040，本次改动对比合并前 `1de5f3be`，3 轮中位数，单位 MB/s）：TUN 8 连接上传 1533 对 1497，单条长连接 2238 对 2175；端口代理 8 连接上传 8976 对 9327（单轮在 8696～9591 之间波动）。看不出明显变化。
