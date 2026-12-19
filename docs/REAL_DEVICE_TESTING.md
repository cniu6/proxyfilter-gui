# 多端真机未测试内容清单（长期跟踪）

> 本文件汇总尚未在真机 / 完整桌面 / 真实权限环境下验证的事项，对应长期 Draft PR，每完成一项实测后补充环境与结果再勾选。

## 【Linux】未测试内容

- [ ] **Wayland 真实托盘隐藏 / 唤起窗口行为**：在原生 Wayland 会话（如 GNOME/Mutter、KDE/KWin、Sway）验证 `WAYLAND_DISPLAY` + `is_wayland_window` 路径下点击关闭隐藏到托盘、StatusNotifier 点击恢复、二次启动激活令牌（`xdg-activation-v1`）唤起窗口。
- [ ] **Linux 托盘图标亮/暗色自动切换实机复核**：PR #20 已通过 `Full desktop (ubuntu-22.04)` 编译与单测，仍需在真实 GNOME / KDE 会话切换深浅色时验证 XDG Desktop Portal `org.freedesktop.appearance` / `color-scheme` 读取与 `GTK_THEME` 回退在面板上的图标翻转。
- [ ] **带合成器桌面的客户端边框与阴影**：在真实 KDE / GNOME / Xfce（合成器开启）复核整窗标题栏按钮数量（应仅一套）、半透明阴影无黑边、右键标题栏菜单、拖拽移动与双击最大化。
- [ ] **XDG Desktop Portal 文件对话框**：在带 `xdg-desktop-portal` 的真实 GNOME / KDE 会话各测一次导入、导出、取消与选择器不可用错误（`PF5305` / `PF5306`）。
- [ ] **Linux 内核 `< 6.10` 的 eBPF helper `#120` → `#14` 回退**：当前 WSL 验证内核为较新版本，尚未在 `< 6.10` 真机内核验证 `bpf_get_ns_current_pid_tgid` 被拒后自动回退 `(0, 0)`（helper `#14`）。
- [ ] **eBPF `/104` IPv6 槽位路由边缘场景**：
  - [ ] 显式 `bind(non-::1_ip)` 绑定非回环 IPv6 源地址的套接字经 `SO_BINDTODEVICE("lo")` 槽位路由时的行为（必要时评估回退 `[::1]` 4-stripe）。
  - [ ] 受限容器 / 无法写入 `table local` 路由时自动回退 `[::1]` + `socket_cookie` + 4-stripe 模式的完整端到端运行测试。
  - [ ] 进程被 `SIGKILL` 强杀后残留 `fd70:6672:6f78::7f00:0/104` 路由在下次启动被 `route replace` 接管及停止后彻底删除。
- [ ] **真实宿主权限下的网络与系统代理**：
  - [ ] 真实 `nftables` 接管、冲突拒绝、停止逆序清理（当前在隔离 `netns` 验证）。
  - [ ] 真实 TUN 启停、断开恢复、双网卡 `DirectNic` 真实出口抓包。
  - [ ] GNOME（`gsettings`）与 KDE（`kreadconfig`/`kwriteconfig` 5/6）真实系统代理写入、第三方接管拒绝覆盖与逐键还原。
  - [ ] `nmcli` 真实 Wi-Fi 可见列表、连接切换与密码错误码拆分（Linux 设置页隐藏 Windows 专属项的桌面复核）。
- [ ] **发行版与架构**：
  - [ ] Debian 12 图形桌面会话实跑（此前仅验证 glibc 2.36 加载器 CLI/自检）。
  - [ ] Linux ARM64 原生桌面运行、AppImage / deb 安装与卸载闭环。
  - [ ] 真实桌面 `ps -o rss` 与底部状态栏驻留内存数值对照。
- [ ] **无障碍**：Orca 读屏器实测。

## 【macOS】未测试内容

- [ ] **编译与工具链**（PR #20 已在 GitHub Actions `macos-15` 通过 `Full desktop (macos-15)` 9m57s 与 `Full Headless (macos-latest)` 1m46s，仍待真机交互复验）：
  - [ ] 用 Xcode / Apple SDK 执行 `bash scripts/check-unix-desktop.sh`（及 `--release`），确认本机 `tray/mac.rs` 与桌面 GPUI 目标编译链接通过。
  - [ ] 执行 `bash macos/NetworkExtension/build.sh --check` 编译 App / Extension 两个 Swift 目标并跑协议样本测试（含 `Provider.swift` `ManagedRelay` 保持/取消/3s `.waiting` 定时器、`FlowRelay.swift` `deinit` 兜底、`ProxyControl.swift` `extensionNotFound` 卸载返回码 `0`）。
  - [ ] `.SystemUIFont` 与 PingFang 回退在真机渲染中/英/日文。
- [ ] **Network Extension 系统扩展**：
  - [ ] Developer ID 签名、`com.apple.developer.networking.networkextension` 权限配置与公证。
  - [ ] 扩展安装、激活、用户“允许系统扩展”审批、重启/注销后加载与卸载闭环。
  - [ ] 真实 `nesessionmanager` 下后台监控启停、断开恢复、进程归属与停止时限；与另一款 VPN 共存时的 DNS 行为（参考 ProxyBridge #264）。
- [ ] **系统代理 / 网络 / TUN / Wi-Fi / pf**：
  - [ ] `networksetup` 多网络服务系统代理写入、切换、部分失败、第三方接管与还原。
  - [ ] CoreWLAN 可见网络与 SSID 读取（含定位权限提示及 `NSData`→`CWNetwork` ABI）。
  - [ ] `utun` TUN 数据面、`DirectNic` `-ifscope` 分裂路由与 `IP_BOUND_IF`（含 macOS 26+）。
  - [ ] `pf` 重定向（管理员、`com.apple/proxyfilter` 锚点、`DIOCNATLOOK`、`libproc` 非阻塞扫描 `spawn_blocking`）。
- [ ] **窗口与桌面集成**：
  - [ ] 红绿灯与 36px 标题栏对齐、拖拽移动与双击缩放/最小化。
  - [ ] `NSVisualEffectView` 毛玻璃、`controlAccentColor` 强调色、深浅色 KVO 防循环。
  - [ ] 菜单栏托盘图标、`close_to_tray` 隐藏/召回、LaunchAgent 自启动与二次启动唤醒。
  - [ ] 底部状态栏驻留内存读数与 `proc_pidinfo(PROC_PIDTASKINFO)` 实测对照。
  - [ ] 原生文件选择器导入/导出/取消路径。
  - [ ] 真实 Release 更新包下载、校验、替换闭环。
- [ ] **无障碍**：VoiceOver 读屏器实测。

## 【Windows】未测试内容

- [ ] **真实 WinDivert 驱动拦截**：双栈 relay、回环防护、原子 2-bit NAT 状态表、`ipv6_blocked` 门控在真实签名 `WinDivert.sys` 下的 TCP/UDP 抓包验证。
- [ ] **真实 WFP 内核重定向驱动**：`proxyfilter_redirect.sys` 微软签名加载、HVCI / Secure Boot 兼容性、IRQL / `ExAllocatePoolZero` 实机压测与异常退出清理。
- [ ] **真实 WFP 防火墙动态会话**：管理员权限下 `FWPM_SESSION_FLAG_DYNAMIC` 阻断规则、QUIC/IPv6 防泄漏及崩溃自动清理。
- [ ] **真实 Wintun 虚拟网卡**：`wintun.dll` 动态加载、分裂路由与 `IP_UNICAST_IF`/`IPV6_UNICAST_IF` 抓包（确认直连流量不绕回 Wintun）。
- [ ] **安装器与单文件内嵌驱动**：真实 NSIS 静默/交互安装卸载、`CARGO_TARGET_DIR` 构建脚本、保护 DACL 实测。
- [ ] **Windows 任务栏托盘亮/暗色自动切换实机复核**：PR #20 已通过 `Full Windows desktop` 编译与单测，仍需在真实 Windows 10/11 资源管理器切换系统任务栏深浅色时复核 `SystemUsesLightTheme` + `WM_SETTINGCHANGE`（`ImmersiveColorSet`）图标即时切换。
- [ ] **无障碍**：NVDA / 讲述人读屏器语音与盲文实测。

## 【通用与远端 CI】未测试内容

- [x] **PR `pr-full.yml`（`run-ci`）跨平台矩阵**：已在 PR #20（run `50519131994`）全部通过（`Full Headless macos/windows`、`Full Linux data plane`、`Full Windows desktop`、`Full desktop macos-15/ubuntu-22.04`）。
- [ ] **发布工作流 `ci.yml`（`test` / `build` 模式）**：尚未触发真实发布构建与签名制品验收。
- [ ] **多屏高 DPI 与输入法**：多显示器混合缩放、输入法组合输入、切换系统显示语言后重启。
- [ ] **PR 自动审查（待你确认）**：如需免费开源 Review，需先在浏览器从 GitHub Marketplace 安装 CodeRabbit 或 Gemini Code Assist。
- [ ] **历史 Contributors 侧栏 bot 头像（待你确认）**：来自已合并 PR #2/#3 作者身份，不重建仓库无法清除。
