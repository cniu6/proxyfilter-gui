# 05 · 工程审计、已知问题清单与 TODO 拆分

> 返回总索引：[docs/INDEX.md](./INDEX.md)

---

## 1. 当前功能诚实审计表

| 模块 / 能力 | 真实状态 | 实测 / 证据说明 |
| :--- | :--- | :--- |
| 单进程融合 (`proxyfiter.exe`) | ✅ **已实装** | 单可执行文件集成 GPUI + Tokio，支持 `--headless` |
| 无锁规则引擎 (`RuleEngine`) | ✅ **已实装** | 进程名 O(1) 索引 + `ArcSwap` 热更新 + 单测通过 |
| `MixedInbound` HTTP CONNECT / SOCKS5 TCP 转发 | ✅ **已实装** | 接入 `LoopGuard` 与 `TelemetryStore`，含真实 TCP Echo 集成测试 |
| `LoopGuard` 无限连接循环 / 自监听端口 / 爆发检测 | ✅ **已实装** | 接入 `MixedInbound` 并有真实集成测试拦截 `127.0.0.1:<listen>` |
| 非 A/AAAA 查询分类 (`is_allowed_dns_qtype_over_proxy`) | ✅ **逻辑已实装** | 有单元测试，待 UDP:53 DNS 劫持通道接入 |
| 配置导入导出 & Schema v2 迁移 | ✅ **已实装** | TOML / JSON 全量往返、`.ppx` 生成与解析、Clash YAML 规则导出 |
| Win32 真实网卡/进程/WorkingSet 内存读取 | ✅ **已实装** | `GetAdaptersAddresses` / `EnumProcesses` / `GetProcessMemoryInfo` |
| `WinDivert` / `TUN (wintun+smoltcp)` / `WFP` / `DirectNIC` / `WinsockHook` | ⏳ **已预留接口** | 注册表工厂 + 能力矩阵 + `StubReady` 状态，待 Phase 2–3 接通数据面 |
| SOCKS5 UDP ASSOCIATE 转发 | ⏳ **待实装** | 配置字段已就绪，TCP 已通、UDP ASSOCIATE 待补齐 |
| 开机自启动写入系统 & 托盘最小化 | ⏳ **已预留接口** | `PlatformHooks` 跨平台抽象与 Schema 已就绪，待 Phase 5 接系统 API |

---

## 2. 当前已知问题清单

1. **窗口图标与高级表单弹窗**：规则页支持增删/调优/进程一键绑定，但尚无手填域名与 CIDR 的图形化弹窗表单（当前可通过导出/剪贴板导入 TOML 精确编辑）。
2. **Proxifier `.ppx` 兼容性**：当前 `.ppx` 解析与生成覆盖核心 `<ProxyList>` 与 `<RuleList>` 字段，尚未对照 Proxifier 官方完整 XSD 做严格边界校验；Clash YAML 目前仅支持导出（不支持直接导入完整节点）。
3. **79 MB GUI WorkingSet**：开启原生 Direct3D 界面时工作集内存约 ~79 MB（属正常 GPU 桌面框架区间），尚未实现托盘常驻时销毁/隐藏窗口以进一步释放显存与内存。
4. **内核驱动与反作弊限制**：`WinDivert.sys` 会触发内核反作弊告警；WFP Callout 商业分发需要 EV/WHQL 代码签名。

---

## 3. 分阶段 TODO 路线图

- **Phase 1（已完成 ✅）**：单进程融合、最小模块化 UI 组件库、`CLAUDE.md` 与 `/docs` 索引、配置迁移、真实 Mixed TCP 转发与 `LoopGuard` 环回集成测试。
- **Phase 2（下一步核心）**：
  - [ ] 补齐 `MixedInbound` 的 **SOCKS5 UDP ASSOCIATE** 与真实上游节点测速探针
  - [ ] 实装 `WinDivertEngine`（`SOCKET/FLOW` PID 缓存 + `NETWORK` 重定向 + 自动排除 `xray.exe`/`mihomo.exe`）
  - [ ] 实装 `TunEngine`（`wintun` + `smoltcp` + UDP NAT + DNS 53 劫持接入 `FakeIpPool` & `is_allowed_dns_qtype_over_proxy`）
- **Phase 3（不断链与原生防火墙）**：
  - [ ] 实装 `DirectNicEngine`（`CreateIpForwardEntry2` 路由管理 + `IP_UNICAST_IF` 不断链验证）
  - [ ] 实装 `WfpFirewallEngine`（`FwpmEngineOpen0` / `FwpmFilterAdd0` 零驱动进程隔离）
  - [ ] 规划独立 WDK Callout 驱动与可选 `WinsockHook` DLL
- **Phase 4（协议扩展与生态互通）**：
  - [ ] 完善 Proxifier `.ppx` 全字段校验 & Clash YAML 完整导入
  - [ ] 接入 GeoIP / GeoSite (MMDB) 与 Shadowsocks / VLESS 出站适配器
- **Phase 5（系统托盘、弹窗表单与跨平台）**：
  - [ ] 实现 Windows 系统托盘图标与关闭窗口释放 GPU 资源
  - [ ] 在 `PlatformHooks` 中落盘 Windows Run / macOS LaunchAgents / Linux XDG 自启动
  - [ ] 推进 macOS (`utun`/`pf`) 与 Linux (`eBPF`/`nftables`) 实际后端
