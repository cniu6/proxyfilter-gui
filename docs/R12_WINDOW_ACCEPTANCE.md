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
>>>>>>> origin/linux-tray-adaptation

## 仍未覆盖

- 真实键盘与输入法组合输入、高 DPI、多屏拖动、切换系统显示语言后重启。
- 新建/编辑节点与规则、试算、导出与剪贴板等会写数据的操作。
- 远程 GitHub Actions 的 `test`/`build` 两种模式。
