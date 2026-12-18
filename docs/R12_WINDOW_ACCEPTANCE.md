# R12 / R13 实窗验收记录（2026-12-13）

本页按批次记录窗口验收。每次使用独立配置，结果和未覆盖项均以当次构建为准。

## 版本 0.01 实窗

2026-12-17，基于 `d0b5c1d` 的本地工作区。Linux x64 在 WSL2 Kali 的独立 Xvfb 会话运行调试版，XTest 发送点击，Vulkan 使用软件渲染。使用同一环境和最终优化版复跑总览跳转、端口多选与取消、引擎页、模式菜单、回环 Mixed 启停与深色窄窗。本节归档图来自优化版。只截取与测试进程 PID 匹配的窗口。配置使用默认阻断、关闭主引擎自启以及随机回环端口。

| 场景 | 实测结果 |
| --- | --- |
| 英文浅色 1120×710 | 逐一进入总览、连接、规则、节点、端口、引擎、防护、工具与设置。一个独立入口运行而主引擎停止时，[总览](acceptance/linux-001-overview.png)与连接页提示客户端填写代理地址。总览按钮进入端口页 |
| 选择与取消 | 选择 IPv4 和 IPv6 两行，点击批量删除，核对数量后取消。[两行均保留选中](acceptance/linux-001-ports.png)，退出后配置逐字节未变 |
| 规则页快捷栏 | 单独用旧 Mixed 配置核实点击启动之前没有监听。启动后测试 CONNECT 返回 403。打开停止确认框、取消、再打开时均能连到端口并得到 403。[确认停止](acceptance/linux-001-stopped.png)后新连接失败。退出时配置未变 |
| 引擎页 | [Linux 依赖提示](acceptance/linux-001-requirements.png)明确指出缺少 `/dev/net/tun`。规则页的[模式菜单](acceptance/linux-001-modes.png)只列 TUN、nftables、eBPF、DirectNIC。未启动系统级接管 |
| 英文深色 760×540 | [端口页](acceptance/linux-001-ports-compact.png)的系统代理选项另起一行。[引擎页](acceptance/linux-001-requirements-compact.png)的缺失项换行显示，启停与 IPv6 开关可见 |
| Windows 11 x64 | UI Automation 校验九个导航入口、总览状态、批量选择与本机端口反查。没有传入联网检查开关 |

**整窗截图核对标题栏归属。** 同一调试版在私有 Xvfb `:171`（1360×900）、bubblewrap 挂载隔离和 Debian 12 解包出的窗口管理器中运行，用 `import -window root` 截取完整桌面并核对只有测试窗口一个客户端。两组的标题栏和按钮都不重叠。

| 窗口管理器 | 实测结果 |
| --- | --- |
| Xfwm4 4.18，无合成器（`_NET_WM_CM_S0` 无所有者，`_NET_SUPPORTED` 含 `_GTK_FRAME_EXTENTS`、`_NET_WM_MOVERESIZE`、`_NET_WM_STATE_HIDDEN`） | GPUI 请求自绘边框，窗口根属性 `_NET_FRAME_EXTENTS=0,0,0,0`、`_GTK_FRAME_EXTENTS=20,20,20,20`、`_MOTIF_WM_HINTS=0x2,0x0,0x0,0x0,0x0`。整窗只有一套自绘标题栏和三个按钮（固定、最小化、最大化、关闭），没有系统标题栏。XTest 点击自绘按钮：最大化后窗口 1360×900 并带 `MAXIMIZED_HORZ/VERT`，还原到 1200×780；最小化进入 `_NET_WM_STATE_HIDDEN`，同目录二次启动唤醒恢复 1200×780；点击关闭退出码 0、配置逐字节未变。截图 [CSD 整窗](acceptance/linux-001-csd-xfwm4.png) |
| Openbox 3.6，无合成器（`_NET_SUPPORTED` 不含 `_GTK_FRAME_EXTENTS`） | GPUI 判定不支持自绘边框，`_MOTIF_WM_HINTS=0x2,0x0,0x1,0x0,0x0`（请求服务端边框），没有 `_GTK_FRAME_EXTENTS`。窗口管理器画一条带最小化、最大化、关闭的标题栏，客户区内只有应用自己的固定按钮，三颗系统按钮不重复。截图 [Openbox 整窗](acceptance/linux-001-openbox-frame.png) |
| Xfwm4 4.18，启用合成器 | 本机 Xvfb 下 xfwm4 报 `Another compositing manager is running on screen 0` 后退出，未取得可用画面。合成器下的阴影混合仍只有开发期 KDE 记录，本轮未复验 |

**未覆盖** macOS 原生实窗、实体读屏器、原生 Wayland、真实 Wi-Fi 切换、系统代理写入、驱动和路由接管。Xvfb 与桌面合成器的字体和窗口边框可能不同。并行编译时一次固定延时取到黑帧，改成等待可识别的内容后复跑通过。本轮两组整窗截图只核对标题栏、按钮与基本窗口状态，未做多屏、高 DPI 与合成器阴影。

## 2026-12-13 的 Release 记录

## 方法与边界

- 候选：`target/release/proxyfilter.exe`，15,181,824 字节，SHA-256 `D54E619C0C3F14477649963811C336A43835F17CE1E34524EF8C4DC23CEF4997`；Windows 11，96 DPI。
- 每次启动都用独立临时数据目录（`--data-dir`），预写 `preferences.toml` 选择语言；不触碰真实配置、系统代理、网卡与网络。
- 切页通过向窗口投递鼠标消息完成，再用 `PrintWindow` 抓整窗图像。截图只含本程序窗口。
- 只读操作：切页、切主题、切语言、改留存天数、清日志确认流程。未新建规则或节点，未改监听端口。

## 结果

| 项目 | 结果 |
| --- | --- |
| 中文九页 | 总览、连接记录、分流规则、代理节点、网卡出口、监听引擎、高级防护、配置管理、设置全部打开并截图，正文中文 |
| 英文九页 | 全部打开并截图，正文无汉字；仅语言选项本身写作“简体中文” |
| 深浅主题 | 设置、分流规则、高级防护在浅色与深色下均可读，选中态用主色，边框与背景对比正常 |
| 语言切换 | 设置页三分支可见可点：点击 English 后立即变英文（顶部显示“Settings saved”，侧栏/页标题同步）、切到保护与规则页仍为英文；再点回“跟随系统”，本机系统语言为中文，全界面立即恢复中文。`preferences.toml` 同步写入对应值 |
| 窄窗 780×579 | 九页均可读，长句自动换行，按钮不截断，列表可滚动 |
| 错误提示 | 端口占用显示 `Operation failed: The local port is in use. … · PF8002`，旧监听与配置未变 |
| 日志确认 | 清除按钮需二次确认，离开设置页后确认态失效，成功后显示已清除 |

## 本轮修复的界面问题

| 问题 | 处理 |
| --- | --- |
| 高级防护页 UDP 行与 QUIC 行都写作“阻止 UDP:443”，两个不同策略无法区分 | UDP 行保持“阻止 UDP:443 / Block UDP:443”；QUIC 行改为“丢弃 UDP:443 / Drop UDP:443”，两项策略一眼可分辨 |
| QUIC 分组标题把解释塞进标签，使该行按钮折到第二行 | 标题恢复为“UDP 443 策略 / UDP 443 policy”，按钮回到同一行；“端口本身不识别协议”与“是否回退 TCP 由应用决定”并入下方提示行 |

## 截图

以下为本轮候选构建的整窗截图，只包含本程序窗口。

| 文件 | 内容 |
| --- | --- |
| [zh-overview.png](acceptance/zh-overview.png) | 中文流量总览 |
| [en-overview.png](acceptance/en-overview.png) | 英文流量总览 |
| [zh-protection.png](acceptance/zh-protection.png) | 中文高级防护（UDP 与 QUIC 两项策略已分开） |
| [en-protection.png](acceptance/en-protection.png) | 英文高级防护 |
| [zh-settings-light.png](acceptance/zh-settings-light.png) | 浅色主题下的设置页 |
| [en-settings-narrow.png](acceptance/en-settings-narrow.png) | 窄窗英文设置页 |
| [zh-to-en-live.png](acceptance/zh-to-en-live.png) | 运行中从中文切到 English 后的设置页 |
| [en-protection-live.png](acceptance/en-protection-live.png) | 切换后直接进入高级防护页，仍为英文 |

macOS 托盘适配（PR #2，隔离目录 `/tmp/pf-edge`、回环端口，裁剪后仅含本程序区域）：

| 文件 | 内容 |
| --- | --- |
| [macos-tray/overview-light.png](acceptance/macos-tray/overview-light.png) | 浅色主题 macOS 流量总览整窗（侧边栏品牌头） |
| [macos-tray/overview-dark.png](acceptance/macos-tray/overview-dark.png) | 深色主题 macOS 流量总览整窗（跟随系统外观） |
| [macos-tray/tray-menu.png](acceptance/macos-tray/tray-menu.png) | 菜单栏托盘三项菜单（打开 / 隐藏到托盘 / 退出） |
| [macos-tray/icon-light-menubar.png](acceptance/macos-tray/icon-light-menubar.png) | 浅色菜单栏下的深色图标 |
| [macos-tray/icon-dark-menubar.png](acceptance/macos-tray/icon-dark-menubar.png) | 深色菜单栏下的浅色自适应图标 |

## Linux/KDE 托盘补充验收（2026-12-16）

| 文件 | 内容 |
| --- | --- |
| [linux-kde-overview.png](acceptance/linux-kde-overview.png) | KDE X11 HiDPI 中文流量总览，无合成器下仍保持自绘窗口边框且无黑边 |
| [linux-kde-settings.png](acceptance/linux-kde-settings.png) | Linux HiDPI 设置页，Windows 专属材质/内存/服务项已隐藏，托盘开关可用 |
| [linux-kde-tray.png](acceptance/linux-kde-tray.png) | KDE StatusNotifier 托盘图标 |

实测自绘关闭按钮隐藏到托盘、D-Bus 激活恢复、同数据目录二次启动唤醒并静默退出；恢复后 `SKIP_TASKBAR` 清除。详细命令与未覆盖项见 [TESTING.md](TESTING.md#linuxkde-桌面托盘与单实例唤醒验收2026-12-16)。

## Windows 更新与读屏接口（2026-12-17）

功能提交 `1622451`，Windows 11 Pro 26300 x64，使用单独的 `--data-dir`、临时回环端口、Mixed 停止状态与默认阻断。窗口设为实色、停用动画，以 `PrintWindow` 仅采集被测程序。测试后核对配置哈希不变。可用 `pwsh -NoProfile -File scripts/check-accessibility.ps1` 复测导航与静态文本。附加 `-CheckAbout` 会从测试窗口发起公开版本查询。

| 实窗场景 | 结果 |
| --- | --- |
| UI Automation 与定向按键 | 侧栏七个按钮均可聚焦。总览下载指标有数值文本。向测试窗口发送 Enter 打开设置，空格切到关于，Enter 打开代理输入。另验欢迎弹窗的名称、说明与 Tab 焦点样式 |
| [中文窄窗，GitHub 代理](acceptance/update-zh-proxy.png) | 760×540 逻辑像素，深色。实查仓库未发布正式版。代理编辑框可从 UIA 写入。无效路径显示 PF5401，未监听的本机端口显示 PF5402，清空后重新查询成功。日志未包含测试地址 |
| [英文宽窗，正式版检查](acceptance/update-en-about.png) | 1200×780 逻辑像素，浅色。用 UIA 激活底栏版本号，检查结果以可读状态返回 |
| [模拟下载](acceptance/update-fixture-progress.png) | 独立测试构建，通过回环端口分段发送本地程序副本。中文进度条可读到百分比、已收大小和总大小。取消后恢复为可下载，等待超过原下载时间未弹出安装提示 |
| [模拟确认](acceptance/update-fixture-confirm.png) | 英文更新提示可激活下载，校验通过后再确认替换运行中的便携程序，退出码 0，旧副本与新副本的 SHA-256 均符合预期 |

模拟用的 `v0.2.0` 为测试数据。仓库外的独立调试构建仅替换版本响应和下载入口，保留真实窗口、进度、校验及替换流程。没有发布这个版本，也没有把模拟入口打入分发文件。安装向导另用临时等待进程验证 `/WAITPID`，进程结束后显示欢迎页面，未进行安装。此机 UIA 将 NSIS 的「下一步」「取消」报告为 Pane，能读到对应名称和原生 Button 类，不能据此确认讲述人的交互表现。

## Windows 代理端口和工具实窗（2026-12-17）

功能提交 `55a3534`。Windows 11 Pro 26300 x64，使用独立临时数据目录、系统分配的回环端口、默认阻断、两个合成节点和一条测试规则。通过 UI Automation 操作测试进程，用 `PrintWindow` 仅采集本程序。下图是开发构建，发行程序的检查另见[构建记录](TESTING.md)。

| 场景 | 实测结果 |
| --- | --- |
| [中文深色，760×540，端口多选](acceptance/ports-zh-selected.png) | 两个端口独立显示状态、地址、路由和流量。选中两个端口后能打开批量删除并取消，随后能编辑和新建草稿。取消后对比配置文件哈希一致 |
| [反查实际监听进程](acceptance/port-lookup-zh-local.png) | 从行内「查看」跳入工具页。精确本地端口匹配一行，程序名、PID、协议和监听状态可见。已修复结果计数为 1 却显示空表的问题 |
| [中文深色，节点表](acceptance/nodes-zh-narrow.png) | 服务器和出口地址分列，两个表头各有刷新入口。窄窗保留编辑、删除、探测和刷新按钮 |
| [英文浅色，1200×780，批量节点](acceptance/nodes-en-selected.png) | 另一个隔离目录中真实启用 IPv6 回环端口，TCP 连接成功后停用。选中两个合成节点，确认删除后检查配置，两节点已移除，两个端口仍保留 |
| [IPv6 本地识别](acceptance/ip-info-zh-local.png) | 向 IP 输入框写入 `::1` 并查询。界面显示本地识别，无需访问外部服务。另复核地址计算页和 TUN IPv6 开关可见 |
| [窄窗连接详情](acceptance/connection-zh-narrow.png) | 通过临时端口发出目标为 `[::1]:15553` 的 CONNECT 请求，收到 403。选中后在表格下方看到所属测试进程、目标和阻断动作，详情可独立滚动 |

自动检查脚本 `scripts/check-accessibility.ps1` 覆盖全部九个侧栏入口。加 `-CheckPorts` 可在临时目录复验双选、取消、反查测试进程 PID、工具切换入口和地址表头按钮。脚本不会切换真实 Wi-Fi、改系统代理或启动系统级接管。

## 原生 Wayland 托盘与窄窗验收（2026-12-17）

Ubuntu 22.04.5，KDE Plasma X11 宿主内嵌套运行两个 Wayland 合成器：sway 1.7（wlroots）与 kwin_wayland 5.24.7。被测进程 `DISPLAY` 为空、`WAYLAND_DISPLAY` 已设置，sway 树中 `app_id=proxyfiltergui`，均为原生 Wayland 客户端而非 XWayland。托盘宿主为 Waybar 0.9.9（libappindicator）。使用独立 `--data-dir /tmp/pf-linux-test` 与默认配置，不含真实节点或凭据。

| 场景 | 实测结果 |
| --- | --- |
| sway 隐藏→恢复 | 点击自绘关闭按钮隐藏到托盘，窗口销毁、进程驻留；经 StatusNotifier `Activate` 恢复，同一内容实体挂入新窗口，连续两轮通过。恢复前停留在 Rules 页的状态在恢复后仍然是 Rules 页，编辑实体与滚动状态保留 |
| KWin 隐藏→恢复 | 同样两轮通过。托盘菜单「退出」使进程以退出码 0 结束 |
| 托盘宿主检测 | Plasma 5.24 的 watcher 在 Waybar 注册后仍报告 `IsStatusNotifierHostRegistered=false`，已改为直接核对 `org.kde.StatusNotifierHost*` / `org.ayatana.StatusNotifierHost*` 总线名；无宿主时不再错误展示关闭到托盘，宿主出现后同一实例即可用 |
| sway 强制 500×400 | 平铺合成器可无视 `window_min_size` 强制缩小； ultra-compact 模式侧栏收窄为 52px 纯图标（带 tooltip），无水平溢出 |
| 760×540 英文 | 侧栏 `Proxy Engines` 等标签完整显示，不再截断；状态栏内存为真实值（实测约 254 MiB） |
| 九页导航、深浅主题、剪贴板（含中文）、KWin `--scale 1.25` 分数缩放 | 全部通过，无崩溃或字体错位 |

实现要点：xdg-shell 只有 `set_minimized` 没有标准恢复请求，且观察到的托盘宿主不提供 xdg-activation token，因此 Wayland 隐藏时销毁窗口但在全局 `MainWindowState` 中保活应用内容实体，托盘激活时用原实体重建窗口；若宿主提供了 token 则走 `xdg_activation_v1` 激活，否则退化为普通激活请求。X11 与 Windows/macOS 路径不变。

**本轮未覆盖**：实体读屏器语音、多显示器热插拔、GNOME 原生会话；Waybar 点击恢复时 compositor 是否额外聚焦提升取决于宿主是否转发 activation token，窗口本身在两种合成器下均能稳定重现。

## 三端自绘窗口外框（2026-12-18）

窗口外框改为默认由应用自己画，参考 Zed（GPUI）、Chromium、VS Code 和 winit 的做法。实现和各环境的分支见[外观与主题](APPEARANCE_AND_THEME.md#自绘窗口外框品牌图标与桌面动效)：

- **Windows**：透明标题栏，应用画标题行和三个按钮，按钮带 `WindowControlArea`，贴靠布局、拖动、双击最大化仍由系统命中测试处理。
- **macOS**：应用画标题行，系统红绿灯放在行内。
- **Linux**：默认客户端边框；X11 没有合成器或窗口管理器不支持 `_GTK_FRAME_EXTENTS` 时，应用请窗口管理器去掉外框并自己画直角细边和缩放边缘。设置页“使用系统窗口外框”可改回窗口管理器外框，重启后生效。

Ubuntu 24.04 容器，Xvfb 1600×1000，独立临时数据目录、`unshare -n` 隔离网络、假 `nmcli`。每种环境都核对只有一套标题栏和按钮：

| 环境 | 结果 | 截图 |
| --- | --- | --- |
| X11 Xfwm4，开合成器 | gpui 客户端边框，`_GTK_FRAME_EXTENTS` 已设置。最大化/还原、双击标题、拖动、最小化、关闭到托盘（SNI 宿主）均正常 | [整窗](acceptance/linux-002-x11-xfwm4-compositor.png) |
| X11 Xfwm4，关合成器 | 同样走客户端边框，只有应用的标题栏 | 见 PR |
| X11 Openbox，无合成器 | gpui 退回服务端边框后，应用把 `_MOTIF_WM_HINTS` 设为 `0x2,0,0,0,0`，`_NET_FRAME_EXTENTS=0,0,0,0`，Openbox 不再画标题栏。拖动标题移动窗口，右边和左下角拖动缩放，最大化后 1600×1000 并带 `MAXIMIZED_VERT/HORZ`，还原、双击标题、最小化（`Iconic`）、关闭到托盘后 `SIGUSR1` 唤醒都正常，重新打开仍无系统外框 | [整窗](acceptance/linux-002-x11-openbox-no-compositor.png) |
| Wayland GNOME（Mutter 46.2，嵌套） | 应用画标题栏和三个按钮。最大化/还原、双击标题、拖动正常 | [整窗](acceptance/linux-002-wayland-gnome-mutter.png) |
| Wayland Weston 13 | 应用画标题栏和三个按钮，最大化正常 | [整窗](acceptance/linux-002-wayland-weston.png) |
| Wayland Sway（无头） | 应用画标题栏和三个按钮 | 见 PR |
| 设置“使用系统窗口外框” | 仅 Linux 显示，说明重启后生效 | [设置页](acceptance/linux-002-settings-system-frame.png) |
| 打开该设置并重启（Xfwm4） | `_MOTIF_WM_HINTS=0x2,0,0x1,0,0`，窗口管理器画标题栏和三个按钮，应用不再画按钮 | [整窗](acceptance/linux-002-system-frame-after-restart.png) |

xdotool 点击要按下和松开之间留一点间隔，嵌套 Mutter 才会把它当成点击；拖动也要分几步移动。

**本轮未覆盖**：Windows 贴靠布局和标题按钮、macOS 红绿灯位置的真机外观；KDE Plasma Wayland 和 GNOME 原生会话（本轮是嵌套 Mutter）；高 DPI 与多显示器。

## 仍未覆盖

- 讲述人、NVDA、VoiceOver、Orca 的实际语音及盲文操作，所有长表、图形拓扑和编辑流程的全键盘可用性。
- 从真实新版 Release 到平台安装完成的闭环，Windows 提权驱动加载、macOS 实机、Linux 桌面安装器与签名公证。

- 真实键盘与输入法组合输入、高 DPI、多屏拖动、切换系统显示语言后重启。
- 新建/编辑节点与规则、试算、导出与剪贴板等会写数据的操作。
- 远程 GitHub Actions 的 `test`/`build` 两种模式。
