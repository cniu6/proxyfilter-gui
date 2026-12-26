# 界面语言、错误码与本地诊断

[文档索引](INDEX.md) · [需求 R12、R13](REQUIREMENTS.md) · [构建与验收](TESTING.md)

本页说明用户可见文字如何选择语言、失败如何变成可读说明，以及本机诊断文件的范围。所有用户可见文案必须保证英文兜底（“保底是英文”），任何语言或外部扩展包缺失条目均按键值级回退。

## 语言选择

| 设置 | 保存值 | 跟随系统时匹配的标签 |
| --- | --- | --- |
| 跟随系统（默认） | `language = "system"` | 按首个 UI 语言标签匹配下列内置语言，其余（含 `C`）回退英语 |
| 简体中文 | `zh-CN` | `zh`、`zh-CN`、`zh-Hans`、`zh-SG` |
| 繁體中文 | `zh-TW` | `zh-TW`、`zh-Hant`、`zh-HK`、`zh-MO` |
| English | `en` | `en*`（全量保底） |
| Español | `es` | `es*` |
| Deutsch | `de` | `de*` |
| 日本語 | `ja-JP` | `ja*` |
| 한국어 | `ko` | `ko*` |
| Français | `fr` | `fr*` |
| Русский | `ru` | `ru*` |
| Türkçe | `tr` | `tr*` |
| Português (Brasil) | `pt-BR` | `pt*`（含 `pt-PT`） |
| עברית | `he` | `he*`、`iw*` |
| Українська | `uk` | `uk*` |
| العربية | `ar` | `ar*` |
| 外部 JSON 语言包 | `ui_prefs.toml` 的 `custom_locale` | 读取 `<exe_dir>/locales/` 或 `<data_dir>/locales/` 下自定义 `<tag>.json` / `<tag>/*.json`，缺失条目逐键回退至 `en` |

西、德、韩、法、俄、土、葡、希伯来、乌克兰、阿拉伯语的译文是机器生成的，尚未经母语使用者校对。目录不支持复数变化，带数量的句子写成“名称: {count}”一类的形式。

## 从右往左的语言

希伯来语和阿拉伯语只做到文字方向正确，**界面布局不镜像**：侧栏仍在左边，行内控件顺序、对齐和图表方向与其它语言一致。

- 依赖库的方向固定为从左到右（`ui/appearance.rs` 的 `keep_left_to_right`），否则在希伯来语或阿拉伯语系统上只有依赖库自带的控件会被镜像。
- 内置目录里含右向字符的行在加载时包进 RLE … PDF，占位值包进 FSI … PDI，避免标点和“0 B”这类值错位。命令行文案，以及会写进用户配置的默认名称（`i18n::STORED_AS_DATA`）不加。
- 依赖库按显示顺序换行，长的右向段落会丢字或行序颠倒。可换行的说明文字要用 `ui/widgets/prose.rs` 的 `prose()` 渲染；从左到右的文字原样交给依赖库。
- Linux 上括号只有和旁边的文字用同一字体时才会正确镜像，所以这两种语言以 DejaVu Sans 为首选字体。

- 语言属于**设备本地偏好**，保存[偏好设置](../crates/proxyfilter-core/src/config/storage/preferences.rs)与[运行时](../crates/proxyfilter/src/core/preferences.rs)两张表，不进入路由配置 `config.toml`，因此切换语言不会改动、上传或重算任何规则、节点、默认动作和用量。
- 偏好文件损坏、版本不符或含未知字段时**不覆盖原件**，当次运行用内存默认值并记录 `PF2001`。保存失败记录 `PF2002`，过期日志清理失败记录 `PF2003`。
- 切换立即生效，不重启监听。已保存的草稿、输入框内容和滚动位置保留；异步结果按当前语言重新渲染，见下文“结果保留结构”。
- 命令行只读取**明确指定**的 `--data-dir` 中的偏好，`--help` 与参数错误因此也有正确语言。未指定目录时不打开用户真实档案，直接用系统语言判断。

## 文案放在哪里

| 位置 | 用途 |
| --- | --- |
| [locales/&lt;tag&gt;/](../crates/proxyfilter/locales/)（14 种） | 按功能划分 JSON 语言包，包含更新检查和无障碍标签。英文为全量兜底基准 |
| [i18n/mod.rs](../crates/proxyfilter/src/i18n/mod.rs) | 懒加载 `OnceLock` 多语种 JSON 目录、BCP-47 标签匹配、安全占位符渲染与逐键 `en` 保底 |
| [i18n/external.rs](../crates/proxyfilter/src/i18n/external.rs) | 运行时扫描 `<exe_dir>/locales` 与 `<data_dir>/locales`；支持目录型或单文件扩展包及 `_meta.name`/`meta.name`，限 256 KiB 且拒绝符号链接 |
| [i18n/](../crates/proxyfilter/src/i18n/) 各模块 | 按功能定义精简 `catalog!` 键与具名占位符列表，由编译/单测校验键完整度 |
| [problem/validation.rs](../crates/proxyfilter/src/problem/validation.rs) | 每个结构化错误对应一个说明和稳定事件码 |
| [core/notices.rs](../crates/proxyfilter/src/core/notices.rs) | 运行期提示（保存、回滚、日志、监听）的事件码 |
| [更新错误](../crates/proxyfilter/src/core/update.rs) | 更新检查、代理、下载与安装只保存 `PF5401` 到 `PF5408` 事件码。文案和进度按当前语言渲染，见[处理方法](UPDATES_AND_ACCESSIBILITY.md#验证与错误码) |

规则：

1. 用户填写的名称、路径、域名、CIDR、进程名、网卡 ID、节点地址一律按原文显示，不翻译、不进入文案表。
2. **禁止用替换中文或比较名称来判断动作、来源或错误类型**。动作、规则来源和错误原因都保留结构化枚举或在渲染时按类型分支。
3. 协议名、单位、品牌与输入示例（`UDP`、`ms`、`192.0.2.0/24`、`1–65535`、`ProxyFilter`）保持一致，由[目录自检](../crates/proxyfilter/src/i18n/tests.rs)显式列入例外，而不是放宽规则。
4. [源码扫描](../crates/proxyfilter/src/i18n/tests/literals.rs)会解析 `ui/`、`main.rs`、`core/cli.rs`、`format.rs`，发现硬编码中文或直接可见英文就使测试失败。新增页面或组件先接入目录再提交。
5. 每个目录的 `catalog_pairs_are_complete` 测试会校验 14 个内置 JSON 包键完整度、占位符对称性、空文案，以及 `en`/`zh-CN` 中不混入其它语种文本。

## 结果保留结构，按语言渲染

可长时间停留在界面上的结果不能保存已经拼好的字符串，否则切换语言后会看到旧语言。当前实现：

- 规则试算保存[结构化的 `Preview`](../crates/proxyfilter/src/ui/views/rules/decision.rs)（协议、进程、目标、端口、规则来源、动作），每次绘制时按当前语言渲染。
- 连接记录、日志、节点探测、诊断横幅、监听提示都保留枚举或事件码，在读取时转成文字。
- 节点探测结果保存为 `Observation::{Reachable, ChainReachable, Delay, ChainDelay, Failed}`，失败是稳定事件码而不是英文/中文句子。

## 错误如何到达用户

1. 校验和导入在[核心错误类型](../crates/proxyfilter-core/src/issue.rs)返回结构化 `Issue`，出错位置用一基的 `Position::{Node, Rule, Binding, Default}` 作为 `anyhow` 上下文保存。
2. 应用层[Problem::from_error](../crates/proxyfilter/src/problem.rs)只取 `Problem`、`Issue`、`Corrupt`、`io::ErrorKind` 和位置，映射为一句可操作说明加一个事件码，例如 `PF3012`（监听地址不是回环）、`PF3031`（引用的代理节点不存在）、`PF3001`（来自更新版本的文件）、`PF3003`（未知字段）、`PF6210`（Clash 末尾缺少 MATCH）、`PF6116`（PPX 根元素缺失）。
3. 无法识别的错误统一为 `PF0000` 与通用说明，绝不回显 `anyhow` 错误链、系统错误原文、地址、路径、配置片段或 panic 内容。识别只依据类型，不依据字符串。
4. 命令行失败只输出一行“说明 · 事件码”并以非零状态退出；窗口启动失败显示同样的说明、启动建议和事件码，不会创建可编辑的替代配置。

> [!IMPORTANT]
> 启动时清理上次残留规则（`PF1007`）或恢复系统代理的提示只是告知，横幅右侧可以关闭；引擎错误、端口降级等需要处理的诊断不能关闭。

> 保存动作有意保留上层上下文：端口预留失败为 `PF1016`，磁盘保存失败为 `PF1017`，停止/启动/回滚失败各自有码。这些是用户需要知道“旧配置仍然生效”的场景，不能被更底层的通用错误覆盖。

## 本地诊断文件

- 运行期失败（核心操作、后台命令、引擎切换、软件更新）通过 `Journal::report` 同时记到两处：磁盘文件只写事件码；设置页的实时内存日志写事件码和固定说明，不含错误原文、地址或路径。启动时已处理的提示记为 `WARN`。用户发起的查询失败（节点测速、IP 查询、端口检测、出口检测、域名解析）只以 `WARN` 写进内存日志，不写磁盘。
- 位置：`<数据目录>\logs\`，Windows 默认 `%LOCALAPPDATA%\ProxyFilterGUI\logs\`。数据目录只允许一个活动实例，删除日志不影响配置和用量账本。
- 每个文件行格式为 UTC 时间、版本、构建类型和六位事件码，例如 `2026-12-17T14:00:58Z 0.01 debug PF3000`。不写错误全文、崩溃原文、凭据、地址、路径或流量内容。
- 普通错误与 panic 分两条通道；按 UTC 日和文件大小轮转，单文件约 1 MiB，两个通道合计上限约 8 MiB。超过留存天数（默认 14 天，可设 1–90 天）的文件会被清理。
- 只处理本程序自己命名的文件；符号链接、硬链接、非本程序命名的文件都不会被读取或删除。
- 日志目录不可用不会阻止转发，界面显示 `PF2005`。清理需要在设置页二次确认，确认状态在切页时失效。
- 设置页可调整留存天数并手动清理；清理失败为 `PF2004`。[UI 运行循环](../crates/proxyfilter/src/ui/mod.rs)在后台线程统计崩溃日志份数并展示在诊断卡片中。

## 依赖库自带界面的语言

窗口外壳、输入框右键菜单、下拉框空状态、搜索框、对话框按钮都来自锁定的 GPUI 组件库，语言由 `rust_i18n` 与 `set_locale` 驱动，本项目只负责同步当前语言（见上文“语言选择”）。

| 项目 | 结论 |
| --- | --- |
| 版本 | `gpui-base`、`gpui-component`、`gpui-kit`、`gpui-kit-assets` 均为 `1.1.0`，`rust-i18n 4.2.4`；组件库注册点为 `rust_i18n::i18n!("locales", fallback="en")` |
| 缺语言 | 依赖库没有德语、土耳其语、希伯来语目录，这三种语言下它自带的右键菜单等显示英文 |
| 可见菜单 | 输入框右键菜单（剪切/复制/粘贴/全选）、清空按钮、显示/隐藏密码、命令面板占位、列表与设置搜索框、分页、表格排序、对话框确定/取消均有中英对照，中文与英文文案互不混用 |
| 本项目未使用的组件 | `Combobox` 未使用，`Combobox.placeholder` 的键名大小写与库内 YAML 不一致，一旦启用会显示键名原文；复制按钮的 `Copy` 无障碍标签缺键。两者都是上游库缺陷，本项目不自行绕过，升级时一并复核 |

## 已执行的最新验证

- 全部工作区测试通过（桌面 `--all-targets` 449 项、无窗口 `--no-default-features` 242 项），包含 4 语种 JSON 键完整度、占位符一致、外部 JSON 目录/单文件包探测、超大文件/越界标签/符号链接拒绝单测。
- Release 构建下实窗截图验证（[VERIFY](TESTING.md#品牌图标json-多语言与-argus-视觉精修验证2026-12-15)）覆盖 `en`、`zh-CN`、`zh-TW`、`ja-JP` 与外部自定义包 `fr-EXT` 混合键值回退。

## 尚未验证

- 真实键盘与输入法组合输入、多屏跨 DPI、切换 Windows 系统显示语言后重启、新建节点/规则等全量写操作未在本轮现场执行。
- panic 留档只在隔离子进程验证，设置页崩溃计数展示待真实未捕获崩溃现场触发日志后复核。
- 远程 GitHub Actions 的 `test`/`build` 未运行。
