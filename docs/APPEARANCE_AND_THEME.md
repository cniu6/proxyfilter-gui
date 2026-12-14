# 外观、主题与原生窗口

[文档索引](INDEX.md) · [界面与组件复用](UI_DESIGN_SYSTEM.md) · [验证方法](TESTING.md)

## 三态主题

侧栏底部的开关是 `Auto`（默认）/ `Light` / `Dark` 三段控件，由 GPUI Kit 的 `ToggleGroup`（`segmented`）绘制，与页面上其他分段选择共用同一套高度、圆角与描边。

| 选项 | 行为 |
| --- | --- |
| Auto | 跟随 Windows “应用模式”（注册表 `AppsUseLightTheme` 对应的 `WindowAppearance`）。系统切换深浅色时窗口立即更新，无需重启 |
| Light | 固定浅色，忽略系统设置 |
| Dark | 固定深色，忽略系统设置 |

- 选择写入数据目录的 `ui_prefs.toml`（`theme = "system" | "light" | "dark"`），与规则页布局偏好同文件；未知值或旧文件缺少该键时回落到 `system`。
- 启动时先读取偏好再创建窗口，因此不会先闪一帧错误的配色；`main` 里原来写死的 `Theme::change(ThemeMode::Dark)` 已移除。
- 偏好写在切换动作之前，崩溃或强制结束不会丢失选择；写入失败只在页头提示，不回滚界面状态。
- `ThemeChoice::System` 由应用解析：库的 `ThemeMode` 只有 Light/Dark 两种，不能表达“跟随系统”。

## 涟漪切换动画

点击主题开关后：

1. 以点击位置为圆心、到最远视口角的距离为半径，用目标背景色绘制圆形遮罩。
2. 动画时长 300 ms，缓动为 `t³`（持续加速，非缓入缓出）。圆心固定在点击点，圆随面积扩张。
3. 圆覆盖整个窗口后（340 ms）才真正切换全局主题并重设调色板，因此用户看到的是“新样式扩散开来”，而不是整页闪变。
4. 系统开启“减少动画”（`App::reduce_motion`）时跳过遮罩，直接切换；动画期间再次点击会直接完成切换，不排队。

实现见 [窗口入口](../crates/proxyfiter/src/ui/mod.rs)（`set_theme` / `ripple_radius`）与[窗口外壳](../crates/proxyfiter/src/ui/shell.rs)（`ripple_view`）。遮罩没有点击监听，不产生命中区域。

## 原生窗口边框

[外观模块](../crates/proxyfiter/src/ui/appearance.rs)在 Windows 上通过 `DwmSetWindowAttribute` 设置：

- `DWMWA_USE_IMMERSIVE_DARK_MODE`：标题栏深浅跟随应用主题，避免深色页面配白色标题栏。
- `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`：Windows 11 圆角窗口，与系统应用一致。

系统不支持这些属性时调用失败会被忽略，窗口保持默认外观；非 Windows 目标编译为空实现。句柄来自 `raw_window_handle`，不保存裸指针。

## 与其他页面的关系

- 原生控件颜色仍由 [调色板](../crates/proxyfiter/src/ui/palette.rs) 覆盖，主题切换后立即重设，避免库默认色与本项目语义色混用。令牌已换成 Windows 11 的中性一套：`canvas / sidebar / panel / raised / line / line_strong / input`，选中块 `checked`，轨道 `track`，悬停 `hover` 与弹层 `popover` 各自成档，不再直接使用库的 `muted`／`input`（它们偏深，会让下拉框看起来像输入框）。
- 所有“多选一”控件统一走 [分段组件](../crates/proxyfiter/src/ui/widgets/segmented.rs)：`track(group, cx)` 提供两道描边之间的下凹轨道（`border` + `track` 色 + `p_0p5`），`option(id, checked, cx)` 在选中时涂 `palette::checked`。独立筹码由 `fields::choice(id, label, active, cx)` 绘制，共用同一圆角、高度和选中色，因此“分段行”和“过滤筹码行”读起来是一族控件。
- 封装 `choice_group`（[公共组件](../crates/proxyfiter/src/ui/components.rs)）供带标题的行使用：安全防护页的窗口/阈值/UDP/空闲超时、规则页列表样式、动作类型、网卡来源、设置页语言与日志保留天数。此前各页各自拼 `Button::primary()/outline()`，同一页面会出现两种“下拉/选择”外观。
- 主题开关只放侧栏，不重复放进设置页；设置页仍负责语言与日志保留。

## 系统强调色

[强调色模块](../crates/proxyfiter/src/ui/accent.rs)通过现有 `windows-sys` 依赖的 GDI 绑定读取 `GetSysColor(COLOR_HIGHLIGHT)`（只启用 `Win32_Graphics_Gdi` feature，没有新增 crate）。Windows 返回 `COLORREF`（BGR 字节序），模块转换成 RGB 后当作 `primary`。验证时没有采用 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent\AccentColorMenu`：这台机器上的注册表槽位已过期，显示为紫色，而系统实际选择色是蓝色。

- 任何强调色都要先过对比度：填充上的标签在 4.5∶1 以上、填充与卡片在 3∶1 以上；不满足就朝远离背景的方向按 6% 一档微调，最多 24 步。纯白、纯黄、纯黑都有单测。
- 标签色按填充亮度选（深底白字／浅底 `#101010`），不按主题选，所以黄色强调色永远是深色字。
- 读不到（企业策略、非 Windows）时回落到固定蓝 `#0067c0`／`#4cc2ff`。
- 读取时机是每次应用主题（启动与每次切换），因此在系统里改完强调色，下次切换主题或重启即生效；不为一个纯视觉值挂窗口消息钩子。

## 字体栈

[字体模块](../crates/proxyfiter/src/ui/typography.rs)在 shell 根元素写入一处字体：

- 主族 `Segoe UI Variable Text`（探测 `%SystemRoot%\Fonts\SegUIVar.ttf`），没有则 `Segoe UI`，绝不请求未安装的族名。
- 回退 `Microsoft YaHei UI`，中文不会落到 Yu Gothic UI（默认回退）而造成字重与行高不一致。
- 开启 `tnum`，实时速率、计时、字节数刷新时数字不跳宽。

## 未覆盖

- 仅在本机 Windows 11 上手工验证 Auto/Light/Dark、涟漪和标题栏深浅；Windows 10（无 Mica/圆角）与高对比度主题未实测。
- 令牌仍在 Rust 常量里，尚未搬进 `resources/theme.json`；Mica 仍是待办，见[界面风格研究](STYLE_STUDY_AND_REMAINING_WORK.md)。
- 系统强调色是启动/切换主题时读取，未实时跟随系统设置变更。
