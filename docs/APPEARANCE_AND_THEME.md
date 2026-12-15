# 外观、主题与 Windows 11 磨砂窗口

[文档索引](INDEX.md) · [界面与组件复用](UI_DESIGN_SYSTEM.md) · [界面风格研究](STYLE_STUDY_AND_REMAINING_WORK.md) · [验证方法](TESTING.md)

## 磨砂模糊材质与系统探测

[外观模块](../crates/proxyfilter/src/ui/appearance.rs)与[调色板](../crates/proxyfilter/src/ui/palette.rs)共同实现原生 Windows 11/10 自适应磨砂玻璃材质（支持 **Auto / Mica / Mica Alt / Acrylic / Solid**，持久化于 `ui_prefs.toml` 的 `backdrop`）：

- **版本探测与安全回退**：通过 `RtlGetVersion` 获取真实系统内部版本号。仅当 Build `>= 22621`（Windows 11 22H2+）时请求 `DWMWA_SYSTEMBACKDROP_TYPE`（`DWMSBT_MAINWINDOW = 2` 云母、`DWMSBT_TABBEDWINDOW = 4` 深色云母、`DWMSBT_TRANSIENTWINDOW = 3` 亚克力、`DWMSBT_NONE = 1` 纯色）；Build `>= 17763`（Windows 10 1809+）保留亚克力模糊选项；更低版本或 `Auto` 不支持时回落到 `Solid`，避免透明交换链出现未填充黑块。
- **根表面透明插件**：启动前通过 `Root::register_plugin` 注册 `ProductSurface`，在启用系统材质时把 GPUI `Root` 背景设为 `transparent_black()`，并统一注入字体栈、等宽数字（`tnum`）、1.4 倍行高和动态 `rem_size` 界面缩放。
- **分层玻璃表面**：启用磨砂材质时，深色侧栏与卡片使用低透明白色叠加（卡片 `rgba(255,255,255,0.042)`、悬停 `0.055`、选中 `0.125`），浅色侧栏与卡片使用半透白色磨砂（卡片 `0.72`、抬起 `0.88`）；当选择 **Acrylic** 时，窗口画布额外叠加 WinUI 风格亮度遮罩（浅色 `rgba(248,249,252,0.86)`、深色 `rgba(18,20,26,0.36)`）并微调浅色细节字 `#3e4250`，保证即使在深色窗口或多彩壁纸之上，浅色模式标题栏、底栏与禁用按钮依然保持清晰对比度。

## 无边框玻璃标题栏、品牌图标与桌面动效

- **品牌视觉与原生 Windows 图标**：
  - [logo.svg](../crates/proxyfilter/resources/logo.svg)、多分辨率 [icon.ico](../crates/proxyfilter/resources/icons/icon.ico)（`16–48` 32bpp DIB + `64/256` PNG 混合图标）与高清 [logo-128.png](../crates/proxyfilter/resources/icons/logo-128.png) 构成统一路由分叉标识。
  - [build.rs](../crates/proxyfilter/build.rs) 发现 Windows SDK `rc.exe` 并将图标资源与 `VERSIONINFO` 嵌入 Windows EXE；窗口创建时通过 `apply_window_icon`（`WM_SETICON`）绑定大小标题/任务栏图标；[tray.rs](../crates/proxyfilter/src/tray.rs) 以 3× 超采样渲染 DPI 自适应抗锯齿多状态托盘图标（运行中/空闲/降级状态角点）。
  - [assets.rs](../crates/proxyfilter/src/ui/assets.rs) 为桌面端统一嵌入 `1.8 px` 精细描边的 Lucide 图标集。
- **无边框集成标题栏与底栏**（[shell/titlebar.rs](../crates/proxyfilter/src/ui/shell/titlebar.rs)、[shell/statusbar.rs](../crates/proxyfilter/src/ui/shell/statusbar.rs)）：基于 `TitleBar::window_options()` 构建 38 px 玻璃标题栏（含 20 px 全彩品牌图标、居中监听状态与实时速率胶囊、置顶 Pin 及 `44×34` 原生窗口控制区），底部配备 26 px 遥测与语言状态栏。
- **原生 DWM 属性**：通过 `DwmSetWindowAttribute` 同步 `DWMWA_USE_IMMERSIVE_DARK_MODE` 与 `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`。
- **界面动效与开关**：
  - 侧栏 `3×16 px` 强调色指示条通过 `on_prepaint` 追踪坐标并使用 Fluent 位移曲线（`167 ms`、`cubic_bezier(0.33, 0, 0.1, 1)`）平滑滑动；
  - 页面切换带方向感应 `EffectTransition` 滑动+淡入（`185 ms`、`cubic_bezier(0.1, 0.9, 0.2, 1)`）；
  - 首次引导弹窗入场 `EffectTransition` 上滑淡入（`210 ms`）；
  - 主题三态（`Auto / Light / Dark`）点击位置触发 `300 ms` `t³` 加速扩散涟漪（[shell.rs](../crates/proxyfilter/src/ui/shell.rs)）；
  - 可在设置页切换“页面与控件动画”（`animations`），且自动尊重系统 `reduce_motion` 辅助功能开关。
- **界面缩放**：设置页支持 `85% / 100% / 115% / 125%` 四档密度缩放（持久化于 `ui_scale`），通过根 `rem_size` 实时驱动全界面比例调整。

## 系统强调色（WinRT UISettings）

[强调色模块](../crates/proxyfilter/src/ui/accent.rs)优先通过 `windows::UI::ViewManagement::UISettings::GetColorValue` 读取系统强调色调色板：

- 深色模式读取 `AccentLight2`，浅色模式读取 `AccentDark1`（均可在不可用时退回 `Accent` -> `GetSysColor(COLOR_HIGHLIGHT)` -> 固定蓝 `#0067c0` / `#4cc2ff`）。
- 任何强调色都必须经过对比度校验（文字与填充 `≥ 4.5:1`，填充与卡片底色 `≥ 3:1`），不达标则按亮度阶梯微调，所有逻辑均有单元测试覆盖。

## 字体栈

[字体模块](../crates/proxyfilter/src/ui/typography.rs)为正文使用 `Segoe UI Variable Text`（回退 `Segoe UI`）、为大号数字 KPI 与页面标题提供 `Segoe UI Variable Display`（见 [components.rs](../crates/proxyfilter/src/ui/components.rs) 与 [shell.rs](../crates/proxyfilter/src/ui/shell.rs)），中文统一回退 `Microsoft YaHei UI`，默认启用 `tnum` 防止实时速率抖动。

## 验证情况与未覆盖范围

- **已在本机实机（Windows 11 Build 26300）验证**：通过 DWM 桌面屏幕合成截图（`CopyFromScreen`）覆盖 **Dark Acrylic**、**Dark Mica**、**Light Acrylic**、**Light Mica** 下的全 9 页、总览 4 卡 `Sparkline` 曲线、26 px 底栏、品牌 PNG 图标、设置页与首次引导弹窗，所有页面字体对比度、控件统一性、标题栏按钮与滚动条表现正常。
- **未覆盖 / 后续范围**：Windows 10（Build < 22621）实体机回退效果、系统高对比度主题、多显示器跨屏高 DPI 缩放，以及中文输入法候选框定位。
