# R12 / R13 实窗验收记录（2026-12-13）

本页记录 Release 构建的窗口逐页验收，用来补上[本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md)中此前标注“未执行”的实窗一项。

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

## 仍未覆盖

- 讲述人、NVDA、VoiceOver、Orca 的实际语音及盲文操作，所有长表、图形拓扑和编辑流程的全键盘可用性。
- 从真实新版 Release 到平台安装完成的闭环，Windows 提权驱动加载、macOS 实机、Linux 桌面安装器与签名公证。

- 真实键盘与输入法组合输入、高 DPI、多屏拖动、切换系统显示语言后重启。
- 新建/编辑节点与规则、试算、导出与剪贴板等会写数据的操作。
- 远程 GitHub Actions 的 `test`/`build` 两种模式。
