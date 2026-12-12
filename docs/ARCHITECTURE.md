# 01 · ProxyFiterGUI 架构与非破坏性扩展设计

> 返回总索引：[docs/INDEX.md](./INDEX.md) · 工程红线：[CLAUDE.md](../CLAUDE.md)

---

## 1. 单进程统一架构

为消除守护进程与前端分离带来的安装、IPC 调试与体验割裂，ProxyFiterGUI 采用与 Proxifier 相同的 **单进程集成模式 (`proxyfiter.exe`)**：

```text
+-------------------------------------------------------------------------+
|                        proxyfiter.exe (单进程应用)                       |
|                                                                         |
|  [主线程: gpui-kit 0.8.1 + gpui-fast 原生 GPU 界面]                      |
|   ├── ui/mod.rs        (侧边栏导航、顶栏控制、视图路由)                  |
|   ├── ui/components.rs (共享卡片/开关/徽章/KPI/日志框组件)               |
|   └── ui/views/*.rs    (8 个独立小视图：总览/规则/防护/节点/网卡/连接/引擎/导出) |
|                              │ 同进程 Arc / ArcSwap 零拷贝共享           |
|  [后台工作线程: UnifiedCore + Tokio Multi-Thread Runtime]                |
|   ├── RuleEngine               (ArcSwap<CompiledRuleSnapshot> 纳秒匹配) |
|   ├── LoopGuard + FakeIpPool   (自监听环回 / 爆发连接 / Xray DNS 防环)   |
|   ├── TelemetryStore           (2048 环形流表 + 60s 桶 + 30s 异步落盘)   |
|   ├── EngineRegistry           (8 大引擎插件注册表，支持运行时热切换)     |
|   └── PlatformHooks            (Windows / macOS / Linux 跨平台预留)      |
+-------------------------------------------------------------------------+
```

- 可选传入 `--headless` 参数跳过 GPUI 窗口初始化，直接作为纯命令行后台运行。

---

## 2. 0.1s 极限响应与内存分级设计

1. **热路径无锁读（`ArcSwap`）**：
   - `RuleEngine`、`UnifiedCore::dns_cfg` 与 `UnifiedCore::protection` 均采用 `arc_swap::ArcSwap`。
   - 数据包/连接评估只执行原子指针读取（`.load()`），无需等待 UI 锁或配置文件写盘锁。
   - 规则编辑后后台重建索引并原子替换指针，实测单次热重载耗时在 **亚毫秒至数毫秒级**（远低于 0.1s 目标）。
2. **高频内存统计 + 低频原子落盘**：
   - **L1 原子计数**：`total_up`、`total_down`、`eval_ns_sum` 均使用 `AtomicU64`（`Ordering::Relaxed`）。
   - **L2 有界环形流表**：`TelemetryStore` 仅在内存保存最近 `2048` 条连接与 `60` 个秒级吞吐桶，内存占用有严格上界。
   - **L3 低频原子持久化**：配置修改与每 30 秒的累计用量账本（`config.toml`、`usage_ledger.json`）均通过写 `.tmp` 后 `rename` 原子落盘。

---

## 3. 为后期更新包预留的非破坏性扩展机制

为确保后续新增内核驱动、新系统平台或新高级选项时**不破坏已有用户配置与业务代码**，核心架构设计了三重隔离：

1. **插件式 `EngineRegistry`**（[registry.rs](../crates/proxyfiter-engine/src/registry.rs)）：
   - 引擎创建与元数据展示统一通过 `EngineRegistry::with_defaults()` 与 `register(mode, factory)` 完成。
   - 后续实现 `WinDivert`、`wintun` 或 `WFP Callout` 只需替换工厂闭包并把 `stage()` 升级为 `ImplementationStage::Real`，UI 与 `UnifiedCore` 无需改动。
2. **跨平台 `PlatformHooks`**（[platform.rs](../crates/proxyfiter-engine/src/platform.rs)）：
   - 将开机自启动、托盘能力、系统服务与系统代理路径统一抽象在 `PlatformHooks` trait 下，通过 `current_platform()` 按编译目标自动注入。
3. **前向兼容的配置 Schema 与迁移器**（[config.rs](../crates/proxyfiter-core/src/config.rs)）：
   - `AppConfig` 及所有子结构均声明 `#[serde(default)]`，并携带 `schema_version`（当前 `CURRENT_SCHEMA_VERSION = 2`）。
   - 旧版 `v1` 配置文件加载时由 `AppConfig::migrate_if_needed()` 自动补全默认值并平顺升级，不会出现字段缺失反序列化失败。
