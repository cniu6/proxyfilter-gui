# ProxyFilterGUI 开发规范

人和自动化代理均遵守本规范。先读[需求与分工](docs/REQUIREMENTS.md)、[架构](docs/ARCHITECTURE.md)与[验证方法](docs/TESTING.md)。项目文档使用中文。用户可见的行为、限制、提示和错误同时提供简体中文与英文。修改已有功能时先补能复现问题的测试。

## 提交署名

人和代理提交时都只使用仓库配置中的 `user.name` 和 `user.email`。禁止在提交信息、正文或 trailer 中加入 `Co-Authored-By`、`Generated-By`、`Assisted-By` 等代理署名，也不要写 `claude`、`devin-ai-integration` 或任何 bot 身份。代理-generated 的代码归属仓库维护者，不单独署名；提交信息不写署名就能表达变更内容。发现已有机器人署名时，先报告范围，再按维护者授权清理。

## 保持边界，优先复用

采用 Rust 2021 工作区。Windows 默认产物为单进程 `proxyfilter.exe`，组合 Tokio 和 `gpui-kit = 1.1.0`（官方 GPUI 0.3.0；`gpui-pre`、`component`、`assets`、`x11`）。升级先检查[工作区清单](Cargo.toml)和锁文件，说明兼容性与回退方案。

| 位置 | 职责 | 禁止事项 |
| --- | --- | --- |
| [核心](crates/proxyfilter-core/src/lib.rs) | 模型、规则、格式交换、持久化、计量 | 引用桌面框架、驱动，或在规则匹配中联网 |
| [引擎](crates/proxyfilter-engine/src/lib.rs) | 监听与转发、防护、平台适配 | 引用 GPUI、硬编码备用出口、把预留项标成已运行 |
| [运行时](crates/proxyfilter/src/core.rs) | 协调配置、生命周期、采样与恢复 | 绕过校验，或把写盘失败报告为保存成功 |
| [桌面](crates/proxyfilter/src/ui/mod.rs) | 显示快照、维护编辑草稿、提交命令 | 直接写配置、操作系统、转发数据或阻塞渲染线程等待网络 |

- 一个模块只负责一种变化。页面按功能拆分，单文件建议不超过 250 行。先查[设计规范](docs/UI_DESIGN_SYSTEM.md)，复用尺寸、组件、格式化和表单校验。公开类型、trait 和函数写简短文档注释，解释关键边界。行内注释说明原因。
- 界面交互的硬性规则（全部写在[设计规范](docs/UI_DESIGN_SYSTEM.md)，改界面前先读）：有先后顺序的列表一律拖动排序，用 [`widgets::reorder`](crates/proxyfilter/src/ui/widgets/reorder.rs) 的行首六点握把、落点线和拖动预览，不放上移/下移按钮；控件只用 32 和 24 两档高度、文字 13；表格统一用紧凑表格；行内操作用带提示的小图标按钮，删除两步确认；颜色只读调色板语义色；所有可见文字走 i18n 目录。
- 新引擎实现 `TrafficEngine`，由 [EngineRegistry](crates/proxyfilter-engine/src/registry.rs) 创建。按实际通路标注 `stage()` 和 `capabilities()`，补启动失败、停止、重复绑定及回环端到端测试。枚举、依赖和编译开关均不能证明数据面可用。
- 操作系统能力放在[平台层](crates/proxyfilter-engine/src/platform.rs)，按目标条件编译。区分未知、不可用、已禁用和已启用。写入系统设置的功能必须有明确授权、撤销路径和独立验收。

## 双语与诊断

- 文案与错误码规则、验证边界见[本地化与诊断](docs/LOCALIZATION_AND_DIAGNOSTICS.md)。
- 按功能集中定义两种语言的文案和具名参数。先复用通用按钮、格式化与错误说明。持久显示的结果保留结构，按当前语言渲染。禁止通过替换中文或比较名称来判断动作、规则来源或错误类型。
- 配置键、协议、PAC、命令行参数和用户输入不翻译。切换语言不能重启监听、清空编辑或修改路由。除可见文字，还要验证输入提示、无障碍名称、组件菜单、异步结果、命令行与启动失败页。
- 说明原因和可采取的措施，用固定事件码关联本地诊断。禁止直接展示或记录错误链、配置片段或 panic 原文。诊断日志字段限 UTC 时间、版本、构建类型和事件码。更改留存和清理范围须测试损坏、过期、容量上限及无关文件不受影响。
- 实窗证据放在[实窗验收](docs/R12_WINDOW_ACCEPTANCE.md)与 `docs/acceptance/`；截图必须来自隔离目录与回环端口，不得包含真实配置、凭据或桌面其他窗口。未做的验收项写进“未覆盖”，不能用静态扫描或旧构建截图代替。

## 第三方许可

根目录 `THIRD-PARTY-NOTICES.txt` 由脚本生成，软件的“关于 → 第三方组件”和所有安装包都使用它。增删或升级依赖后运行 `python3 -I scripts/gen-third-party-notices.py` 并提交结果，PR 检查会用 `--check` 拦下过期文件。新增不是 Rust 库的组件（驱动、图标、字体、数据、安装器部件）时写进 [`third-party/components.toml`](third-party/components.toml)，并从来源处取许可原文。

## 不破坏用户配置与流量

1. 配置新增可选字段要有明确的兼容默认值。改变语义时更新版本和迁移逻辑，覆盖未标版本、历史版本、未来版本、损坏文件和备份恢复。拒绝不能安全解释的输入，禁止静默重置、覆盖原件或扩大匹配范围。
2. 解析、校验、预览、确认和生效分离。预览、剪贴板、日志、测试样本及截图不得泄露用户凭据或真实个人配置。更换监听器前验证候选资源，失败时报告保留或恢复的状态。
3. 规则与节点从同一快照读取。明确指定代理、阻断或接口的请求不能因错误改走默认直连。转发按成功写出的有效负载记账，避免重复累计。演示数据与真实统计隔离。
4. 设定并发、缓存、帧长度和超时上限。避免持锁跨越等待、回调或长耗时操作。释放 `DashMap` 引用后再遍历、计数或获取其他分片。取消、异常、停止也须释放套接字和活动计数。

## 交付检查

- 只提交职责范围内的变更。并行工作先约定接口与失败语义，统一更新锁文件。测试使用独立目录、回环地址和临时端口，不更改机器路由、DNS、系统代理、启动项或驱动。
- 提交前运行[本地检查](docs/TESTING.md)，记录提交号、系统、工具链、通过与未执行项。改动公开行为时同步更新[索引](docs/INDEX.md)和相关说明。性能数据需标明测量范围、样本和环境。
- [GitHub Actions](.github/workflows/ci.yml) 由手动 `workflow_dispatch`（必选 `mode` 为 `test`（默认）或 `build`）、推送到 `main` 或推送 `v*` 版本标签触发；PR 不触发。**发版全自动**：`main` 上的版本号还没发过且有 `docs/releases/v<版本>.md`（或推送版本标签）时，运行全部检查、打包六个目标的全部安装版和便携版（含 Linux AppImage）、在上一版上覆盖安装验证，全部通过后由 `publish` 任务直接发布为最新版，已安装的客户端随即能看到更新。合并版本号改动就是发版决定；其他推送在 `plan` 任务后结束。写权限只在 `publish` 任务和[发布说明同步](.github/workflows/release-notes.yml)里。未经明确授权不推送、不推标签、不启动远程工作流。另有分层只读 PR 检查（不打包、不发布）：[PR Check](.github/workflows/pr-check.yml)在 PR 向 `main` 提出或更新时仅跑单台 `ubuntu-latest` 的 `PR Quick (ubuntu-latest)`（纯文档/图片改动秒过），[PR Full Check](.github/workflows/pr-full.yml)仅在非草稿 PR 带 `run-ci` 标签、每晚定时或手动触发时运行跨平台无窗口与桌面检查；`main` 已启用分支保护（规则集 `Protect main`，见[构建与验收](docs/TESTING.md#分支保护与-pr-检查)）：禁止直接推送、强推和删除，需经 PR、1 个批准、必需检查通过且分支基于最新 `main` 才能合并，仓库管理员可绕过（合并本工作流改动后需同步将规则集必需检查切换为 `PR Quick (ubuntu-latest)`）。
