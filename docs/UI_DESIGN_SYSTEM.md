# 桌面界面与组件复用

[文档索引](INDEX.md) · [开发规范](../CLAUDE.md) · [验证方法](TESTING.md)

## 选型

[工作区](../Cargo.toml)锁定 `gpui-kit = 0.8.1`，启用 `gpui-fast`、`component` 和 `assets`。在 Rust 进程内组织窗口、控件和资源，无需单独的 Web 前端进程。桌面功能与无窗口运行共用同一套模型和运行时。升级时先在目标工具链上编译并验证输入、字体、图表和主题，不能由库支持的平台推断本应用已通过验收。

## 窗口布局和两套主题

[窗口外壳](../crates/proxyfiter/src/ui/shell.rs)只构建当前页，页头与正文独立。页头显示实际模式、运行状态、监听地址、“仅处理接入代理的流量”和未命中动作。点击地址进入监听设置。自适应代理要区分是否允许回退直连，避免在全局页头暴露节点和网卡标识。[侧栏](../crates/proxyfiter/src/ui/shell/sidebar.rs)按监控、分流、系统分组，每个导航目标只出现一次。给按钮设置焦点顺序和可访问名称，选中态同时使用文字和底色。

| 复用入口 | 约定 |
| --- | --- |
| [尺寸](../crates/proxyfiter/src/ui/tokens.rs) | 以逻辑像素计。视口宽度低于 1000 时侧栏由 184 缩至 144，正文边距由 20 缩至 12。正文 14、辅助 12、标题 18。卡片、子卡片、行圆角分别为 10、8、6。长提示区域最高 84，超出后单独滚动 |
| [调色板](../crates/proxyfiter/src/ui/palette.rs) | Windows 11 中性令牌，深浅各一套。画布 `#f3f3f3`／`#202020`，侧栏 `#f9f9f9`／`#262626`，卡片 `#fcfcfc`／`#282828`，选中块 `#ffffff`／`#3b3b3b`，轨道 `#edeeee`／`#212121`，主文字 `#1b1c22`／`#f1f2f6`，主色 `#0067c0`／`#4cc2ff`。页面只读语义色，不复制这些常量 |
| 主题切换 | `Theme::change` 会恢复库默认值，随后调用 `palette::apply` 统一设置控件颜色、圆角与焦点环。不要每帧改全局主题。Argus 的同类做法与剩余项见[界面风格研究](STYLE_STUDY_AND_REMAINING_WORK.md) |
| 对比度 | 小字对比度测试下限 4.5∶1。区分错误文字、按钮背景和选中态，主操作、危险操作分别核对常态、悬停、按下。静态颜色测试后还要检查实窗焦点、禁用态和遮挡 |

[滚动容器](../crates/proxyfiter/src/ui/shell/scroll.rs)为每个导航目标保存独立的 `ScrollHandle`。首次进入从顶部开始，返回时恢复原位置。单靠内部元素 ID 无法保证 GPUI 跨页恢复。侧栏、正文与提示区分别滚动，采样刷新不能重置位置或输入草稿。

[处理中的视图](../crates/proxyfiter/src/ui/shell/busy.rs)替代普通页头、正文和滚动容器，保留侧栏与主题切换。核心仍工作或窗口尚未收到结果时，[定时刷新](../crates/proxyfiter/src/ui/mod.rs)仅通知重绘，不读取可能阻塞的诊断或遥测快照。后台计量继续。响应旧按钮前还须单独核对来源和版本，不能依赖页面已隐藏。

[总览](../crates/proxyfiter/src/ui/views/overview.rs)在宽窗使用 24 逻辑像素指标字和 288 逻辑像素宽的右侧累计区。紧凑布局改为 20 逻辑像素指标字，累计区移到趋势图下方。实时速率、采样趋势、累计字节分别标注，样本少于两次或没有转发时显示具体原因。`<其他>` 汇总项优先识别为合并统计，不反查同名节点。

## 连接记录的显示约定

- [列表与筛选](../crates/proxyfiter/src/ui/views/connections.rs)只用当前快照。协议选择存在窗口中，详情仅保留记录 ID，不复制一份历史记录。当前记录离开快照后收起。协议筛选、切页和刷新时的行为按[验收计划](NEXT_PHASE_PLAN.md)复核。
- [表格](../crates/proxyfiter/src/ui/views/connections/table.rs)在紧凑布局合并“应用 / 目标”和“协议 / 结果”。详情显示已记录的文本字段，每项最多 512 字节。持续时长与建立耗时分列。建立耗时为零时提示“未记录或不足 1 ms”。无具体失败原因时不从规则名猜测。
- [显示函数](../crates/proxyfiter/src/ui/views/connections/display.rs)统一处理未知进程、IPv6 端点和指定网卡直连的动作文字。只隐藏该动作携带的接口 ID，不改底层记录、不整行替换。文本日志仅在打开时生成。规则名、目标和自填文字仍可能含敏感内容，分享前需复查。

## 规则列表、草稿与试算

- [列表模型](../crates/proxyfiter/src/ui/views/rules/model.rs)按优先级从高到低稳定排序，不改配置中的存储顺序。每页最多 12 项。[规则页](../crates/proxyfiter/src/ui/views/rules.rs)在宽窗保留已保存列表，窄窗显示当前列表摘要。切换筛选不能改变草稿的动作。
- 返回列表只收起草稿，保留输入与独立的滚动位置。成功保存或明确确认放弃才结束编辑。使用[字段校验](../crates/proxyfiter/src/ui/rule_draft/validation.rs)定位输入错误，不能因改动其他字段拆分旧规则中的分号路径。
- [进程候选](../crates/proxyfiter/src/ui/views/rules/picker.rs)一次只读取一批，至多暂存 2,048 对名称与 PID。过滤无法当作单项使用的名称。收起、离页或打开草稿使旧结果失效，不能在后台任务返回时重新显示。选择写入名称，不按 PID 匹配。
- [窗口试算](../crates/proxyfiter/src/ui/views/rules/decision.rs)只看已保存规则。完整路径仅用作匹配输入，结果展示文件名并复用[动作显示函数](../crates/proxyfiter/src/format.rs)。映射地址和 Unicode 主机名的接入限制见[引擎与分流](ENGINES_AND_ROUTING.md)。

## 新建页面

0. 所有可见文字、输入提示和无障碍名称先接入 [i18n 目录](../crates/proxyfiter/src/i18n/)，禁止直接写字面量；持久结果保存结构并按当前语言渲染。详见[本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md)。
1. 在[视图目录](../crates/proxyfiter/src/ui/views/)按任务拆页，由[窗口外壳](../crates/proxyfiter/src/ui/shell.rs)管理导航和紧凑布局，[窗口入口](../crates/proxyfiter/src/ui/mod.rs)维护共享状态。表单、列表、对话框可继续拆为子模块。
2. 先找[尺寸令牌](../crates/proxyfiter/src/ui/tokens.rs)和[公共组件](../crates/proxyfiter/src/ui/components.rs)。重复的圆角、侧栏宽度、图表尺寸、间距和行数限制应集中定义。新交互优先复用已有按钮、输入框、开关和标签。
3. 卡片用 `card` / `subcard`，分组用 `section_header`，指标用 `kpi_card`，同组指标之间用 `vertical_rule`，开关用 `setting_switch_row`。`stage_tag` 表示实现阶段，`engine_status_tag` 表示当前状态。两者不能互相代替。
4. 使用[共享格式化函数](../crates/proxyfiter/src/format.rs)统一大小与速率。明确单位、采样时段和统计范围。空数据、未知与真实零值分别呈现。不能用虚构流量填图。

## 交互验收

- 编辑保留草稿，保存前验证，失败按当前语言给出具体且安全的原因。导入先给出不含凭据的摘要，确认后应用。取消不得影响运行中配置。
- 系统能力不可用时禁用操作或说明限制。保存偏好与已写入系统分开显示。TCP 连接耗时不能标为带宽、代理握手成功或目的站可达。
- 用中英文分别检查宽窄布局、浅深主题、缩放、长进程路径与空表。英文长按钮应换行或调整分组，不能挤掉输入区域。图标配文字或提示，错误不能仅靠颜色区分。滚动后仍能触达确认和取消。截图只截测试窗口并用虚构的非敏感输入。
- 窗口模式、无窗口模式和发行文件大小各自测量。工作集受 GPU 后端、缓存、系统与负载影响，记录条件，不写固定内存承诺。
