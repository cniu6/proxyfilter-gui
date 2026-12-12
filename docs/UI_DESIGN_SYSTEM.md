# 04 · UI 设计系统、库选型与组件复用规范

> 返回总索引：[docs/INDEX.md](./INDEX.md)

---

## 1. 最终选用的 UI / Rust 库说明

| 层级 | 选用库与锁定版本 | 作用说明 |
| :--- | :--- | :--- |
| **桌面 UI 总成** | **`gpui-kit = "=0.8.1"`** | 由 Longbridge 维护的 GPUI 桌面应用一站式套件（整合底层框架、行为原语、样式组件与图标资源） |
| **GPU 渲染后端** | **`gpui-fast`** (`v0.1.12` via feature) | Windows 下走原生 Direct3D / DXGI，macOS 走 Metal，Linux 走 Vulkan/wgpu；零 WebView、零 JS 引擎 |
| **组件与资源** | **`gpui-component`** + **`gpui-kit-assets`** | 提供 `AreaChart`、`Progress`、`Switch`、`Tag`、`Button`、`ScrollableElement` 与深浅色 `Theme` |

### 为什么放弃 `nsh.dev`？
`nsh.dev` 主打 TSX/JS 运行时扩展与移动端嵌入式视图，会额外引入脚本桥接层；ProxyFiterGUI 追求纯 Rust 内存安全与极简桌面体验，因此锁定纯 Rust 的 `gpui-kit`。

### 为什么锁定 `=0.8.1`？
实测在本地 `rustc 1.99.0` 工具链下，`gpui-kit 0.12/0.13` 依赖的 `gpui-pre-macros 0.3.15/0.3.16` 使用了 Rust 1.100 才稳定的 `str::trim_prefix`；锁定 `=0.8.1` + `gpui-fast` 可以在当前工具链下零报错稳定编译。

---

## 2. 内存与二进制体积真实说明

- **Release 二进制体积**：在 [Cargo.toml](../Cargo.toml) 开启 `opt-level = "s"`、`lto = "thin"`、`codegen-units = 1`、`strip = "symbols"`、`panic = "abort"` 后，`proxyfiter.exe` 体积约 **11.6 MB**。
- **运行时物理内存 (WorkingSet64)**：GPUI + Direct3D 窗口打开时实测约为 **70~80 MB**（此前启动冒烟实测为 `79.1 MB`，与 `[Image #3]` 中 Proxifier v4 主界面 `67.6 MB` 处于同一数量级）。后续 Phase 5 实现「关闭窗口释放至托盘」后，仅留后台调度线程可将常驻内存压至极低水平。

---

## 3. 组件复用与样式令牌 (`ui/tokens.rs` & `ui/components.rs`)

为保证全界面风格高度一致并防止代码膨胀，所有视图位于 `crates/proxyfiter/src/ui/views/*.rs`，并强制复用以下原语：

| 组件 / 令牌 | 定义位置 | 用途 |
| :--- | :--- | :--- |
| `SIDEBAR_WIDTH`, `CARD_RADIUS`, `SUBCARD_RADIUS`, `ROW_RADIUS`, `CHART_HEIGHT` | `ui/tokens.rs` | 全应用统一尺寸与圆角 |
| `card(cx)` / `subcard(cx)` | `ui/components.rs` | 标准圆角容器与行容器 |
| `section_header(title, subtitle, right, cx)` | `ui/components.rs` | 统一标题 + 副标题 + 右侧操作区 |
| `kpi_card(title, value, sub, accent, cx)` | `ui/components.rs` | 总览 KPI 指标卡片 |
| `setting_switch_row(id, title, subtitle, checked, on_change, cx)` | `ui/components.rs` | 带说明的开关配置行 |
| `stage_tag(stage)` / `engine_status_tag(status)` | `ui/components.rs` | 诚实标注引擎/平台真实实现阶段与运行状态 |
| `mono_box(lines, empty_hint, cx)` | `ui/components.rs` | 等宽风格配置预览与 Proxifier 日志框 |
