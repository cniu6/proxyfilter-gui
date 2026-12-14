# 界面风格研究：Argus 怎么做、我们怎么跟上

[文档索引](INDEX.md) · [外观与主题](APPEARANCE_AND_THEME.md) · [桌面设计](UI_DESIGN_SYSTEM.md) · [安装与内存](INSTALL_STARTUP_AND_MEMORY.md) · [未完成事项](ROADMAP_AND_ISSUES.md)

参考项目 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 与本项目同样基于 **GPUI Kit**（`gpui-kit` / `gpui-component`）构建桌面界面。差距不在组件库选型，而在系统桌面集成深度、自适应磨砂层次与动效细腻度。

## 一、本轮已完成对标项

| 对比维度 | Argus 关键做法 | 本项目当前实现 |
| --- | --- | --- |
| 窗口材质与透明根表面 | `WindowBackgroundAppearance::MicaBackdrop` + `RtlGetVersion >= 22621` + `RootPlugin` 透明化 | 已在 [appearance.rs](../crates/proxyfiter/src/ui/appearance.rs) 实现 `Auto / Mica / Mica Alt / Acrylic / Solid` 探测与热切换、`ProductSurface` 根表面透明化 |
| 半透明卡片与浅色磨砂可读性 | 低透明度表面叠加桌面背景色彩渗透 | 已在 [palette.rs](../crates/proxyfiter/src/ui/palette.rs) 实现深/浅色半透明卡片与侧栏，并为 Light Acrylic 增加 WinUI 亮度遮罩以保证高对比度 |
| 系统强调色 | WinRT `UISettings::GetColorValue`（深色 `AccentLight2` / 浅色 `AccentDark1`） | 已在 [accent.rs](../crates/proxyfiter/src/ui/accent.rs) 实现 WinRT `UISettings` 读取（含 `GetSysColor` 回退及 WCAG 对比度修正） |
| 标题栏与窗口布局 | Frameless 标题栏 + `WindowControlArea` 原生字幕按钮 + 置顶控制 | 已在 [titlebar.rs](../crates/proxyfiter/src/ui/shell/titlebar.rs) 实现 38 px 玻璃标题栏、状态胶囊、置顶 Pin 与 `44×34` 原生窗口控制区 |
| 动效细节 | Fluent `167–185 ms` 曲线、指示条平滑移动、页面切换过渡 | 已实现侧栏 `nav-marker-y` 滑动（`167 ms`）、页面方向性 `EffectTransition`（`185 ms`）、引导弹窗动效（`210 ms`）、主题脉冲涟漪及 `animations` 设置开关 |
| 设置页与引导 | 分组图标卡片、界面缩放（`rem_size`）、首次引导、后台驻留/托盘与服务入口 | 已重写 [settings.rs](../crates/proxyfiter/src/ui/views/settings.rs)、[welcome.rs](../crates/proxyfiter/src/ui/welcome.rs)，接入系统托盘、[service.rs](../crates/proxyfiter/src/service.rs) 及工作集回收 |

## 二、仍待后续迭代的项

### P1 · 环境兼容与进阶工程项
- [ ] **设计令牌 JSON 外部化**：将 `palette.rs` 中的中性/玻璃颜色与动效常量抽离至 `resources/theme.json`，支持热加载或自定义配色。
- [ ] **Win10 / 高对比度 / 多屏 DPI / 输入法现场实测**：验证 Build `< 22621` 机器无空洞降级、高对比度 `SystemColors`、多显示器跨 DPI 拖动与中文 IME 候选框定位。
- [ ] **真实网络环境端到端验证**：[已覆盖环回单元与集成测试，包括 `[::1]` 协议回归]；仍缺实际外部 IPv6 上游网络、跨会话 `--service` 管理员权限端到端生命周期实测与命名管道 IPC。
- [ ] **NSIS 安装包 CI 产物实装测试**：本地缺少 `makensis`，需在 GitHub Actions 手动 `workflow_dispatch`（`build`）产出 `ProxyFiterGUI-Setup-*.exe` 后在纯净测试机验证安装/自启/卸载完整流程。
