# 安装、开机启动、托盘服务与内存

本页记录四件事：安装包与开机启动、首次引导与系统托盘、Windows 后台服务、以及 Release 实测内存占用。内存数据均为发布版（`opt-level = "s"`、thin LTO、`panic = "abort"`）在本机 Windows 11 Build 26300 上实测结果。

## 内存：实测数据与优化

对照对象 [ProxyBridge](https://github.com/InterceptSuite/ProxyBridge) 的 Windows 端使用原生 C + Win32 控件；本项目桌面端使用 GPU 加速的 GPUI Kit，创建窗口时需初始化 DirectX 设备、字体与纹理图集。为了让后台驻留接近纯内核开销，应用同时支持窗口最小化裁剪、托盘隐藏静默、无头模式（`--headless`）与系统服务（`--service`）：

| 状态 | Working Set（工作集） | Private Commit（私有提交） |
| --- | --- | --- |
| `--headless`（仅内核，无窗口） | 11.50 MB | 2.84 MB |
| GUI 打开并空闲 | 71.48 MB | 97.68 MB |
| `--minimized` 启动后自动裁剪 | 2.14 MB | 105.01 MB |
| 关闭窗口隐藏至托盘（进程存活） | 3.36 MB | 93.16 MB |

同一进程生命周期闭环实测（本机 Release `023F1F2E...` 随机回环端口持续执行 HTTP CONNECT 回显；终版可执行文件 [TESTING](TESTING.md#品牌图标json-多语言与-argus-视觉精修验证2026-12-15) 校验为 `16,759,296` 字节）：

- 关闭前活跃：Working Set `71.48 MB` / Private Commit `97.68 MB`（回显通过）
- 关闭窗口隐藏到托盘（`alive=True`, `visible=False`）：Working Set 降至 `3.36 MB`（驻留期间继续完成回显转发）
- 同数据目录二次启动唤醒已有实例（第二进程返回码 `0` 退出，`visible=True`）：恢复后 Working Set `26.09 MB`（继续完成回显转发）
- 右键托盘“退出”：主进程退出码 `0` 正常关闭，监听端口即时释放

已落地的降占机制：

- **最小化/托盘静默**：窗口处于最小化或隐藏到托盘（`hidden_in_tray`）期间，1 秒 UI 遥测快照刷新与重绘自动跳过（源码见 [ui/mod.rs](../crates/proxyfilter/src/ui/mod.rs) 与 [ui/lifecycle.rs](../crates/proxyfilter/src/ui/lifecycle.rs)），代理转发与核心采样在独立运行时线程不受影响。
- **按需内存裁剪**：开启设置项“后台时释放内存”（`ui_prefs.toml` 的 `trim_memory`，默认开启）后，启动 8 秒、失焦 4 秒、缩到托盘时执行一次，最小化或在托盘期间每 60 秒再执行一次。Windows 做 `HeapCompact`、`HeapOptimizeResources`（把堆缓存的空闲页交还，降低提交大小）和 `K32EmptyWorkingSet`；glibc 做 `malloc_trim`（见 [system/mod.rs](../crates/proxyfilter/src/system/mod.rs) 与 [ui/idle.rs](../crates/proxyfilter/src/ui/idle.rs)）。
- **缩到托盘时释放窗口和显卡设备**（同一开关，Windows、Linux 与 macOS）：三端桌面程序均已将核心/托盘与 GPUI 窗口拆为双进程；开启内存释放且当前没有未保存草稿时，缩到托盘会让 `--ui-client` 干净退出（`HideToTray`），彻底归还 GPUI 窗口与显卡设备内存，仅留 Core + Tray 宿主低占用驻留；若存在未保存草稿或关闭了内存释放，Windows/macOS 改为原地隐藏窗口，Wayland 销毁窗口但保留实体与草稿（由宿主 `Show` 命令重新挂载）。从托盘、Dock 或二次启动打开时由宿主重新拉起 `--ui-client`。三端托盘/菜单栏（以及 Windows 7/8 `web-shell` 托盘）均提供“重启界面”救援项，界面卡死或闪退后可在不断流的情况下直接重建窗口。
  - 2026-12-24 实测（GitHub `windows-latest`，无独立显卡，走 WARP 软件渲染，`quick` 构建，同一台机器先后测改前改后）：托盘驻留时提交大小（Private Bytes）由 46.5–47.5 MiB 降到 16.2–16.4 MiB；重新打开后 42.5–43.8 MiB。带显卡驱动的机器数值会不同，没有测过。
  - 同日 Linux（Ubuntu 24.04，Xvfb，Mesa 软件渲染）：托盘驻留时私有脏页由 83 MiB 降到 25 MiB，RSS 由 196 MiB 降到 123 MiB。
- **系统托盘、壳重启恢复与单实例唤醒**：托盘代码按平台拆分在 [tray/](../crates/proxyfilter/src/tray/mod.rs)（Windows 为 [win.rs](../crates/proxyfilter/src/tray/win.rs)，macOS 为 [mac.rs](../crates/proxyfilter/src/tray/mac.rs)，Linux 为 [linux.rs](../crates/proxyfilter/src/tray/linux.rs)），共享程序化抗锯齿图标渲染。图标底色跟随系统主题（深色任务栏或菜单栏用深色底，浅色用浅色底）；Windows 右键菜单在任务栏或应用任一为深色时也用深色（Windows 10 1903 起）。Windows 在独立 Win32 消息线程创建托盘图标并提供多语言右键菜单（打开、隐藏到托盘、退出），注册 `TaskbarCreated` 消息在 Explorer 重启后自动重添托盘图标；macOS 以 `NSStatusItem` 在菜单栏提供同样的三项菜单；Linux 通过 D-Bus StatusNotifierItem 提供同一菜单，图标按 ARGB32 网络字节序交给 KDE/GNOME 托盘宿主，并订阅 XDG Desktop Portal 的 `org.freedesktop.portal.Settings.SettingChanged`（`color-scheme`、`accent-color`），系统切换深浅色或强调色时托盘图标和界面强调色立即跟随（没有 Portal 时回退到 `GTK_THEME` 与 KDE 的 `kdeglobals`）。三平台均按隔离数据目录哈希标记实例（不泄露路径）：Windows 用窗口标记，macOS 用 `/tmp/<哈希>.sock`，Linux 用抽象 Unix socket（不落盘、无陈旧文件），同目录二次启动唤醒已有实例而非新建监听，第二进程静默退出。解锁窗口和远程控制窗口同样只开一个；已有实例还在启动或正在退出时，第二进程最多等 8 秒再决定。Windows 上以管理员身份运行的实例放行这一条唤醒消息，普通权限的二次启动也能唤起它；Linux 同时转交启动器给的激活令牌。macOS 的 Dock 点击重新打开（`applicationShouldHandleReopen`）同样把隐藏窗口召回前台。设置项“关闭窗口时最小化到托盘”（`close_to_tray`）开启时拦截关闭事件并释放瞬态页面状态：Windows 与 Linux 按上面的说明销毁窗口（关掉内存释放开关时，Windows 只隐藏窗口，X11 最小化并设置 `_NET_WM_STATE_SKIP_TASKBAR`，Wayland 仍销毁窗口），macOS 对红绿灯关闭执行 `orderOut`；进程与代理转发保持运行。窗口位置与尺寸持久化在 `ui_prefs.toml` 的 `window_geometry`，重启后按最佳相交显示器校验并夹取恢复，无效值回落为居中默认 1200×780。

## 分发与维护

[更新与无障碍](UPDATES_AND_ACCESSIBILITY.md)说明三端安装版与便携版的版本发现、校验、安装和回退。安装后可在程序旁找到 [Agent 指南](../agent-readme.md)。首次打开「关于」触发检查，无窗口运行和服务进程不发起更新请求。

## 开机启动与命令行标志

- 设置页“开机自动启动”是一个开关，管两件事：登录前就在后台运行的开机服务，和当前账户登录后以 `--minimized` 启动的托盘程序。开启或关闭服务需要管理员/root 权限（Windows 弹 UAC；Linux/macOS 复制界面给出的 `sudo … --install-boot-service` / `--uninstall-boot-service` 命令）。
- 登录项只写当前用户：Windows 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `ProxyFilterGUI`；Linux 写 `$XDG_CONFIG_HOME/autostart/proxyfilter-gui.desktop`（默认 `~/.config/autostart/`）；macOS 写 `~/Library/LaunchAgents/com.proxyfiltergui.desktop.plist`（标签与 Bundle ID 相同，统一定义在 `installer/unix/identifiers.sh`）。命令均带 `--minimized`。
- 登录时服务已在运行，托盘程序只进托盘、不开窗口、不再开监听；点“打开”进客户端窗口（启停监听、切换引擎和档案、开关自启、在浏览器里打开完整界面）。退出托盘后服务继续运行。服务没起来时，登录启动的程序照常自己运行代理。
- 在程序窗口里开启时，代理仍由该窗口运行，服务原地等待数据目录，退出程序后接管。
- 设置页、首次引导、客户端窗口、网页控制台和 `autostart` 命令走同一个开关。配置加密时服务无法无人值守启动，只写登录项。安装包不带开机启动组件。
- 网页控制台默认关闭。开启后所有网址都要带安全入口（首次开启时随机生成 16 位，可在设置或 `proxyfilter web entry` 里改），不带正确入口的请求没有任何响应。其他设备用你设置的密码登录（`web.json` 里只存 Argon2id 哈希）；访问口令、复制的登录链接只在本机有效，程序自己打开浏览器时用两分钟内有效、只能用一次的票据，命令行里不留下可复用的秘密。在程序窗口里点“在浏览器打开”就用这种链接直接进入，不用输密码；打开开关只启动控制台，不弹出浏览器。忘记密码：在本机的设置里直接设新的，或运行 `proxyfilter web password`。
- “本机”指这台电脑上直接打开网页的浏览器。别的设备经本机的代理端口、其他代理软件或反向代理连过来，和远程设备一样对待：要输密码，看不到访问口令。例外是由程序打开的浏览器：票据证明它就在这台电脑上，即使它经本机的代理软件上网，也直接登录并保留本机的权限。本机最多 32 个连接，其他设备合计 48 个、每台 24 个，互不占用。端口被占用或地址还没就绪时每 3 秒再试，不用重新开关。
- 网页控制台的访问口令保存在数据目录。当程序的权限高于能写这个目录的账户时（开机服务读用户的数据目录，或 `sudo` 运行用户的配置），浏览器里只能查看状态、改分流配置和档案、启停监听；运行或修改自启动脚本、安装与更新、开机自启和服务操作、浏览本机文件、Wi-Fi 一律拒绝（`PF1113`），请在程序窗口里做。
- 开机服务用的是系统账户（`SYSTEM` 或 `root`），碰不到 Windows 和 Linux 登录用户自己的系统代理：在服务的网页控制台里开启系统代理会返回 `PF4016`，断电等情况留下的系统代理由用户登录后还原。macOS 的系统代理是整台电脑共用的，不受影响。
- 在客户端窗口关闭后台程序后，服务要到下次开机才会再启动（三个系统一致）；异常退出仍会自动重启。
- 仅当使用自定义数据目录时附带 `--data-dir`；写入被策略拒绝时开关自动恢复并记录 `PF5301`。
- 支持的命令行入口包括 `--minimized`、`--headless`、`--run-for <secs>`、`--service`（不可与 `--run-for` 同时使用，冲突返回 `PF1108`）与 `--ipc-status`（只读查询当前数据目录控制通道并输出单行 JSON，不打开锁或配置文件，不可与其他运行模式组合）。

## 首次运行引导

首次启动（`ui_prefs.toml` 未写入 `onboarded = "yes"`）在主窗口之上展示毛玻璃模态引导窗（[welcome.rs](../crates/proxyfilter/src/ui/welcome.rs)），统一使用共享设置控件选择：

- 展示 40 px 品牌图标与共享下拉语言选择器（跟随系统 / 简体中文 / 繁體中文 / 日本語 / English 及外部 JSON 语言包）
- 主题模式（跟随系统 / 浅色主题 / 深色主题）
- 窗口材质（自动 / Mica / Acrylic / 纯色）
- 开机自启动（`--minimized`）与关闭窗口时最小化到托盘
- 展示当前监听地址（含 IPv4 / IPv6 `[::1]` 支持），点击“开始使用”后持久化 `onboarded = "yes"`；设置页可随时重新唤起向导。

## Windows 后台服务（SCM）

[service.rs](../crates/proxyfilter/src/service.rs) 实现了标准 Windows Service Control Manager（服务名 `ProxyFilterService`）：

- 通过 `--service --data-dir "..."` 启动 `UnifiedCore::boot_process_with_passphrase`，响应 `SERVICE_CONTROL_STOP` / `SERVICE_CONTROL_SHUTDOWN` 优雅停机；安装阶段同时通过 `ChangeServiceConfig2W` 配置 `SERVICE_CONFIG_FAILURE_ACTIONS`（意外终止或被结束时按 `1s -> 5s -> 15s` 梯次自动重启恢复，24 小时重置计数器）与服务描述。若数据目录已启用静态加密，服务进程与无窗口进程均通过环境变量 `PROXYFILTER_PASSPHRASE_FILE` 读取口令文件（绝不通过命令行传口令）；`--service` 在未提供该环境变量时先连上服务控制管理器，再以服务专属退出码 `1048`（`PF1048`）报告停止，而不是让 Windows 显示通用的 1053 超时；`--headless` 在交互 TTY 下可隐藏回显提示输入，非交互下以 `PF1040` 退出。
- 设置页“后台服务”卡片（[settings/service.rs](../crates/proxyfilter/src/ui/views/settings/service.rs)）实时查询并展示服务状态（未安装 / 已停止 / 运行中 / 状态切换中 / 状态未知）和当前会话权限（管理员 / 标准用户）。
- **安装前的路径与加密检查**：程序文件、所在文件夹和数据目录若是重解析点（符号链接、联接点），拒绝安装并提示 `PF5307`，以免 `LocalSystem` 服务被换掉的链接指向别处；普通的按用户安装目录（程序在 `%LOCALAPPDATA%\Programs`、数据在 `%LOCALAPPDATA%\ProxyFilterGUI`）可以直接安装。数据目录启用静态加密时拒绝安装并提示 `PF1048`。
- 严格遵守操作系统访问控制：**绝不自动提权或绕过 UAC**。标准用户可正常查看服务状态，执行安装/启动/停止/卸载且权限不足时安全提示 `PF5303`；若需安装控制服务，由用户主动以管理员身份运行后在设置页一键操作。
- **控制通道与远程控制模式**：`--headless` 与 `--service` 默认监听每数据目录隔离的本地控制通道，传输层在 [proxyfilter-engine/src/ipc](../crates/proxyfilter-engine/src/ipc.rs)，协议定义在 [proxyfilter-core/src/ipc.rs](../crates/proxyfilter-core/src/ipc.rs)，核心映射与客户端在 [proxyfilter/src/ipc.rs](../crates/proxyfilter/src/ipc.rs)。
  - Windows 使用命名管道 `\\.\pipe\ProxyFilterGUI-<数据目录哈希>`，保护型 DACL 仅授权 `SYSTEM`、`Administrators` 与当前进程所有者，开启 `PIPE_REJECT_REMOTE_CLIENTS`，首实例带 `FILE_FLAG_FIRST_PIPE_INSTANCE` 防止抢注。
  - Unix（Linux / macOS / BSD）使用 `<数据目录>/proxyfilter.sock`（路径超过 100 字节时回退至 `$XDG_RUNTIME_DIR/proxyfilter-<哈希>.sock`），权限 `0600`，校验父目录归本用户且不对组/其他用户开放写权限，启动前仅清理本用户留下的陈旧 socket，双端校验对端 UID（Linux `SO_PEERCRED`，macOS/BSD `getpeereid`）。
  - 报文为 4 字节大端长度前缀加带 `"v": 1` 的 JSON（请求上限 16 KiB，响应上限 4 MiB），闭合命令集覆盖 `ping`、`version`、`status`、启停/重启监听、重载配置、切换引擎/方案、方案列表、日志尾部、连接快照、规则命中计数与关闭；不接受任意命令或路径，状态响应不含凭据、节点地址或配置正文，错误码为 `PF52xx`（`--ipc-status` 按码族返回退出码 3–7）。
  - 数据目录锁已被开启控制通道的后台实例占用时，再次启动桌面端会自动进入远程控制窗口（[ui/remote.rs](../crates/proxyfilter/src/ui/remote.rs)）；控制通道不可达且没有窗口可唤醒时，显示 `PF1001`（已有实例在运行）启动错误页；数据目录本身无法写入则是 `PF1024`。
  - **限制**：真实 Session 0 系统服务与交互式桌面会话之间的跨会话联调尚未实测。因保护型 DACL 故意不包含 `Everyone` / `Authenticated Users` / `Interactive`，非管理员（未提权）交互会话无法连接 `LocalSystem` 服务的管道（会返回 `PF5205`）。

## 安装包（NSIS）

[`installer/ProxyFilterGUI.nsi`](../installer/ProxyFilterGUI.nsi) 是按用户级别安装的 NSIS 3 脚本（`RequestExecutionLevel user`，不索要管理员权限）：

- 默认安装路径 `%LOCALAPPDATA%\Programs\ProxyFilterGUI`，声明 `Unicode true` 与 `ManifestDPIAware true`。
- 提供程序本体、自定义程序图标（`icon.ico`）、开始菜单快捷方式、桌面快捷方式组件（开机启动在程序的设置里开），内置 14 种语言的向导页，首次安装可选择。
- 安装/卸载时若本机安装的程序正在运行，先询问（静默运行直接继续），再让它自己退出并还原系统代理等设置，仍不退出才结束进程；以管理员身份运行的实例会请求一次管理员权限（静默运行不弹 UAC，改为中止）。其他目录里的便携副本不受影响，静默升级后会以最小化方式重新启动；装有开机服务时，卸载程序会请求管理员权限先移除服务和受保护目录里的副本，未允许则中止卸载；默认卸载保留 `%LOCALAPPDATA%\ProxyFilterGUI` 配置与诊断日志（交互卸载仅在用户明确选择“是”时删除，静默卸载永不删除用户数据）。
- 在仓库根目录运行 `powershell -File installer\build.ps1 -Arch <x64|arm64>`（默认 `x64`），需要 NSIS 3。每个架构产出 `ProxyFilterGUI-<版本>-windows-<架构>-setup.exe` 安装版、`-portable.zip` 便携包和 `-portable.exe` 原始更新文件；只构建便携版可加 `-PortableOnly`。ARM64 在 Windows ARM64 本机或装有 MSVC ARM64 工具的 x64 机器上用 `aarch64-pc-windows-msvc` 构建，脚本核对 PE 机器类型。WinDivert 没有 ARM64 版本，ARM64 只把 Wintun 放在 `drivers\arm64`；x64 照旧把校验过的驱动嵌入程序。本地用 `build.ps1` 得到的安装包只含一个架构。发布用的 `ProxyFilterGUI-<版本>-windows-setup.exe` 由 `bash installer/build-setup.sh --packages <四个便携 ZIP 所在目录>` 合成：按系统装图形版（x64、ARM64，需 Windows 10 1803）或网页界面版（Windows 7/8/8.1 及更早的 Windows 10）。四个便携 ZIP 只是中间产物，不单独发布。手动工作流的 `build` 模式会依次完成这些步骤。
- 便携版和安装版共用 `%LOCALAPPDATA%\ProxyFilterGUI` 数据目录，不在程序旁边写配置；需要随身携带数据时用 `--data-dir` 指定目录。
