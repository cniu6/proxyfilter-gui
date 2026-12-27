# 外观、主题与 Windows 11 磨砂窗口

[文档索引](INDEX.md) · [界面与组件复用](UI_DESIGN_SYSTEM.md) · [界面风格研究](archive/STYLE_STUDY_AND_REMAINING_WORK.md) · [验证方法](TESTING.md)

## 磨砂模糊材质与系统探测

[外观模块](../crates/proxyfilter/src/ui/appearance.rs)与[调色板](../crates/proxyfilter/src/ui/palette.rs)共同实现原生 Windows 11/10 自适应磨砂玻璃材质（支持 **Auto / Mica / Mica Alt / Acrylic / Solid**，持久化于 `ui_prefs.toml` 的 `backdrop`）：

- **版本探测与安全回退**：通过 `RtlGetVersion` 获取真实系统内部版本号。仅当 Build `>= 22621`（Windows 11 22H2+）时请求 `DWMWA_SYSTEMBACKDROP_TYPE`（`DWMSBT_MAINWINDOW = 2` 云母、`DWMSBT_TABBEDWINDOW = 4` 深色云母、`DWMSBT_TRANSIENTWINDOW = 3` 亚克力、`DWMSBT_NONE = 1` 纯色）；Build `17763..22000`（Windows 10 1809–22H2）及 `>= 22621` 保留亚克力模糊选项，**显式排除 Build `22000`（Windows 11 21H2，透明交换链会未填充）**；更低版本或 `Auto` 不支持时回落到 `Solid`。
- **切换材质只改一处**：Windows 11 22H2+ 上，云母、深色云母、亚克力之间切换只写一次 `DWMWA_SYSTEMBACKDROP_TYPE`；只有在纯色与半透明之间切换时才通知 GPUI 改清屏颜色。亚克力不再交给 GPUI 的 `Blurred`，因为它会启用 Windows 10 的旧模糊接口，与系统材质叠加后出现黑闪。Windows 10 与 macOS 仍用 `Blurred`。
- **三端运行环境自适应低开销模式**（[render_env.rs](../crates/proxyfilter/src/ui/render_env.rs)）：正常本地 GPU 桌面保持全部材质、渐变与动效；仅在受限环境下自动把 `Auto` 解析为 `Solid`、将 `window_base` 改为纯色（省掉 135° 渐变并改善 RDP/VNC 帧压缩）、关闭主题切换全屏截帧扩散（`BitBlt`）与 `update_glow` 四层模糊阴影、暂停 Toast 动画，并把无焦点后台 UI 遥测重绘从 1 Hz 降为 0.25 Hz（后台核心采样不停，获焦立即刷新）：
  - **Windows**：检测到 RDP（`SM_REMOTESESSION` / `SESSIONNAME=RDP-*`）、基础/软件显卡（`Microsoft Basic Display/Render`、`Remote Display`、`Hyper-V Video`）、或系统关闭“透明效果”（`UISettings::AdvancedEffectsEnabled == false`）；系统“动画效果”关闭（`UISettings::AnimationsEnabled` / `SPI_GETCLIENTAREAANIMATION`）时联动关闭非必要动效。
  - **Linux**：无 `/dev/dri/renderD*` 渲染节点、软件渲染环境变量（`LIBGL_ALWAYS_SOFTWARE=1`、`MESA_LOADER_DRIVER_OVERRIDE` / `GALLIUM_DRIVER` 为 `llvmpipe`/`softpipe`/`swrast`/`lavapipe`）、SSH X11 转发（`SSH_CONNECTION`/`SSH_CLIENT`），或 X11 无 `_NET_WM_CM_S*` 合成器；另在 `main.rs` 检查若 `DISPLAY` 与 `WAYLAND_DISPLAY` 均未设置则直接提示改用 `--headless`。
  - **macOS**：读取 `NSWorkspace.accessibilityDisplayShouldReduceTransparency`（同时让 `Acrylic` 回退 `Solid`）与 `accessibilityDisplayShouldReduceMotion`，以及 SSH 会话环境变量。
  - **手动覆盖**：环境变量 `PROXYFILTER_LOW_OVERHEAD=1` 可强制开启低开销模式，`=0` 可强制恢复完整特效。
- **DirectX 11 / DXGI 初始化失败兜底**（[d3d_guard.rs](../crates/proxyfilter/src/ui/d3d_guard.rs)）：GPUI 的 Windows 平台层在图形设备初始化失败时会直接 `panic!`（`failed to initialize graphics`），且 Release GUI 启用了 `windows_subsystem = "windows"` 无控制台输出。桌面端三个入口（主窗口、解锁窗、远程控制窗）现已包裹 `run_with_graphics_guard`，捕获 DirectX/DXGI 初始化 panic 或 `open_window()` 返回的 `PF1107` 后弹出单次原生 Win32 `MessageBoxW`（四语 `cli::graphics_error_*`），提示无 GPU VPS / 受限 RDP 改用 `--headless` 或 `--service` 并返回 `PF1107`；无关 panic 继续原样传播。
- **根表面透明插件**：启动前通过 `Root::register_plugin` 注册 `ProductSurface`，在启用系统材质时把 GPUI `Root` 背景设为 `transparent_black()`，并统一注入字体栈、等宽数字（`tnum`）和 1.4 倍行高，并把 `rem_size` 固定为 16 px。
- **分层玻璃表面**：启用磨砂材质时，深色侧栏与卡片使用低透明白色叠加（卡片 `rgba(255,255,255,0.042)`、悬停 `0.055`、选中 `0.125`），浅色侧栏与卡片使用半透白色磨砂（卡片 `0.72`、抬起 `0.88`）；当选择 **Acrylic** 时，窗口画布额外叠加 WinUI 风格亮度遮罩（浅色 `rgba(248,249,252,0.86)`、深色 `rgba(18,20,26,0.36)`）并微调浅色细节字 `#3e4250`，保证即使在深色窗口或多彩壁纸之上，浅色模式标题栏、底栏与禁用按钮依然保持清晰对比度。

## 云母配色与内容层

窗口按 Windows 11 云母应用的层次分两层，深浅两套主题一致：

- **云母底**：标题栏、侧栏和状态栏不再各自铺底色，也不画分隔线，直接坐在窗口底层上。Windows 11 开启云母时这一层是系统云母（透明根表面）；选亚克力时是亮度遮罩；纯色回退（Windows 10 纯色、Linux）是一整块中性色，和 WinUI 的 `SolidBackgroundFillColorBase` 一致：深色 `#202020`，浅色 `#F3F3F3`，写在 [theme_tokens.rs](../crates/proxyfilter/src/ui/theme_tokens.rs) 的 `canvas`、`sidebar` 与 `base_end`。
- **内容层**：默认用侧栏，页面放在 [`palette::content_layer`](../crates/proxyfilter/src/ui/palette.rs) 这一层上，比云母底亮一级，上、左、下三边 1 px 细线，靠侧栏一侧上下圆角 8，对应 WinUI 的 `LayerFillColorDefault`。真云母下用 `glass.*.layer`（深色 `rgba(58,58,58,0.30)`、浅色 `rgba(255,255,255,0.50)`），纯色回退与窗口底同色，只靠边线区分。在设置里把导航放到顶部后，页面直接放在窗口底上。
- **卡片与控件**：卡片（`panel`）再亮一级，深色 `#2a2a2b`、浅色 `#fbfbfb`；分段控件凹槽 `track`、选中块 `checked` 和悬停色同样是中性色。侧栏选中项改为中性浅底加正文颜色，和 Windows 设置的导航一致，蓝色只留给左侧指示条。
- 对比度测试同时检查云母底两端、内容层、卡片和抬起面上的正文、细节字、强调色和状态色，下限仍是 4.5∶1。深色错误色因此从 `#ff6a5c` 调成 `#ff7062`。

## 自绘窗口外框、品牌图标与桌面动效

- **品牌视觉与原生 Windows 图标**：
  - [logo.svg](../crates/proxyfilter/resources/logo.svg)、多分辨率 [icon.ico](../crates/proxyfilter/resources/icons/icon.ico)（`16–48` 32bpp DIB + `64/256` PNG 混合图标）与高清 [logo-128.png](../crates/proxyfilter/resources/icons/logo-128.png) 构成统一路由分叉标识。
  - [build.rs](../crates/proxyfilter/build.rs) 发现 Windows SDK `rc.exe` 并将图标资源与 `VERSIONINFO` 嵌入 Windows EXE；窗口创建时通过 `apply_window_icon`（`WM_SETICON`）绑定大小标题/任务栏图标；[tray/](../crates/proxyfilter/src/tray/mod.rs) 以 3× 超采样渲染 DPI 自适应抗锯齿多状态托盘图标（运行中/空闲/降级状态角点），Windows 转成 BGRA HICON，macOS 编码为 PNG 交给 18 pt 菜单栏 `NSImage`，Linux 转成 ARGB32 网络字节序交给 StatusNotifier。Linux 窗口还设置 `app_id` 与 PNG 窗口图标。
  - [assets.rs](../crates/proxyfilter/src/ui/assets.rs) 为桌面端统一嵌入 `1.8 px` 精细描边的 Lucide 图标集。
- **窗口外框默认由应用自己画**（[shell/frame.rs](../crates/proxyfilter/src/ui/shell/frame.rs)、[main.rs](../crates/proxyfilter/src/main.rs) 的 `main_window_options`）：三端都和 Zed 等 GPUI 应用一样，由应用画标题栏、拖动区和最小化/最大化/关闭三个按钮。`frame::Chrome` 把三种情况分开：
  - **Windows**（`Chrome::Client`）：透明标题栏，应用画整行标题和三个按钮。每个按钮带 `WindowControlArea`，系统命中测试照常工作：悬停最大化弹出贴靠布局（Snap Layouts）、拖动、双击最大化、系统菜单，边缘缩放由 DWM 负责。
  - **macOS**（`Chrome::Overlay`）：应用画标题行，系统红绿灯放在行内（`traffic_light_position` 13,17，小窗 9,11）。AppKit 不给自定义按钮命中测试的接口，红绿灯又承担全屏、平铺和窗口菜单，所以保留。gpui 在 macOS 声明 `app_owns_titlebar_drag`，空白处负责 `start_window_move`，双击走 `titlebar_double_click()`；左侧留 `TRAFFIC_LIGHT_INSET` 76 px。
  - **Linux**（默认 `Chrome::Client`）：请求客户端边框（`WindowDecorations::Client`），Root 的 `window_border` 画阴影和缩放边缘，应用的三个按钮负责最小化、最大化/还原、关闭，标题行负责拖动、双击最大化和右键窗口菜单。几种环境的做法：
    - X11 有合成器且窗口管理器支持 `_GTK_FRAME_EXTENTS`（Xfwm4、Mutter、KWin 等）：gpui 直接走客户端边框。
    - X11 没有合成器，或窗口管理器不支持 `_GTK_FRAME_EXTENTS`（如 Openbox）：gpui 会退回服务端边框。此时 `claim_x11_frame` 在窗口打开后把 `_MOTIF_WM_HINTS`（类型 `_MOTIF_WM_HINTS`）设成 `2,0,0,0,0` 请窗口管理器去掉外框，并重新映射一次让它重读；`square_frame` 画一圈 1 px 直角细边和 5 px 缩放边缘（角上 12 px），缩放走 `_NET_WM_MOVERESIZE`。Chromium、VS Code、winit 的 `with_decorations(false)` 都是这个做法。
    - Wayland：GNOME（Mutter）、Weston 不提供服务端边框，始终由应用画；KWin、Sway 等支持 `xdg-decoration` 的合成器会接受应用要求的客户端边框。合成器坚持服务端边框时跟随合成器，不会出现两套按钮。
    - 设置页“使用系统窗口外框”（仅 Linux，`UiPrefs::system_frame`，默认关闭）：打开后请求服务端边框（`Chrome::System`），由窗口管理器画标题栏和三个按钮，应用不再画按钮。和 Zed 的 `window_decorations` 设置一样，重启程序后生效，因为 Xfwm4 等窗口管理器不会给已经打开的窗口加上或去掉外框。
- **应用条与底栏**（[shell/titlebar.rs](../crates/proxyfilter/src/ui/shell/titlebar.rs)、[shell/statusbar.rs](../crates/proxyfilter/src/ui/shell/statusbar.rs)）：应用条就是标题行，48 高，左侧是品牌图标和名称（macOS 是系统红绿灯），居中是当前页的搜索框，右侧是置顶按钮。底部是 30 高的状态栏，见[桌面设计](UI_DESIGN_SYSTEM.md#窗口布局和两套主题)。
- **原生 DWM 属性**：通过 `DwmSetWindowAttribute` 在 Build `>= 18985` 同步 `DWMWA_USE_IMMERSIVE_DARK_MODE`，仅在 Build `>= 22000`（Windows 11+）设置 `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`。
- **界面动效与开关**：
  - 侧栏的 `3×16 px` 指示条和顶部标签下的 `16×3 px` 短横线通过 `on_prepaint` 追踪坐标并使用 Fluent 位移曲线（`250 ms`、`cubic_bezier(0.33, 0, 0.1, 1)`）平滑滑动；
  - 页面切换带方向感应 `EffectTransition` 滑动+淡入（`250 ms`、`cubic_bezier(0.1, 0.9, 0.2, 1)`）；
  - 首次引导弹窗入场 `EffectTransition` 上滑淡入（`210 ms`）；
  - 主题三态（`Auto / Light / Dark`）点击位置触发 `300 ms` `t³` 加速扩散涟漪（[shell.rs](../crates/proxyfilter/src/ui/shell.rs)）；
  - 可在设置页切换“页面与控件动画”（`animations`），且自动尊重系统 `reduce_motion` 辅助功能开关。
- **界面缩放**：设置页滑动条，10% 到 200%，每档 10%（持久化于 `ui_scale`），松开滑块后生效；Ctrl+0（macOS 为 ⌘0）恢复 100%。`ui::zoom` 包装系统平台：窗口上报“系统缩放 × 界面缩放”和缩小后的视口，指针、滚动、输入法光标等坐标同样换算，文字、表格、菜单和弹窗一起缩放；窗口在屏幕上的位置和大小不变。旧版的 85/115/125 归到最近一档。限制：非 100% 时，靠系统反查光标位置的输入法候选框（macOS、Linux，以及 Windows 开始输入的第一下）位置会偏；Linux 上组件库按屏幕尺寸计算的个别菜单、窗口缩放边缘也会偏。升级 GPUI 时须核对 `ui/zoom` 的转发清单。

## 主题色

主按钮、开关、链接和选中指示用同一个主题色，在首次启动页和设置页里选（`ui_prefs.toml` 的 `accent`）：**蓝色（默认）/ 紫色 / 粉色 / 橙色 / 绿色 / 跟随系统**。没有这个键的旧设置按蓝色处理。

- 蓝色用主题自己的主色（浅色 `#0067c0`，深色 `#4cc2ff`）。其余预设色在[强调色模块](../crates/proxyfilter/src/ui/accent.rs)里，深浅各一个值。
- 跟随系统时，Windows 通过 `windows::UI::ViewManagement::UISettings::GetColorValue` 读取：深色模式 `AccentLight2`，浅色模式 `AccentDark1`（不可用时退回 `Accent` -> `GetSysColor(COLOR_HIGHLIGHT)` -> 蓝色）。macOS、Linux 读桌面的强调色。系统强调色是灰色时，界面也会是灰色。
- 网页控制台和桌面窗口读同一个设置；跟随系统时显示运行程序那台电脑的强调色。
- 任何主题色都经过对比度校验（文字与填充 `≥ 4.5:1`，填充与卡片底色 `≥ 3:1`），不达标则按亮度阶梯微调，逻辑和预设色都有单元测试。

## 字体栈

[字体模块](../crates/proxyfilter/src/ui/typography.rs)为正文使用 `Segoe UI Variable Text`（回退 `Segoe UI`）、为大号数字 KPI 与页面标题提供 `Segoe UI Variable Display`（见 [components.rs](../crates/proxyfilter/src/ui/components.rs) 与 [shell.rs](../crates/proxyfilter/src/ui/shell.rs)），中文统一回退 `Microsoft YaHei UI`，默认启用 `tnum` 防止实时速率抖动。

## 验证情况与未覆盖范围

- **已在本机实机（Windows 11 Build 26300）验证**：通过 DWM 桌面屏幕合成截图（`CopyFromScreen`）覆盖 **Dark Acrylic**、**Dark Mica**、**Light Acrylic**、**Light Mica** 下的全 9 页、总览 4 卡 `Sparkline` 曲线、26 px 底栏、品牌 PNG 图标、设置页与首次引导弹窗，所有页面字体对比度、控件统一性、标题栏按钮与滚动条表现正常。
- **未覆盖 / 后续范围**：真实无 GPU Windows VPS + RDP 会话开窗/断线重连压测、Windows 10（Build < 22621）与 Windows 11 21H2（22000）实体机回退效果、Linux 无 `/dev/dri` VPS 与 macOS 减弱透明度/减弱动态效果真机复验、系统高对比度主题、多显示器跨屏高 DPI 缩放，以及中文输入法候选框定位。
