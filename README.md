# ProxyFiterGUI

> 基于 **Rust + `gpui-kit 0.8.1` (`gpui-fast`)** 构建的单进程、模块化、0.1s 规则热响应应用级分流与多网卡路由软件。  
> 在同一套 `RuleEngine` + `LoopGuard` + `TelemetryStore` 核心下，集成可插拔 **8 大分流/网卡绑定注册表**，真正接入无限连接循环检测与防泄漏策略，并提供完整的配置导出与导入中心。

---

## 最终技术选型（Rust & UI 库）

- **UI 框架**：**`gpui-kit = "=0.8.1"`**（启用 `gpui-fast` + `component` + `assets`，Windows 原生 Direct3D 渲染，零 WebView / JS 运行时开销）
- **运行架构**：**单进程统一可执行文件 `proxyfiter.exe`**（主线程 GPUI 窗口 + 后台 Tokio 多线程网络运行时，支持 `--headless`）
- **核心引擎库**：`tokio` + `arc-swap`（无锁热重载）+ `dashmap` + `smoltcp` + `windows` (Win32 API)

> 选型细节、设计令牌与组件库请参阅 [docs/UI_DESIGN_SYSTEM.md](./docs/UI_DESIGN_SYSTEM.md)；工程约束与开发规范请参阅 [CLAUDE.md](./CLAUDE.md)。

---

## 核心能力与当前实装边界（诚实标注）

- ✅ **已实装可用**：
  - 单进程融合 (`proxyfiter.exe`) + 最小模块化 UI 组件库 + 默认纯真实流量视图
  - `ArcSwap` 无锁规则热更新（进程 O(1) 索引、优先级升降、动作切换、运行进程一键建规则）
  - `MixedInbound` 本地 HTTP CONNECT / SOCKS5 TCP 双向转发（已接入 `LoopGuard` 自环回/爆发连接阻断、IPv6 防泄漏拦截与 Proxifier 风格日志）
  - Win32 真实网卡枚举 (`GetAdaptersAddresses`)、运行进程扫描 (`EnumProcesses`) 与进程 WorkingSet 内存实测 (`GetProcessMemoryInfo`)
  - TOML / JSON / Proxifier `.ppx` / Clash `.yaml` 配置导出与剪贴板导入 + `schema_version` 非破坏性自动迁移
- ⏳ **已预留注册表与跨平台抽象（待 Phase 2–5 接入驱动/内核数据面）**：
  - `WinDivert` (ProxyBridge 路线)、`Tun` (`wintun + smoltcp`)、`WfpCalloutRedirect` (Proxifier v4 路线)、`WfpFirewall` (原生 BFE 防火墙)、`DirectNic` (不断链物理网卡直连)、`WinsockHook` (DLL 注入)、`SystemProxyPac` (WinINET 写表)、`PlatformHooks` (开机自启动 / 托盘 / 服务)

完整文档导航请进入 **[docs/INDEX.md](./docs/INDEX.md)**。

---

## 快速构建与验证

```powershell
# 1. 全 Workspace 编译检查
cargo check --workspace

# 2. 运行核心与引擎单元测试 + Mixed 真实 HTTP CONNECT 转发与 LoopGuard 环回集成测试
cargo test -p proxyfiter-core -p proxyfiter-engine

# 3. Release 编译单进程应用（opt-level="s" + ThinLTO + strip）
cargo build --release -p proxyfiter

# 4. 启动界面（HTTP/SOCKS5 本地混合代理默认监听 127.0.0.1:17890）
.\target\release\proxyfiter.exe
```
