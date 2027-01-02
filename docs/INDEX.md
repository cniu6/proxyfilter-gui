# ProxyFilterGUI 文档索引

## 安装和使用

| 想了解什么 | 从这里开始 |
| --- | --- |
| 首次构建、启动、使用本地代理 | [项目说明](../README.md) |
| macOS Network Extension 打包、签名、公证与首次允许 | [macOS 系统扩展](../macos/NetworkExtension/README.md) |
| 移除 WFP 内核重定向与进程注入的原因与盘点 | [引擎清理记录](ENGINE_CLEANUP_2026-12.md) |
| 每个系统下载哪个文件、怎么安装、macOS 未签名时怎么打开 | [下载与安装](INSTALL.md) |
| 键盘与读屏操作、正式版检查、代理、安装与回退 | [更新与无障碍](UPDATES_AND_ACCESSIBILITY.md) |
| 让 Agent 从帮助发现参数、隔离运行 CLI | [随包使用指南](../agent-readme.md) |

## 功能说明

| 想了解什么 | 从这里开始 |
| --- | --- |
| L1–L8 引擎边界、默认 TUN 不开端口、Full-Cone NAT 与 PMTUD、各系统按程序重定向、Mixed 独立入口、路由规则、单会话热重载与进程/网卡归属 | [引擎与分流](ENGINES_AND_ROUTING.md) |
| 规则页、配置弹窗、选择程序弹窗（窗口定位、子程序、文件夹）、连接/网卡选择器与规则表格 | [规则页与配置档案](RULES_PAGE.md) |
| 多个代理入口、客户端白名单、监听与出口网卡、系统代理 | [独立代理端口](PROXY_PORTS.md) |
| 代理链（节点嵌套）：链模型、逐跳握手、测速、界面与导入导出取舍 | [代理链方案](PROXY_CHAIN.md) |
| VPN 节点（L2TP、PPTP）：协议范围、链里的限制、验证范围 | [VPN 节点](VPN_NODES.md) |
| GeoSite、GeoIP 和订阅列表：写法、下载、校验与限制 | [规则数据集合](RULE_SETS.md) |
| 批量刷新、分组、排序、删除及复制 | [节点操作](NODE_BATCH.md) · [规则与连接](TABLE_BATCH.md) |
| 小工具标签、域名解析与端口检测 | [小工具](QUICK_TOOLS.md) |
| 哪个程序占用了端口 | [端口占用](PORT_LOOKUP.md) |
| 多网卡已保存网络、优先级和自动连接 | [无线网络](WIFI.md) |
| 公网归属、节点服务器地址、双栈出口与缓存 | [IP 信息](IP_INFO.md) |
| 系统级 IPv6 分流与路由撤销 | [IPv6 TUN](IPV6_TUN.md) |
| 各项开关在哪些引擎生效、UDP:443 策略与 WFP 伴随边界、FakeIP 绕过与对冲、本机代理内核自动绕过、并发连接上限、怎样排查 DNS 循环 | [防护边界](ADVANCED_PROTECTION.md) |
| 磨砂材质、三态主题、三端自绘窗口外框、动效与控件体系 | [外观与主题](APPEARANCE_AND_THEME.md) |
| 语言如何选择、文案在哪、错误与崩溃怎样留存 | [本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md) |
| 内存实测、跨平台开机启动、首次引导、托盘服务与安装包 | [安装、开机启动与内存](INSTALL_STARTUP_AND_MEMORY.md) |

## 开发和打包

| 想了解什么 | 从这里开始 |
| --- | --- |
| 新功能在哪一层实现、哪些界面组件可复用 | [开发规范](../CLAUDE.md) · [桌面设计](UI_DESIGN_SYSTEM.md) |
| 目标用户、交付范围与责任划分 | [需求与分工](REQUIREMENTS.md) |
| 配置生命周期、热更新、用量统计 | [单进程架构](ARCHITECTURE.md) |
| Linux、macOS 的便携档案、更新文件和安装包 | [Unix 桌面打包](UNIX_PACKAGING.md) |
| 各版本发布页的说明（中文默认，英文折叠），发版时自动用作发布页正文 | [0.04](releases/v0.04.md) · [0.03](releases/v0.03.md) · [0.02](releases/v0.02.md) · [0.01](releases/v0.01.md) |
| L1–L8 全层引擎技术调研、Win7–11/Linux/macOS 兼容矩阵与驱动边界 | [引擎调研与跨系统兼容](ENGINE_COMPATIBILITY_AND_IMPLEMENTATION.md) |

## 测试和验收

| 想了解什么 | 从这里开始 |
| --- | --- |
| 0.01 的修复、实测和待验证项 | [本轮验收](TESTING.md#版本-001-本地验收) · [Linux 实窗](R12_WINDOW_ACCEPTANCE.md#版本-001-实窗) |
| Linux 上每条规则实际从哪里出去、大量连接时有多快、怎样一条命令复测 | [Linux 数据面实测](TESTING.md#linux-数据面实测) |
| 最新 `caaa863` 同步验证、已验基线、如何复测、手动打包并下载 Windows 制品、PR 检查与分支保护 | [构建与验收](TESTING.md#main-caaa863-同步验证与审计收口2026-12-21) |
| 双语九页及 Linux/KDE 托盘的实窗结果与本轮修掉的界面问题 | [R12/R13 实窗验收](R12_WINDOW_ACCEPTANCE.md) |
| 哪些已做、哪些未做或待实测，下一步由谁验收 | [未完成事项与验收计划](ROADMAP_AND_ISSUES.md) · [长期审计清单](REAL_DEVICE_TESTING.md) |

## 调研和历史资料

| 想了解什么 | 从这里开始 |
| --- | --- |
| 选型依据、产品差异与用户工单 | [一手资料](REFERENCES.md) |
| Proxifier v4.14 静态分析、与历史 WFP 驱动对比及未来参考方案 | [Proxifier WFP 分析记录](archive/PROXIFIER_WFP_ANALYSIS.md) |
| 桌面改版、本地化和诊断怎么做、每批由谁交付 | [第二阶段执行计划](archive/NEXT_PHASE_PLAN.md) |
| 为什么像 Windows 11、Argus 做法与剩余工作 | [界面风格研究与剩余工作](archive/STYLE_STUDY_AND_REMAINING_WORK.md) |
| 逐项对照 Argus：它怎么做、我们原来怎样、现在怎样、哪些不做 | [Argus 界面对照表](archive/ARGUS_UI_REVIEW.md) |

## 代码入口

- [核心](../crates/proxyfilter-core/src/lib.rs) → [模型](../crates/proxyfilter-core/src/model.rs) · [规则](../crates/proxyfilter-core/src/rules.rs) · [配置](../crates/proxyfilter-core/src/config.rs) · [格式交换](../crates/proxyfilter-core/src/exchange.rs) · [统计](../crates/proxyfilter-core/src/telemetry.rs) · [配置档案](../crates/proxyfilter-core/src/profiles.rs)
- [引擎](../crates/proxyfilter-engine/src/lib.rs) → [注册表](../crates/proxyfilter-engine/src/registry.rs) · [兼容探测](../crates/proxyfilter-engine/src/os_compat.rs) · [Mixed](../crates/proxyfilter-engine/src/mixed.rs) · [系统代理](../crates/proxyfilter-engine/src/system_proxy.rs) · [TUN](../crates/proxyfilter-engine/src/tun.rs) · [WFP](../crates/proxyfilter-engine/src/wfp.rs) · [WinDivert](../crates/proxyfilter-engine/src/windivert_engine.rs) · [按程序重定向](../crates/proxyfilter-engine/src/redirect.rs) · [透明中转公共层](../crates/proxyfilter-engine/src/transparent.rs) · [防环](../crates/proxyfilter-engine/src/loop_guard.rs) · [进程](../crates/proxyfilter-engine/src/process.rs) · [Linux 进程](../crates/proxyfilter-engine/src/process/linux_procfs.rs) · [macOS 进程](../crates/proxyfilter-engine/src/process/macos_libproc.rs) · [网卡](../crates/proxyfilter-engine/src/nic.rs) · [平台](../crates/proxyfilter-engine/src/platform.rs) · [连接表](../crates/proxyfilter-engine/src/connections.rs)
- [应用](../crates/proxyfilter/src/main.rs) → [运行时](../crates/proxyfilter/src/core.rs) · [软件更新](../crates/proxyfilter/src/core/update.rs) · [桌面](../crates/proxyfilter/src/ui/mod.rs) · [导航](../crates/proxyfilter/src/ui/shell.rs) · [页面](../crates/proxyfilter/src/ui/views/) · [引擎页](../crates/proxyfilter/src/ui/views/engines.rs) · [按系统列模式](../crates/proxyfilter/src/ui/views/engines/platform.rs) · [规则页](../crates/proxyfilter/src/ui/views/rules.rs) · [配置弹窗](../crates/proxyfilter/src/ui/views/profiles/modal.rs) · [进程弹窗](../crates/proxyfilter/src/ui/views/rules/proc_modal.rs) · [共享组件](../crates/proxyfilter/src/ui/components.rs)

- [端口占用搜索、程序图标和桌面动效](UI_DESIGN_SYSTEM.md#端口占用搜索与动效)
