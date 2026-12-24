# ProxyFilterGUI 全面审计与待办总清单（长期置顶 TODO）

> 审计基线：`main` (`caaa863`)。本文档分三部分：**A. 本轮开分支直接修复的代码/UI/三端/文档缺陷**、**B. 需真机/签名/外部依赖的长期验收项**、**C. 独立大需求 / 设计边界（待拍板）**。
> 每完成一项并合入 `main` 后在此勾选并补充验证记录。

---

## A. 代码层面可修复项（本轮将开分支 `fix/parity-audit` 落实）

### A1. 代理分流引擎与核心（P0 / P1 / 精选 P2）

- [x] **[P0] `WfpFirewall` 防护与规则误拦修复**（`crates/proxyfilter-engine/src/wfp.rs`、`wfp/compiler.rs`）
  - [x] `BlockIpv6WhenProxyIsV4` 漏检 `dns_ip_leak_protection`，导致关闭防泄漏时仍无条件拦全部 IPv6。
  - [x] 同时含 `domains` 与 `cidrs` 的 AND 规则丢弃域名条件，误拦整段 CIDR。
  - [x] `TransportProtocol::Quic` 未限定端口 `443`，误拦全部 UDP。
  - [x] `Block` 规则带 `udp_action = Direct/Proxy` 时仍阻断 UDP。
  - [x] `report.truncated`（超过 `MAX_WFP_FILTERS = 512`）未记录日志。
- [x] **[P0] `DirectNic` 委派失败静默报 Running 与协议忽略**（`crates/proxyfilter-engine/src/direct_nic.rs`）
  - [x] 存在按应用/域名/端口规则但所有委派引擎启动失败时，不再吞错静默报 `Running`。
  - [x] 纯 CIDR 路由规则带单协议限制（`Tcp`/`Udp`/`Quic`）时不安装全局 IP 路由误伤其他协议。
- [x] **[P0/P1] `WinDivert` 防护、限流与一致性修复**（`crates/proxyfilter-engine/src/windivert_engine.rs`）
  - [x] 接入 DNS 防环（`loop_guard.check_dns_query`）与非 A/AAAA 过滤（`DnsFrames`）。
  - [x] 接入统一并发上限 `limits::flow_limit` + `note_limit_reached`（补齐 TCP 限流，替换写死的 UDP `512`）。
  - [x] `packet_loop` 补齐 `dns.bypass_lan_multicast` 链路本地与广播绕过；复用快照避免二次读锁；`open_diverted_udp_upstream` 补齐 `ASSOCIATE` 后防环校验。
  - [x] 修复 `rule_source` 写死 `User`、`udp_session_timeout_secs` 裁剪 `(5,300)`→`(1,86400)`、`lookup_proxy`→`lookup_route`、多余二次 `udp_policy_rejects`、`replace_context` 存活检查。
- [x] **[P1] macOS `Tun` IPv6 分裂路由缺 `-ifscope` 伴随路由**（`crates/proxyfilter-engine/src/tun/unix_tun.rs`）
  - [x] 为 `::/1` 与 `8000::/1` 补齐 `-ifscope <v6_iface>`（修复 macOS 26+ `IPV6_BOUND_IF` `ENETUNREACH`）。
- [x] **[P1] `Tun` 与 `transparent` 策略一致性修复**（`tun/stack.rs`、`tun/upstream.rs`、`transparent/udp.rs`）
  - [x] `DropUdp443ToForceTcp` 移至 `relay.decide` 之后（不误拦 `LoopGuard`），补 `flow.block()` 与日志/缓存。
  - [x] `TunStack` 热重载规则版本变化时清理/重评 `udp_sessions`；TCP 路径补 `bypass_lan_multicast`。
  - [x] `tun/upstream.rs` 尝试双栈代理的全部解析地址（非仅 `.next()`），DNS 拦截补 `block()` 与日志。
- [x] **[P1] `connections.rs` 监听器截断导致代理核心 PID 豁免失效**（`crates/proxyfilter-engine/src/connections.rs`）
  - [x] 将 `SocketState::Listen` 排名提前，避免连接数超过 8192 时截掉本地代理核心监听套接字。
- [x] **[P1] `os_compat.rs` 修复 `test_signing` 与 Linux `CAP_NET_ADMIN` 探测**（`crates/proxyfilter-engine/src/os_compat.rs`）
- [x] **[P1/P2] 其他引擎小修**
  - [x] `chain.rs` `http_connect` 跳过 `100`/`102`/`103` 临时响应。
  - [x] `EbpfRedirect` 回退模式 `tcp6` 就绪但 `udp6_ports` 全 0 时记录明确告警；`WfpCalloutRedirect` `port6 == 0` 记录明确告警。
  - [x] `macos/NetworkExtension/Extension/Provider.swift` 排除规则补 `0.0.0.0/8` 与 `::/128`。
  - [x] `proxyfilter-core/src/config/validate.rs` 检查方括号 IPv6 字面量一致性。

### A2. 前端可视化页面与四语同步（P1 / 精选 P2 / P3）

- [x] **[P1] 修正系统代理文案与实现矛盾（四语）**（`locales/*/engines.json`）：不再声称“停止时会自启端口”，方向“上方”→“下方”，统一 `zh-CN` `nic_use`，删除 10 个废弃孤儿键。
- [x] **[P1] 统一引擎状态展示**（`ui/views/engines.rs`、`ui/views/rules/bar/engine.rs`）：正确展示 `Degraded`/`StubReady`；规则快捷栏改读 `display_status()` 并在旧配置启用 `MixedInbound` 时保留匹配项。
- [x] **[P1] 防护页平台与策略一致**（`ui/views/protection.rs`）：`sw-dnscache-loop` 仅 Windows 显示；准确呈现 `Ipv6LeakPolicy` 三态（`DualStack` / `BlockIpv6WhenProxyIsV4` / `DirectIpv6`）而非误报为关闭。
- [x] **[P1] 规则快捷栏档案菜单**（`ui/views/rules/bar/profile.rs`）：空档案列表仍显示“另存为/管理”；补齐 `group`/`chain` 编辑态拦截。
- [x] **[P1] 确认弹窗关闭按钮无障碍标签**（`ui/views/confirm_modal.rs:664`）：`eng_tr::cancelled()` → `common::close()`。
- [x] **[P2] UI 数据与交互瑕疵**：
  - [x] `proxies/table.rs`：`Field::Server` 探测旋转状态解绑 `ip_running`；空态判空补 `proxy_chains.is_empty()`。
  - [x] `shell/titlebar.rs`：`ports_only` 胶囊补分隔符；Wayland 下隐藏/禁用无效的置顶按钮。
  - [x] `updates/view.rs`：`Phase::Idle` 不显示“正在检查…”。
  - [x] `connections/page.rs`：暂停时 QUIC 筛选改读 `shown_snapshot(app)`。
  - [x] `ui/appearance.rs`：Windows 10 不再显示 `"Auto (Mica)"`；替换窗口图标时 `DestroyIcon` 旧句柄。
  - [x] `locales/zh-TW/{protection,settings,overview,ports}.json`：清理混入简体字、引号、`->` 与术语混用。
  - [x] `shell/frame.rs` 最大化按钮无障碍标签随 `is_maximized()` 切换；`settings/service.rs` 图标按钮补 `accessibility_label`。

### A3. 三端系统能力与打包一致性（P1 / 精选 P2 / P3）

- [x] **[P1] Linux AppImage 自启动路径**（`crates/proxyfilter/src/system/unix.rs`）：优先使用 `$APPIMAGE` 而非临时 `/tmp/.mount_*`。
- [x] **[P1] Windows NSIS 卸载清理 `ProxyFilterService`**（`installer/ProxyFilterGUI.nsi`）：卸载时先停止并删除残留服务。
- [x] **[P1] Unix 更新器残留与多架构识别**（`crates/proxyfilter/src/core/update/install.rs`）：备份目录不再留在 macOS `Contents/MacOS/` 内；`installed_by_dpkg()` 支持 `proxyfiltergui:<arch>.list`。
- [x] **[P2/P3] 三端小修**：
  - [x] `system/win32.rs` `set_autostart` 改用 `RegCreateKeyExW`。
  - [x] `system/unix/linux_window.rs:76` X11/XWayland 缩放不因存在 `WAYLAND_DISPLAY` 直接跳过。
  - [x] `system/unix/macos_window.rs:73` `window.screen()` 为空时回退 `NSScreen::mainScreen`。
  - [x] `tray/linux.rs` 扩展 `GTK_THEME` 匹配（`BreezeDark`/`_Dark`）并避免 `repaint()` 双次刷新旧色调。
  - [x] `core/cli.rs` `--help` 标注 `--service` 仅 Windows。
  - [x] `ui/app_icons.rs:413` macOS 嵌套 `.app/` 改用 `.rfind(".app/")`。

### A4. 文档与失效链接同步

- [x] 更新 `docs/NEXT_PHASE_PLAN.md`、`docs/ROADMAP_AND_ISSUES.md`、`docs/ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md`、`docs/ADVANCED_PROTECTION.md`、`docs/STYLE_STUDY_AND_REMAINING_WORK.md`、`docs/TESTING.md`，修复 11 处失效相对链接与过时结论（`WinsockHook`、`SystemProxyPac`、`WinDivert` 8KB→32KiB、PR 检查分层等）。

---

## B. 需真机 / 签名 / 外部依赖的未实测项（长期保留）

### 【Linux】未测试内容

- [ ] **Wayland 真实托盘隐藏 / 唤起窗口行为**：原生 GNOME/Mutter、KDE/KWin、Sway 下关闭到托盘、StatusNotifier 点击恢复、`xdg-activation-v1` 二次启动唤起。
- [ ] **Linux 托盘图标亮/暗色自动切换实机复核**：真实 GNOME / KDE 切换深浅色时验证 Portal `color-scheme` 与 `GTK_THEME` 回退（含 Wayland 隐藏期间）。
- [ ] **带合成器桌面的边框与阴影**：真实 KDE / GNOME / Xfce（合成器开启）复核仅一套标题栏按钮、阴影无黑边、右键菜单、拖拽与双击最大化。
- [ ] **XDG Desktop Portal 文件对话框**：GNOME / KDE 下导入、导出、取消与不可用错误（`PF5305` / `PF5306`）。
- [x] **Linux 内核 `< 6.10` 的 eBPF helper `#120` → `#14` 回退**。2026-12-23 在 Ubuntu 6.8 内核虚拟机里实测：原来每次都用 `#120`，6.10 以前直接启动失败；现在只在容器（嵌套 PID 命名空间）里用 `#120`。
- [ ] **eBPF `/104` IPv6 槽位路由边缘场景**：显式绑定非 `::1` 源地址、`table local` 失败自动回退 4-stripe 端到端、`SIGKILL` 强杀后残留路由接管与删除。
- [ ] **真实宿主网络与系统代理**：nftables、TUN、双网卡 `DirectNic` 抓包、GNOME `gsettings` / KDE `kreadconfig` 代理写入与还原、`nmcli` Wi-Fi 切换。
- [ ] **发行版与架构**：Debian 12 图形会话、Linux ARM64 原生桌面、AppImage / deb 安装卸载闭环、`ps -o rss` 对照。
- [ ] **无障碍**：Orca 读屏器。

### 【macOS】未测试内容

- [ ] **编译与工具链**（PR #20 已在 GitHub Actions `macos-15` 通过 `Full desktop (macos-15)` 9m57s 与 `Full Headless (macos-latest)` 1m46s，仍待真机交互复验）：
  - [ ] 本机 Xcode / Apple SDK 执行 `scripts/check-unix-desktop.sh` 与 `macos/NetworkExtension/build.sh --check`。
  - [ ] `.SystemUIFont` 与 PingFang 回退渲染。
- [ ] **Network Extension 系统扩展**：Developer ID 签名、权限与公证、安装/允许/重启加载/卸载闭环、真实 `nesessionmanager` 与其他 VPN 共存 DNS 行为。
- [ ] **系统代理 / 网络 / TUN / Wi-Fi / pf**：`networksetup` 多服务还原、CoreWLAN 定位权限与扫描、`utun` + `-ifscope`（含 macOS 26+）、`pf` 管理员接管与 `libproc`。
- [ ] **窗口与桌面集成**：红绿灯对齐/拖动/双击、毛玻璃与强调色、菜单栏托盘与隐藏期深浅色变化、`LaunchAgent` 自启动、`proc_pidinfo` RSS 对照、原生文件选择器、Release 更新闭环。
- [ ] **2026-12-23 新界面**：红绿灯是否对齐 48 高的标题栏，Command 组合键，CSV 保存，触摸板滚动。
- [ ] **选择程序弹窗**：拖到窗口上的方框与选中结果、多显示器与不同缩放、`.app` 辅助程序与 XPC 服务归属、没有录屏权限时的表现、在 Finder 里显示文件。
- [ ] **无障碍**：VoiceOver 读屏器。

### 【Windows】未测试内容

- [ ] **Windows 任务栏托盘亮/暗色自动切换实机复核**：真实 Windows 10/11 切换深浅色时 `SystemUsesLightTheme` + `WM_SETTINGCHANGE` 即时切色，以及 `explorer.exe` 重启恢复。
- [x] **WinDivert 驱动的 IPv4 分流**：GitHub 的 Windows 机器用签名驱动实测 10 项（程序、端口、域名、UDP、QUIC），由 [host_engines](../crates/proxyfilter-engine/tests/host_engines.rs) 随 `PR Full Check` 运行。
- [ ] **WinDivert 其余场景**：IPv6、DNS 检查、限流与防泄漏，和桌面版 Windows 10/11。
- [ ] **真实 WFP 内核重定向驱动**：`proxyfilter_redirect.sys` 微软签名加载、HVCI / Secure Boot、Driver Verifier 压测。
- [x] **WFP 防火墙动态会话**：同一测试覆盖只写程序名的阻断、默认动作「阻断」加放行程序，以及停止后恢复。
- [ ] **WFP 防火墙其余场景**：QUIC:443、IPv6 防泄漏及崩溃清理。
- [x] **Wintun 虚拟网卡的 IPv4 分流**：同一测试 10 项，停止后网络恢复。
- [ ] **Wintun 其余场景**：IPv6、多网卡与休眠恢复。
- [ ] **安装器与服务**：NSIS 安装/卸载（含 `ProxyFilterService` 清理）、UAC `--service` 生命周期、单文件内嵌驱动保护 DACL。
- [ ] **Windows 11（≥ 22621）切换窗口材质**：在设置里依次切换云母、深色云母、亚克力、纯色，确认没有黑闪、卡顿，标题栏和侧栏不会变得全透明；从托盘恢复后材质不变。
- [ ] **Windows 10（< 22621）桌面外观**：标题栏圆角/暗色属性、磨砂材质文案与渲染。
- [ ] **2026-12-23 新界面**：侧栏与页面栏、标题栏搜索、列宽和详情面板拖动、`Ctrl` 暂停、CSV 保存，云母和亚克力材质下的观感。
- [ ] **选择程序弹窗**：拖到窗口上的方框与选中结果、多显示器与混合 DPI、商店应用、以管理员身份运行的窗口、在资源管理器里显示文件。
- [ ] **无障碍**：NVDA / 讲述人读屏器。

### 【通用与远端 CI】未测试内容

- [x] **PR `pr-full.yml`（`run-ci`）跨平台矩阵**：已在 PR #20（run `50519131994`）全部通过。
- [ ] **发布工作流 `ci.yml`（`test` / `build` 模式）**：尚未触发真实发布构建与签名制品验收。
- [ ] **真实上游 / 双网卡 / DoH / DoT / 1 小时耐力压测与第三方 PPX/YAML 互操作**。
- [ ] **多屏混合 DPI、输入法组合输入、系统语言切换重启、真实 `PF9000` 崩溃计数触发**。

---

## C. 独立大需求 / 架构取舍（未排入本轮小修，待拍板）

- [x] **配置项 UI 补齐**：`tun_name`、`tun_mtu`、`bypass_lan_multicast` 在 TUN 设置里，`exempt_process_names` 在高级防护页。
- [ ] **WinDivert 热路径异步进程归属**：目前仍在收包线程调用 `lookup_tcp_owner` / `lookup_udp_owner`（`Tun`/透明引擎已改为后台批量解析）。
- [ ] **上游代理认证与客户端 TLS / 额外协议**（`Socks4a` / `Https` / `Shadowsocks`）。
- [ ] **配置文件加密**、**FakeIP / 内置 DNS 服务**、**跨用户会话服务 IPC（命名管道）**。
- [ ] **非 relay 的独立 `DirectNic` 按应用出站路径**。
- [ ] **PR 自动审查**（需在浏览器从 Marketplace 安装 CodeRabbit / Gemini Code Assist）。
- [ ] **历史 Contributors 侧栏 bot 头像**（来自已合并 PR #2/#3 作者身份，不重建仓库无法清除）。
- [ ] **macOS Bundle ID 统一**（`com.proxyfiltergui.desktop` / `com.proxyfilter.gui` / `com.proxyfiltergui.app`）、**Linux Portal `accent-color` / `SettingChanged` 实时订阅**、**`installer/build-unix.sh` 签名公证参数**、**`icon.sh` 改用矢量 `logo.svg`**、**Linux SVG/多尺寸应用图标**、**macOS CoreWLAN 定位授权引导按钮**、**Windows 文件对话框 `hwnd_owner` 与 `CommDlgExtendedError`**。
- [ ] **已确认的设计边界**：`EbpfRedirect` 显式绑定非 `::1` 源地址的 IPv6 socket 边缘行为；`EbpfRedirect` `LRU_HASH` >65k 活跃流驱逐；`WfpFirewall` 仅阻断且不支持只写域名的规则；`PfRedirect`/`WfpCalloutRedirect` 仅 TCP；`WinDivert` 不支持 ARM64 / 24H2 HVCI。
