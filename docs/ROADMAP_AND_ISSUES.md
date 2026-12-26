# 未完成事项与验收计划

[文档索引](INDEX.md) · [需求与分工](REQUIREMENTS.md) · [已验基线与复现方法](TESTING.md)

本页统一跟踪待办。最新主分支基线为 `caaa863`（`main`）。[第二阶段执行计划](archive/NEXT_PHASE_PLAN.md)为历史阶段记录。下列优先级和补测样本量为建议。勾选时附上提交号、环境和结果。驱动与系统写入仅在获授权的环境验证。

## 当前进度

最新 `caaa863` 的本地测试、远端检查与修复记录见[同步验证](TESTING.md#main-caaa863-同步验证与审计收口2026-12-21)；0.01 的历史复核见[本轮验收](TESTING.md#版本-001-本地验收)。下方历史任务的旧版测试数量只对应原批次。当前还需 Apple SDK、签名和授权设备验收 macOS 桌面、系统扩展及网络操作。Linux 还需 ARM64 原生桌面、原生 Wayland 和具备相应权限的隔离机验证。本次没有执行安装、上传、远程工作流或发布；仅重跑已失败的远端检查任务，未启动新的远程工作流。

| 需求 | 已有证据 | 仍缺什么 |
| --- | --- | --- |
| R1 启停、R2 规则 | 端口冲突与回滚、同端口切换、规则快照及不计命中的预览已测。`8ab1e31` 修复多地址探测本地拒绝误计为已测。`134ee04` 与 `8b35558` 分离配置版本并加入后台命令，`9c955f9` 通过受控排队与关闭测试 | 其余页面后台提交、映射地址试算与实际入口差异、协议兼容与探测有效期、多应用并发和持续重载 |
| R3 转发、R4 防护 | 本机 HTTP CONNECT、SOCKS5 TCP/UDP、自连、重复 DNS、类型过滤、默认 `FollowRules` UDP/QUIC 与 `FlClash`/`v2rayN`/`svchost.exe:53` 运行时自动旁路已测；`caaa863` 补齐 UDP 地址族校验与失败原因分类 | 真实上游、不同解析路径与本地代理共存验证 |
| R5 应用与出口 | Windows 回环/非回环 TCP (`SYN_SENT\|ESTAB`) 与 UDP 进程归属、Linux `/proc` TCP/UDP 归属、跨平台套接字绑定、独立 `DirectNic` 引擎与失效接口拒绝已测 | 真实双网卡出口与不依赖本进程中继的独立网卡路径 |
| R6 用量、R7 配置 | 回显字节、直连隐私、账本恢复、旧配置迁移和 PPX/YAML 子集样本已测；PPX 现按规则逐条导入并给出报告 | 长时间压力、真实剪贴板、第三方版本互操作 |
| R8 窗口、R9 性能 | 侧栏现有 9 项（含独立端口和小工具）、焦点轮廓残留修复、空规则引导页、总览 TCP/UDP 与拓扑流、设置 10 MiB 纯内存实时日志子页签均已通过 Release 实窗 11 截图验收；`caaa863` 另修窄窗表格、读屏名称与实时图表内存增长 | `caaa863` 改动的实窗截图、实体键盘、负载恢复、高 DPI、多屏与端到端保存延迟待验 |
| R10 按需构建 | 手动工作流通过本地静态检查，Windows Release 已在本机构建 | 远程两种模式及下载验收，未公开发布 |
| R11 系统代理 | 通过内存模拟验证回环地址限制、切换、失败回滚、重试及他人接管后的保护。旧 PAC URL 已移除 | Windows、GNOME、KDE 以及 macOS 多网络服务的实际写入和恢复 |
| R12 语言、R13 安全诊断 | 已外部化为 `en`、`zh-CN`、`zh-TW`、`ja-JP` 4 套 JSON 语言包并支持运行时外部扩展包与逐键英文保底；桌面 277/277 + 核心 93/93 + 引擎 79/79 全部通过，并通过 Release 实窗 28 张截图视觉复核；本地控制通道 IPC（`PF52xx`）、`--ipc-status` 与远程控制窗口已实现并通过 Windows 单元与回环测试 | 输入法组合输入、真实系统显示语言切换后重启、真实未捕获崩溃现场触发设置页 `PF9000` 计数展示、跨会话 Session 0 `--service` 与交互桌面联调、Unix 真机运行控制通道测试 |

## P0 · 对外提供构建前复核

新配置默认选择 TUN，打开桌面时默认不启动监听。独立端口与系统代理需要显式启用，旧 Mixed 配置仍兼容，已移除手动 PAC URL。以[当前引擎矩阵](ENGINES_AND_ROUTING.md)为准。Linux 曾在隔离网络命名空间验证 TUN、nftables 与 eBPF。本轮修改后的 nftables 清理路径用内存模拟验证，仍需在隔离机复验。macOS pf、Network Extension 和 Windows WFP 内核重定向仍为实验功能。Windows 的真实驱动和防火墙接管需要独立验收。

- [x] **语言切换（R12，桌面与运行时）**。已完成 `en`、`zh-CN`、`zh-TW`、`ja-JP` 外部化 JSON 包与外部目录扩展包支持（含 `zh-TW` 全量繁简校对与 `_meta`/`meta` 显示名称），并于 Release 构建复核 4 语种及外部 `fr-EXT` 包的实时渲染。仍未做输入法组合输入与切换 Windows 系统显示语言后重启。
- [x] **错误与日志（R13，运行时与配置验证）**。分别核对屏显、标准错误和本机文件。检查错误码、并发与轮转、调整留存和清理确认、目录不可用及隔离子进程 panic。确认清理不影响账本、配置或无关文件。
- [ ] **手动工作流（R10，集成与发布）**。获得运行授权后，在同一候选版本分别选择 `test` 和 `build`。核对三平台无窗口和原生桌面任务。`test` 无制品，`build` 仅全部通过后上传 Windows 制品。下载、解压、记录校验值并在干净环境启动。公开发布、签名与更新渠道另行决定。
- [ ] **真实客户端及出口（R3、R5、R11，平台与引擎）**。准备受控双网卡设备、回显服务器和支持显式 HTTP / SOCKS5 代理的客户端。记录进程归属、IPv4/IPv6 直连和到代理的 TCP/UDP 实际源地址。断开指定接口后新连接不得改走其他接口。核实客户端使用系统代理、切换端口及还原后的行为。
- [ ] **配置互操作（R7、R8，配置与桌面）**。用隔离账户、脱敏样本和写明版本的 Proxifier、Mihomo 客户端双向交换[路由子集](ARCHITECTURE.md)。核对默认动作、优先级、节点重排后的用量归属及预览取消。不能等价表达的配置须明确拒绝，失败不覆盖原件或剪贴板。另用虚构的自由文本核对原生导出和预览的敏感字段，分享前人工复查。

## P1 · 补足现有路径的验证

平台可并行准备 [WFP 过滤评审](archive/NEXT_PHASE_PLAN.md)，说明隔离 Windows 11 设备、授权、服务、签名、冲突与失败回滚的前置条件。此阶段只审核方案，实施和驱动另行立项。

- [ ] **解析与防环（R4，防护与引擎）**。准备 Xray、Mihomo 和可控解析器，分别观察目标、上游和系统 DNS 的路径。区分正常重试与递归，核对 TCP/UDP 53 的跨协议重复问题、非 A/AAAA 策略和退出恢复，记录误报与漏报。DoH、DoT 和上游内部解析不可据此判定。
- [ ] **并发与恢复（R1、R2、R6、R7，运行时与统计）**。保留多地址回环回归，独立核对自适应候选、未知和过期结果对显式直连回退的影响。另审[映射地址试算](ENGINES_AND_ROUTING.md)，TCP、UDP 分别比较 `::ffff:127.0.0.1`、`127.0.0.1` 与 `::1`，保持命中和版本不变。固定流量和规则集，连续运行至少 1 小时，穿插配置更新、节点变更、断开与重启。核对新旧连接策略、端口释放、活动数回落、累计量不重算，并记录强制退出时未保存的字节差额。用较宽松的旧配置备份核对主件损坏后的监听、默认动作和隐私提示，验证关闭明细不清除历史账本、最终保存失败可重试。
- [ ] **交互和资源（R6、R8、R9，桌面与性能验证）**。按[桌面改版方案](archive/NEXT_PHASE_PLAN.md)检查两种尺寸和主题、编辑上下文、焦点、确认与草稿恢复。复验 B1b 空态先确认监听、`<其他>` 不串同名节点。B2a 保留筛选、隐私、快照与日志上限回归，观察切换日志时偶发的纯色采集帧。B2b 检查草稿按规则 ID 保留、输入错误可修正、离页不接收旧进程结果。窄窗按钮聚焦时曾出现定向 PageDown 不滚动，需实体键盘复测。复用旧版条件，在总览和连接页之间切换至少 20 次，记录点击至目标页首次确认绘制的 p50、p95、最大值及采集开销。另测后台提交、重复操作和退出竞争，分列磁盘和新规则生效耗时。对比空闲和负载后的工作集、私有工作集与恢复趋势。
- [ ] **缩放与多屏（R8，桌面）**。准备不同缩放比例的双显示器，跨屏拖动并断开一屏后重开窗口。核对两种主题、中文输入、长路径、弹窗位置、最小尺寸及滚动区域，确认所有操作仍可触达。
- [ ] **跨平台（R1、R5、R8，平台与集成）**。在 Linux、macOS 原生环境分别执行无窗口测试和启停，再评估桌面依赖与分发。验证无权限、进程归属未知和网卡绑定不可用时的明确提示，不将交叉编译等同于运行支持。

## P2 · 未实现，先评审再立项

- [x] **凭据与 TLS（R3、R7，配置与引擎）**。上游协议、认证与 TLS（SOCKS5 RFC 1929、SOCKS4/4a、HTTP Basic、HTTPS `rustls` 校验与默认关闭的 `tls_skip_verify` 警告、Shadowsocks AEAD TCP/UDP、多协议链、节点编辑器与 4 语言文案、Clash/PPX 双向映射及回环模拟测试）以及配置文件静态加密（下条）均已落地，见[本轮记录](TESTING.md)。仍待补：针对真实第三方 HTTPS、Shadowsocks 服务器的实测与操作系统凭据库集成。
- [x] **配置文件加密（R7，配置）**。已实现基于版本化信封（魔法头 `PFENC\0` + 文件头内 Argon2id 参数 + HKDF-SHA256 每文件随机盐子密钥 + XChaCha20-Poly1305 192 位随机 nonce 与整头 AAD）的静态加密存储，覆盖 `config.toml`、`config.toml.bak` 与 `profiles/*.toml(.bak)`，派生会话密钥仅存内存并 `zeroize`。支持桌面启动解锁门、设置页启用/更改口令/停用（含原子暂存、写前解密自检与失败回滚）、导出/复制明文前二次确认，以及无头/服务模式 `PROXYFILTER_PASSPHRASE_FILE`（与 `--headless` 交互 TTY 提示、`--service` 强制文件与 `PF1040`–`PF1048` 错误码）。仍未覆盖：真机桌面解锁窗口视觉截图复核与管理员 SCM 下配合口令文件启动。
- [x] **托盘与恢复（R1、R8，桌面与运行时）**。已在 [托盘模块](../crates/proxyfilter/src/tray/mod.rs)、[lifecycle.rs](../crates/proxyfilter/src/ui/lifecycle.rs) 与 [main.rs](../crates/proxyfilter/src/main.rs) 落地关闭最小化托盘、内存裁剪、DPI 自适应多状态托盘图标、`TaskbarCreated` 壳重启自动恢复、同数据目录二次启动唤醒已有窗口及退出释放端口。最新同进程 Release 实测（随机端口持续 HTTP CONNECT 回显）：关窗前 WS `71.48 MB` → 托盘隐藏 WS `3.36 MB`（转发持续）→ 同目录唤醒恢复 WS `26.09 MB`（转发持续）→ 托盘退出返回 0 并立即释放监听端口。仍缺真实 `explorer.exe` 进程重启的手动桌面操作记录。
- [ ] **系统集成（R1、R11，平台）**。登录自启、服务及系统代理写入分别审批。依赖明确授权和变更前状态记录。验收取消、权限拒绝、异常终止、卸载及还原，不覆盖用户后续修改。保存偏好和手动 PAC 均不算系统接管。
- [ ] **TUN 与 DNS（R3、R4，网络后端）**。TUN 数据面（Linux 策略路由 + `SO_MARK`、macOS `IP_BOUND_IF`、Windows `OutboundGuard::WindowsUnicastIf` + TCP/UDP 进程归属 + SOCKS5 `UDP ASSOCIATE` fail-closed + TCP 背压）已在代码与模拟/回环单测落地，macOS 26.2 实机已验证直连与逐应用归属，Linux 在隔离网络命名空间实测了五种模式的真实出口（见[Linux 数据面实测](TESTING.md#linux-数据面实测)）；仍缺 Windows 管理员 `wintun.dll` 实机抓包、TUN IPv6 数据面实测（Linux 测试内核未开 IPv6）、休眠恢复、异常退出路由还原及内置 DNS/FakeIP 的真机验证（应答、还原域名、失败即关闭已在单元与回环测试落地，见[内置 DNS 与 FakeIP](ADVANCED_PROTECTION.md#内置-dns-与-fakeip)；尚无 Windows/macOS/Linux 真实 TUN 抓包下的端到端验证）。
- [ ] **WFP 与 WinDivert（R3、R5，Windows 平台）**。零驱动 L7 WFP 动态会话与 L8 WinDivert TCP/UDP 双栈 NAT（含 `self_pid` 豁免与 `LoopGuard` DNS 检查）已在代码层落地，仍缺隔离测试机上的管理员实机权限、签名/HVCI 冲突、启动失败与退出清理验收。`WinsockHook` 已从引擎枚举移除；L6 `WfpCalloutRedirect` 见下一条。
- [x] **Linux 按程序重定向（R5，Linux 引擎）**。`NftRedirect`（TCP `redirect` + UDP `TPROXY`）和 `EbpfRedirect`（cgroup `connect`/`sendmsg`/`recvmsg` 钩子）已实装，并用 [redirect-test.sh](../scripts/netns/redirect-test.sh) 在隔离网络命名空间验证了 TCP、UDP 回包来源、按程序拦截、热替换规则、停止后完全还原和二次启动。[出口实测](../crates/proxyfilter-engine/tests/route_exits.rs)另核对每条规则的实际出口（直连、代理 A/B、链、第二块网卡、拦截），PR 检查里自动运行。仍缺真机的 IPv6（测试内核未开 IPv6）、Docker 等改写防火墙的软件共存和长时间运行。
- [ ] **macOS 按程序接管（R5，macOS 引擎）**。`PfRedirect`（只管 TCP，`DIOCNATLOOK` 取原目的地）与 `NetworkExtension`（TCP + UDP，回环桥接带令牌和进程号）的 Rust 部分已完成并通过两种芯片的交叉编译和桥接单测；[Swift 系统扩展、启动器与打包签名公证脚本](../macos/NetworkExtension/README.md)已写好但本环境没有 Xcode，未编译。需要：Apple Developer Program 账号、Developer ID 证书、Network Extension 与 System Extension 权限的描述文件、公证；然后在 macOS 11+ 真机上验证首次允许、TCP/UDP、按程序拦截、停止与卸载。
- [ ] **Windows WFP 内核重定向（R5，Windows 引擎）**。[驱动源码、INF、WDK 工程与打包脚本](../windows/wfp-redirect/README.md)和用户态对接已完成，Rust 部分通过 Windows 交叉编译；驱动本身本环境无 WDK，未编译。需要：在 Windows 测试机开测试签名编译加载、Driver Verifier 与内存完整性下运行；正式分发需 EV 代码签名证书和 Partner Center 认证签名。只管 TCP。
- [ ] **独立网卡路径（R5，平台与路由）**。L4 独立 `DirectNic` 引擎已按套接字级绑定实装，并新增默认关闭的本机开关 `independent_nic_path`（[`independent_nic`](../crates/proxyfilter-engine/src/independent_nic/mod.rs)、四语种 `directnic` 状态标签与引擎页开关）：Linux 实现 cgroup v2 + `nftables`（`CONFIG_NFT_SOCKET` 缺失或 `nft` 不可用时回退 `iptables`/`ip6tables -m cgroup --path`）+ 独立号段 `fwmark`/`table`/`pref` + 精确回滚与崩溃残留清理，WSL2 6.18.58 隔离双 veth `netns` 已验证 IPv4/IPv6 `iptables -m cgroup` 回退路径与源地址改写及清理；macOS `pf` 锚点仅支持目的/端口/协议（按程序规则如实报 `Unsupported`）；Windows 无可靠无驱动方案（如实报 `Unsupported` 并保留中转路径）。仍缺：真实双物理网卡长连接出口保持与程序退出测试、`CONFIG_NFT_SOCKET=y` 内核下 `nft` 实机运行、systemd cgroup 委派与严格 `rp_filter` 场景、macOS `pf` 实机、以及规则模型/界面暴露 UID 条件（策略层渲染已就绪）。

## 已知风险与排查

- [后台命令](ARCHITECTURE.md)与原生 DNS 解析共享阻塞线程。解析超时后底层任务可能仍在运行，长期占满线程池会延迟已受理命令和关闭。没有固定退出时限。最后一次账本写入失败时保持关闭状态和目录锁，允许重试。
- 看不到流量时先确认应用已接入回环监听，再检查直连明细开关和中间进程。默认动作是直连。仅对交给 Mixed 的请求执行规则。
- 进程归属受权限和查询时机影响。交给上游解析的域名没有本地目标 IP，无法直接匹配远端 CIDR。节点 TCP 可达也不代表协议握手或 UDP 可用。
- [防环检测](ADVANCED_PROTECTION.md)依据可见端点和频率，不能保证发现所有递归或 DNS 泄漏。当前[指定网卡动作](ENGINES_AND_ROUTING.md)仍经本进程转发，停止或退出会断开中继连接。不承诺所有应用兼容、所有场景低于 100 毫秒或固定内存占用。
