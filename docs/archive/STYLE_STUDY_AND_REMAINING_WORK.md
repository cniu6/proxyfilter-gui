# 界面风格研究：Argus 怎么做、我们怎么跟上

[文档索引](../INDEX.md) · [外观与主题](../APPEARANCE_AND_THEME.md) · [桌面设计](../UI_DESIGN_SYSTEM.md) · [安装与内存](../INSTALL_STARTUP_AND_MEMORY.md) · [未完成事项](../ROADMAP_AND_ISSUES.md)

参考项目 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 与本项目同样基于 **GPUI Kit**（`gpui-kit` / `gpui-component`）构建桌面界面。差距不在组件库选型，而在系统桌面集成深度、自适应磨砂层次与动效细腻度。

> 2026-12-23 按 Argus 0.9.2 重新对照并改了布局和交互，逐项结果见 [Argus 界面对照表](ARGUS_UI_REVIEW.md)。下表是更早几轮的记录，窗口布局、概览和设置页几行以对照表为准。

## 一、本轮已完成对标项

| 对比维度 | Argus 关键做法 | 本项目当前实现 |
| --- | --- | --- |
| 窗口材质与透明根表面 | `WindowBackgroundAppearance::MicaBackdrop` + `RtlGetVersion >= 22621` + `RootPlugin` 透明化 | 已在 [appearance.rs](../../crates/proxyfilter/src/ui/appearance.rs) 实现 `Auto / Mica / Mica Alt / Acrylic / Solid` 探测与热切换、`ProductSurface` 根表面透明化 |
| 半透明卡片与浅色磨砂可读性 | 低透明度表面叠加桌面背景色彩渗透 | 已在 [palette.rs](../../crates/proxyfilter/src/ui/palette.rs) 实现深/浅色半透明卡片与侧栏，并为 Light Acrylic 增加 WinUI 亮度遮罩以保证高对比度 |
| 系统强调色 | WinRT `UISettings::GetColorValue`（深色 `AccentLight2` / 浅色 `AccentDark1`） | 已在 [accent.rs](../../crates/proxyfilter/src/ui/accent.rs) 实现 WinRT `UISettings` 读取（含 `GetSysColor` 回退及 WCAG 对比度修正） |
| 标题栏与窗口布局 | Frameless 标题栏 + `WindowControlArea` 原生字幕按钮 + 置顶控制 + 底栏 | 已在 [titlebar.rs](../../crates/proxyfilter/src/ui/shell/titlebar.rs) 实现 38 px 玻璃标题栏、全彩品牌图标、实时速率胶囊与 `44×34` 原生按钮，并在 [statusbar.rs](../../crates/proxyfilter/src/ui/shell/statusbar.rs) 增加 26 px 遥测与语言底栏 |
| 概览 KPI 趋势卡 | 顶部 4 卡实时核心指标 + 矢量平滑曲线 | 已在 [overview.rs](../../crates/proxyfilter/src/ui/views/overview.rs) 与 [sparkline.rs](../../crates/proxyfilter/src/ui/widgets/sparkline.rs) 实现基于 `PathBuilder` 的 4 卡 Vitals 网格（实时下行、上行、活跃连接、规则耗时/代理占比） |
| 图标与 EXE 资源 | 统一精细描边图标 + 原生 `.exe` 与 DPI 托盘图标 | 已生成 [logo.svg](../../crates/proxyfilter/resources/logo.svg)、[icon.ico](../../crates/proxyfilter/resources/icons/icon.ico)，通过 [build.rs](../../crates/proxyfilter/build.rs) 嵌入 EXE 资源与版本信息，统一 `1.8 px` Lucide 描边并在 [tray/mod.rs](../../crates/proxyfilter/src/tray/mod.rs) 实现 3× 超采样多状态托盘图标 |
| 扩展多语言 JSON 包 | 不限双语、可外部扩展且英语全保底 | 已拆分为 [locales/](../../crates/proxyfilter/locales)（`en`、`zh-CN`、`zh-TW`、`ja-JP`），支持 `<exe_dir|data_dir>/locales/` 运行时发现与逐键英语兜底 |
| 动效细节 | Fluent `167–185 ms` 曲线、指示条平滑移动、页面切换过渡 | 已实现侧栏 `nav-marker-y` 滑动（`167 ms`）、页面方向性 `EffectTransition`（`185 ms`）、引导弹窗动效（`210 ms`）、主题脉冲涟漪及 `animations` 设置开关 |
| 设置页与引导 | 分组图标卡片、界面缩放（`rem_size`）、首次引导、后台驻留/托盘与服务入口 | 已重写 [settings.rs](../../crates/proxyfilter/src/ui/views/settings.rs)、[welcome.rs](../../crates/proxyfilter/src/ui/welcome.rs)，接入系统托盘、[service.rs](../../crates/proxyfilter/src/service.rs) 及工作集回收 |

| 策略与试算对齐 | 无 | 已在 [decision.rs](../../crates/proxyfilter/src/ui/views/rules/decision.rs) 对齐 `::ffff:` 映射 IPv6 地址规范化，并在 [policy.rs](../../crates/proxyfilter-core/src/rules/policy.rs) 补齐 `AdaptiveGroup` 对 Mixed TCP/UDP 协议兼容性检查 |
| 后台任务调度 | 前台同步提交存在界面微卡顿 | 已将设置提交、规则增删改排序、节点保存、配置导入、档案切换与网卡接口枚举全部迁至后台任务 |
| 设计令牌集中化 | Rust 硬编码色值与动效数值 | 已集中到 [theme_tokens.rs](../../crates/proxyfilter/src/ui/theme_tokens.rs) 统一管理与对比度校验 |

## 二、仍待后续迭代的项

### P1 · 环境兼容与进阶工程项
- [x] **设计令牌集中化**：已将中性/磨砂层颜色与动效常量集中至 `ui/theme_tokens.rs`（原 `resources/theme.json` 已并入 Rust 常量模块），保留对比度单测；后续如需用户导入自定义主题文件，可在现有结构上补充独立校验与回滚策略。
- [x] **全 9 页、英文界面、窄窗、125% 缩放与同一进程托盘闭环实测**：已通过 Release 构建 DWM 屏幕合成截图与活跃回环代理验证（Windows 11 Build 26300）。
- [ ] **Win10 / 高对比度 / 多屏 DPI / 输入法现场实测**：验证 Build `< 22621` 机器无空洞降级、高对比度 `SystemColors`、多显示器跨 DPI 拖动与中文 IME 候选框定位。
- [ ] **真实网络环境端到端验证**：已完成 `[::1]` 监听 + IPv6 HTTP CONNECT / SOCKS5 上游回环集成回归，并已落地本地命名管道 / Unix socket 控制通道（`PF52xx`）、`--ipc-status` 与桌面端远程控制模式；仍缺实际外部 IPv6 上游网络以及跨会话 Session 0 `--service` 与交互桌面端的实机管理员联调（见 [TESTING](../TESTING.md)）。
- [ ] **NSIS 安装包 CI 产物实装测试**：本地缺少 `makensis`，需在 GitHub Actions 手动 `workflow_dispatch`（`build`）产出 `ProxyFilterGUI-*-windows-<x64|arm64>-setup.exe` 后在纯净测试机验证安装/自启/卸载完整流程。
