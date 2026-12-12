# ProxyFiterGUI 文档中心索引

欢迎查阅 ProxyFiterGUI 完整技术文档体系。所有文档均与当前代码库保持同步，明确区分**已实装可用**与**已预留待实装**能力边界。

---

## 文档导航目录

| 文档 | 核心内容 | 适用读者 |
| :--- | :--- | :--- |
| [CLAUDE.md](../CLAUDE.md) | 工程宪章、技术选型锁定、模块化与非破坏性演进硬规则、验证命令 | 所有开发者 / AI 协作 |
| [README.md](../README.md) | 项目总览、核心特性、快速构建与真实 HTTP/SOCKS5 代理验证命令 | 初次接触 / 用户 |
| [01 · 架构与非破坏性扩展设计](./ARCHITECTURE.md) | 3 Crate 单进程架构、`EngineRegistry`、`PlatformHooks`、0.1s `ArcSwap` 与配置迁移 | 架构师 / 核心开发 |
| [02 · 八大引擎路线与多系统对比](./ENGINES_AND_ROUTING.md) | Proxifier WFP、Clash TUN、ProxyBridge WinDivert、DLL 注入、DirectNIC 不断链、macOS/Linux 映射与社区痛点对比 | 网络引擎开发者 |
| [03 · 高级防护、DNS 防循环与自启动](./ADVANCED_PROTECTION.md) | 无限连接/DNS 循环检测、非 A/AAAA 阻断、UDP 四态、IPv6/QUIC 防泄漏、Xray 共存与跨平台自启动预留 | 安全与策略开发者 |
| [04 · UI 设计系统与组件复用规范](./UI_DESIGN_SYSTEM.md) | `gpui-kit 0.8.1` 选型解析、`tokens.rs` 令牌、`components.rs` 复用原语与内存占用实测 | GUI 开发者 |
| [05 · 工程审计、已知问题与 TODO](./ROADMAP_AND_ISSUES.md) | 诚实的能力审计表、已知局限清单、Phase 1–5 拆分路线图 | 项目管理 / 贡献者 |

---

## 关键代码快速定位

- **核心模型与高级防护 Schema**：`crates/proxyfiter-core/src/{model.rs, protection.rs, config.rs}`
- **无锁规则与 FakeIP 引擎**：`crates/proxyfiter-core/src/{rules.rs, dns.rs}`
- **配置导入导出（TOML / JSON / .ppx / YAML）**：`crates/proxyfiter-core/src/exchange.rs`
- **引擎注册表与跨平台钩子**：`crates/proxyfiter-engine/src/{registry.rs, platform.rs}`
- **环回与爆发连接检测器**：`crates/proxyfiter-engine/src/loop_guard.rs`
- **已实装的 Mixed HTTP/SOCKS5 转发器**：`crates/proxyfiter-engine/src/mixed.rs`
- **单进程引擎运行时**：`crates/proxyfiter/src/core.rs`
- **可复用 UI 组件库与 8 个独立视图**：`crates/proxyfiter/src/ui/{components.rs, tokens.rs, mod.rs, views/*}`
