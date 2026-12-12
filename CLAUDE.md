# CLAUDE.md — ProxyFiterGUI 工程规范与开发约束

> 本文件是所有开发者与 AI 代理在本仓库协作的硬性工程规则，旨在保持模块化、风格一致、非破坏性迭代与诚实可验证的代码质量。

---

## 1. 最终技术选型（已锁定）

- **核心语言与运行时**：Rust (`edition = "2021"`, `tokio` 多线程异步运行时 + `arc-swap` 无锁配置热更新 + `dashmap` + `smoltcp`)
- **最终 UI / Rust 桌面库**：**`gpui-kit = "=0.8.1"`**（启用 `default-features = false, features = ["gpui-fast", "component", "assets"]`）
  - 底层渲染：`gpui-fast`（Windows 下基于原生 Direct3D / DXGI，macOS Metal，Linux Vulkan/wgpu）
  - 组件体系：`gpui-component` + `gpui-kit-assets`
  - 选型原因：纯 Rust 原生 GPU 渲染，无需 JS/TS 桥接运行时（对比 `nsh.dev`）或浏览器 WebView 进程；锁定 `=0.8.1` 以确保本机 `rustc 1.99.0` 稳定编译通过。
- **架构形态**：**单进程统一可执行文件 `proxyfiter.exe`**（主线程 GPUI 窗口 + 后台 Tokio 引擎运行时，支持 `--headless` 无头模式）。

---

## 2. Crate 分层与模块边界

```text
crates/
├── proxyfiter-core/     # 纯领域模型、ArcSwap 规则引擎、FakeIP、高级防护 Schema、配置迁移与内存统计
│                        # 禁止：引入任何 GUI 或操作系统驱动依赖
├── proxyfiter-engine/   # TrafficEngine 抽象、EngineRegistry、PlatformHooks、LoopGuard、Win32 采集与各数据面后端
│                        # 禁止：引入任何 GPUI/UI 依赖
└── proxyfiter/          # 单进程入口 (main.rs)、UnifiedCore (core.rs) 与模块化 GPUI 界面 (ui/)
                         # 禁止：把业务逻辑、包转发或底层 Win32 调用直接写进 ui/views/
```

---

## 3. 代码复用、文件拆分与非破坏性迭代规则

1. **禁止再写单体大文件**：
   - `ui/views/*.rs` 单文件建议控制在 **250 行以内**（严禁把多个页面混写进一个文件）。
   - 任何新页面或设置组都必须先查阅 [ui/components.rs](crates/proxyfiter/src/ui/components.rs) 与 [ui/tokens.rs](crates/proxyfiter/src/ui/tokens.rs)，优先复用 `card`、`subcard`、`section_header`、`kpi_card`、`setting_switch_row`、`stage_tag`、`engine_status_tag`、`mono_box`。
   - **禁止**在视图里硬编码圆角、侧边栏宽度、图表高度或重复拼装开关行/卡片容器。
2. **新增引擎必须走 `EngineRegistry`**：
   - 在 [registry.rs](crates/proxyfiter-engine/src/registry.rs) 注册新引擎工厂，实现 `TrafficEngine` trait（含准确的 `stage()` 与 `capabilities()`）。
   - **禁止**在 UI 或 `core.rs` 中新增散落的 `match EngineMode` 工厂分支，确保后期更新包只需注册/替换即可无痛叠加。
3. **新增系统特性（自启动 / 托盘 / 系统代理 / 服务）必须走 `PlatformHooks`**：
   - 在 [platform.rs](crates/proxyfiter-engine/src/platform.rs) 按 `#[cfg(target_os = "...")]` 分平台实现，禁止在业务代码中直接写死 Win32/macOS/Linux 系统调用。
4. **配置 Schema 必须非破坏性演进**：
   - 所有配置结构体必须标注 `#[serde(default)]`。
   - 新增字段必须提供 `Default` 实现；若发生结构语义升级，递增 `CURRENT_SCHEMA_VERSION` 并在 `AppConfig::migrate_if_needed()` 中完成平滑迁移，确保旧版 `config.toml` 与用户导入配置永远不报错。
5. **严禁并发锁嵌套死锁**：
   - 使用 `DashMap` 时，**绝对禁止**在持有 `entry()` / `get_mut()` 分片锁的同时调用 `.len()`、`.retain()` 或访问同一个 `DashMap` 的其他分片（必须在局部代码块内先释放 `RefMut`）。

---

## 4. 诚实标注与注释规范

1. **诚实区分 `ImplementationStage`**：
   - 只有具备真实数据通路并经集成测试验证的功能才可标注 `ImplementationStage::Real`。
   - 未完成内核驱动/系统写表的功能必须标注 `ImplementationStage::PreRegisteredStub`（或 `Experimental`），并在引擎启动时返回 `EngineStatus::StubReady`。
   - 默认启动时 `demo_traffic_enabled` 必须为 `false`，不得将模拟数据伪装成真实网卡流量。
2. **注释规范**：
   - 所有新增公开结构体、trait、函数均须配有简洁文档注释（说明职责与关键边界）；行内注释解释 **为什么（Why）**（如锁释放原因、协议字段含义、防环回依据），而非复述代码表面动作。

---

## 5. 提交前强制验证清单

```powershell
# 1. 全 Workspace 编译检查（必须 0 error）
cargo check --workspace

# 2. 核心与引擎单元测试 + Mixed 真实转发集成测试（必须全部 ok）
cargo test -p proxyfiter-core -p proxyfiter-engine

# 3. Release 构建产物验证
cargo build --release -p proxyfiter
```
