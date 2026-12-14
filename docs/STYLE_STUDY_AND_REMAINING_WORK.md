# 界面风格研究：Argus 怎么做、我们怎么跟上

[文档索引](INDEX.md) · [外观与主题](APPEARANCE_AND_THEME.md) · [桌面设计](UI_DESIGN_SYSTEM.md) · [未完成事项](ROADMAP_AND_ISSUES.md)

本页回答三件事：参考产品 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 的前端到底怎么做的、它为什么看起来和 Windows 11 一致、我们这一轮改了什么以及还差什么。结论先说：**它和我们用的是同一个组件库**（`gpui-kit` / `gpui-component`，也就是 <https://gpui-kit.com/zh-CN/component/> 的 Rust 版），差别不在框架，而在**设计令牌**、**系统集成**和**字体**。

## 一、结论：选型不变

| 问题 | 结论 |
| --- | --- |
| 用 `gpui-kit` 还是 `nsh.dev` | 继续用 `gpui-kit`。`nsh.dev` 是 TSX/多端方案，桌面端同样以 `AppView` 嵌进 GPUI，多一层 Web 运行时，和“单一 Rust 进程、低占用”的目标相反 |
| 为什么以前不像 Windows 11 | 只用了库的默认主题再覆盖少量字段：深色画布偏蓝（`#0E1622`）、面板偏蓝，且分段控件每个选项都带描边，于是同一页面出现两种“按钮”外观 |
| 现在怎么改 | 抄它的做法：一套中性的 Windows 11 令牌（窗口/侧栏/卡片/描边/悬停/轨道/选中各差一档）+ 一条统一的分段轨道 + 系统字体栈 + 系统强调色；下一步是 Mica 与令牌文件化 |

## 二、Argus 的做法（读源码得到的结论）

仓库结构：`crates/argus-core`（系统信息）、`crates/argus-service`、`crates/argus-app`、`crates/argus-view-logic`（纯数据）、`src-gpui`（界面）。`src-gpui/Cargo.toml` 依赖 `gpui-kit = "=0.12.0"`。

1. **设计令牌放在 JSON，不放代码**：`resources/theme.json` 一份文件同时描述 `fontSize`、`lineHeight`、`layout`（单位、工具栏高度、图表最小高度……）、`fonts`（含中文回退）、`heat`、`light`/`dark` 两组颜色。颜色是 CSS 写法（`#0067c0`、`rgb(255 255 255 / 0.5)`），由 `parse_color` 解析。
2. **只覆盖语义角色，不重画控件**：`src-gpui/src/frontend/theme.rs` 的 `apply(mode, window, cx)` 先 `Theme::change(mode, …)` 让库加载默认，再把 `background / foreground / surface / primary / secondary / muted / accent / destructive / border / input / ring` 换成文件里的值，然后补 `table_* / list_* / tab_* / switch_* / chart_*`。**所有控件自动跟着变**，不需要给每个按钮写颜色。
3. **计算出来的“层”**：窗口是 `window-bg`，卡片是白色 50%–78% 叠上去（浅色）或白色 3.5%–6%（深色），描边是黑/白 7.5%–14%，悬停 4%–8%，选中是强调色 15%。它把半透明层直接算成不透明色（`on_card`、`remainder`），因为 GPUI 的窗口表面不透明，叠多层会越来越暗。我们这轮改 `palette.rs` 用的就是同一套算法。
4. **系统强调色**：`crates/argus-core/src/theme.rs` 用 WinRT `UISettings::GetColorValue` 读 `Accent / AccentLight1-3 / AccentDark1-3`，按模式取一档当 `primary`。
5. **窗口和系统一致**：`src-gpui/src/shell.rs`
   - `DWMWA_USE_IMMERSIVE_DARK_MODE`：标题栏深浅跟随应用主题；
   - `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`：圆角窗口；
   - `WindowBackgroundAppearance::MicaBackdrop`（`DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_MAINWINDOW`）：Mica 材质。**先探测系统**：`RtlGetVersion` 取真实 build，只有 `>= 22621` 才请求——在 22000 上请求会得到没有填充的透明表面。不透明窗口直接放弃 Mica，改用实色。
6. **字体栈**：`fonts.sans = ["Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI"]`，通过 `RootPlugin::style` 写到根元素的 `font_fallbacks`，并设 `font_features = tabular`（数字等宽）和统一 `line_height`。不写回退，英文系统区域会把中文落到日文字体（Yu Gothic UI）。
7. **动效参数也进令牌**：`t-med = 167ms`、`ease-out = cubic-bezier(0.1, 0.9, 0.2, 1)`。
8. **根元素插件**：`install_surface` 注册 `ProductSurface`，`prepare` 里 `window.set_rem_size(dimension("unit"))`（`layout.unit = 16`），所以 `rem` 尺寸全应用一致。

一句话：**它没有“自己写 CSS”**，它把 Windows 11 的颜色和字体写成一份令牌，再交给同一个组件库去画。

## 三、我们这一轮改了什么

- [调色板](../crates/proxyfiter/src/ui/palette.rs)重写为中性令牌：窗口 `#f3f3f3`/`#202020`，卡片 `#fcfcfc`/`#282828`，侧栏 `#f9f9f9`/`#262626`，描边 `#e1e1e1`/`#303030` 与 `#d1d1d1`/`#3b3b3b`，悬停 `#f2f2f2`/`#323232`，下凹轨道 `#edeeee`/`#212121`，抬起选中块 `#ffffff`/`#3b3b3b`，弹层 `#fbfbfb`/`#2b2b2b`；每个值都注明它由哪层半透明色算出。
- 分段控件改成**一条轨道**：[分段组件](../crates/proxyfiter/src/ui/widgets/segmented.rs) 的 `track(group, cx)` 负责描边/背景/圆角/2 px 内边距，`option(id, checked, cx)` 只负责“选中时涂抬起的中性块”。规则页筛选行、协议行、放置位置、节点协议、网卡、档案导出格式、设置页语言与日志保留、防护页全部选择器现在都是同一个控件家族；独立筹码走 `fields::choice(id, label, active, cx)`，共用同一圆角、高度与选中色。
- **下拉触发器统一**：[picker 组件](../crates/proxyfiter/src/ui/widgets/picker.rs) 的 `trigger(id, cx)` 给规则页的档案、引擎、模板三处下拉一个和分段轨道同高、同描边、同抬起底色的触发按钮，取代原来 `Button::outline()` 的“输入框”外观。
- **字体栈**：[typography 模块](../crates/proxyfiter/src/ui/typography.rs) 在 shell 根元素写入 `Segoe UI Variable Text`（没装则 `Segoe UI`）、中文回退 `Microsoft YaHei UI`、`tnum` 等宽数字，显式排除日文字体。数字刷新的读数不再左右抖动。
- **系统强调色**：[accent 模块](../crates/proxyfiter/src/ui/accent.rs) 通过现有 `windows-sys` 依赖的 GDI 绑定读取 `GetSysColor(COLOR_HIGHLIGHT)`（只启用 `Win32_Graphics_Gdi` feature，没有新增 crate），把 Windows 的 `COLORREF`（BGR）转换为 RGB 后当 `primary`，并先把填充与标签调到满足 4.5∶1（填充本身与卡片 ≥ 3∶1）；纯白/纯黄/纯黑都有单测。验证发现注册表 `AccentColorMenu` 槽位在本机已过期，不能作为当前系统强调色来源；读不到 API 时回落固定蓝。
- 主题三态（Auto/Light/Dark）、涟漪动画、原生标题栏深浅 + 圆角保持上一轮行为；侧栏主题开关也改成同一条轨道。
- 每一条颜色都有对比度测试：小字 4.5∶1 下限、选中态文字、危险按钮三态、选中块与卡片的层次差异。

## 四、还缺什么（按优先级）

### P0 · 直接影响“像不像系统应用”

- [ ] **设计令牌文件化**：把 `palette.rs` 的常量搬进 `resources/theme.json`（结构照 Argus：`light`/`dark`/`fonts`/`layout`/`fontSize`），`palette.rs` 只做解析与覆盖。收益：将来加主题、改配色不动代码，也能被截图对比。
- [x] **系统强调色**：通过 `windows-sys` GDI 绑定读取 `GetSysColor(COLOR_HIGHLIGHT)`，将 Windows `COLORREF`（BGR）转换为 RGB；`primary`/`link_hover`/`ring`/`caret`/`chart_1`/`slider_thumb` 跟随。API 不可用时回落到 `#0067c0`/`#4cc2ff`。时机是每次应用主题（启动与切换），不实时监听系统设置。
- [ ] **Mica**：先按 build 探测（`>= 22621`），支持时 `WindowBackgroundAppearance::MicaBackdrop` + 半透明卡片，不支持时保持实色。**必须先验证**：不透明渲染路径在 Mica 上会出现“背景透明但没填充”的问题。实窗截图对比后再默认开启。

### P1 · 功能与正确性

- [ ] **IPv6 全链路核对**：监听地址已支持 `[::1]:port`（core 校验 `is_loopback`，引擎 `listen_address` 解析、`to_canonical`），PAC URL 输出 `http://[::1]:port/proxy.pac`。仍缺：真实 `[::1]` 监听下客户端接入、上游为 IPv6 节点、`::ffff:127.0.0.1` 映射地址的规则匹配、DNS AAAA 与“IPv4 代理阻断 IPv6 目标”组合的端到端验证。当前验证只有单元测试。
- [ ] **窗口在 Mica/圆角失败时的回退路径**：DWM 调用失败只忽略，界面不应出现半透明空洞；需要在 Windows 10（build < 22621）实机或改 build 号验证。
- [ ] **高对比度主题**：系统开启高对比度时，牌色应改读系统色（`SystemColors`），至少不能让描边消失。未验证。
- [ ] **高 DPI 与多屏**：缩放 125%/150%、跨屏拖动、断屏重开窗口；当前截图只在 100% 单屏。
- [ ] **输入法**：中文组合输入时的候选窗位置、未上屏文本与 `checked_edit` 的关系。
- [ ] **本地化完整性**：新增的 `theme`、`theme_auto/light/dark`、`theme_not_saved` 已有中英文；仍需一次全页扫描，确认没有硬编码中文/英文（`all_window_and_command_line_copy_uses_catalogs` 只排除测试夹具与 `typography.rs` 的字体名）。
- [ ] **错误与崩溃日志**：保留天数、单文件上限、轮转、清理二次确认已实现；仍缺真实崩溃（panic hook）写入、目录只读、磁盘满的现场核对。

### P2 · 需要评审再立项

- [ ] 主题跟随系统时，监听系统“应用模式”变化的通知（当前用 `observe_window_appearance`，够用；如果发现切主题后标题栏不刷新，再补 `WM_SETTINGCHANGE`）。
- [ ] 自定义主题（用户导入 `theme.json`）的格式、校验与回滚。
- [ ] 真实客户端与双网卡出口、WFP/WinDivert/TUN 等驱动路线（见[未完成事项](ROADMAP_AND_ISSUES.md)）。

## 五、下一步的拆分（可直接执行）

| 序号 | 任务 | 产出 | 验收 |
| --- | --- | --- | --- |
| 1 | `resources/theme.json` + 解析层 | 令牌文件、`palette` 读取、单测（每色对比度、缺失键回落） | 截图与现在一致（±1 色阶） |
| 2 | 系统强调色 | **已完成**：`ui/accent.rs` 通过 `GetSysColor(COLOR_HIGHLIGHT)` 读取并校对比度 | 6 项单测（默认蓝、浅黄、纯白、纯黑、离散度、取较好标签） |
| 3 | Mica 探测与回退 | `supports_mica()` + `MicaBackdrop` + 不透明回退 | build ≥ 22621 半透明；22000 实色无空洞 |
| 3b | 令牌文件化 | `resources/theme.json` + 解析层，`palette` 只做覆盖 | 截图与现在一致（±1 色阶） |
| 4 | IPv6 端到端 | 隔离数据目录 + `[::1]` 监听 + 假节点 | 客户端经 `[::1]` 接入、PAC URL 正确、规则命中 |
| 5 | 高对比度/高 DPI/输入法 | 实窗检查记录 | 每项截图或失败原因 |
| 6 | 回归门禁 | `fmt`、`clippy -D warnings`、全工作区测试、Release 构建 | 全绿并记录二进制大小与哈希 |
