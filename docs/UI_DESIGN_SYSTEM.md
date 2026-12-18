# 桌面界面与组件复用

[文档索引](INDEX.md) · [开发规范](../CLAUDE.md) · [验证方法](TESTING.md)

## 选型

[工作区](../Cargo.toml)锁定 `gpui-kit = 0.8.1`，启用 `gpui-fast`、`component` 和 `assets`。在 Rust 进程内组织窗口、控件和资源，无需单独的 Web 前端进程。桌面功能与无窗口运行共用同一套模型和运行时。升级时先在目标工具链上编译并验证输入、字体、图表和主题，不能由库支持的平台推断本应用已通过验收。

## 窗口布局和两套主题

[窗口外壳](../crates/proxyfilter/src/ui/shell.rs)只构建当前页，页头与正文独立。页头显示实际模式、运行状态、监听地址、“仅处理接入代理的流量”和未命中动作。点击地址进入监听设置。自适应代理要区分是否允许回退直连，避免在全局页头暴露节点和网卡标识。[侧栏](../crates/proxyfilter/src/ui/shell/sidebar.rs)按监控、分流、系统分组，每个导航目标只出现一次。给按钮设置焦点顺序和可访问名称，选中态同时使用文字和底色。

| 复用入口 | 约定 |
| --- | --- |
| [尺寸](../crates/proxyfilter/src/ui/tokens.rs) | 以逻辑像素计。视口宽度低于 1000 时侧栏由 180 缩至 144，正文边距由 16 缩至 12，宽于 1280 时表格显示全部列。标题栏 36、状态栏 25。字号只用 `PAGE_TITLE` 18、`SECTION_TITLE`/`BODY`/`TABLE_TEXT` 13、`CAPTION` 12、`BADGE_TEXT` 11 这几档，页面不再写 `text_xs`、`text_sm` 或零散的 `px` 字号。大号 KPI 22（窄窗 18）。卡片、子卡片、行圆角分别为 8、6、6 |
| [调色板](../crates/proxyfilter/src/ui/palette.rs) | 颜色与磨砂参数集中定义在 [theme_tokens.rs](../crates/proxyfilter/src/ui/theme_tokens.rs)。包含云母底渐变、内容层、深浅卡片表面、Acrylic 亮度遮罩、Argus KPI 专属曲线色与表状态色调，层次见[外观与主题](APPEARANCE_AND_THEME.md#云母配色与内容层)。页面只读语义色，不复制常量 |
| [资源与图标](../crates/proxyfilter/src/ui/assets.rs) | `ProductAssets` 按需打包内置 SVG/PNG 品牌图标与 Lucide 白名单子集，并将默认 `2 px` 描边统一微调为精细 `1.8 px` |
| [紧凑表格](../crates/proxyfilter/src/ui/widgets/dense_table.rs) | 连接记录、分流规则、代理节点共用一套 Argus 式表格：表头 32、行高 30、单元格左右各 10，只用一种紧凑布局。正文是 `uniform_list` 虚拟列表，连续滚动不分页。只有当前排序列显示箭头，选中行左侧有强调色竖条和浅底，底栏一行显示总数与说明。单元格里的次要文字（`dt::muted`）与正文同为 13，只靠颜色区分主次，同一行文字共用一条基线。行内操作统一用 `icon_action`（带悬停提示的小图标按钮），删除用 `deletion_icon` 两步确认 |
| [分段控件](../crates/proxyfilter/src/ui/widgets/segmented.rs)与[搜索框](../crates/proxyfilter/src/ui/components.rs) | 分段控件高 32（选中块 26，内缩 2，边框 1）。照 Argus 的做法，选中块是带 1 px 描边的浮起块（浅色主题另加 1 px 下移、2 px 模糊、8% 黑的阴影），不再在文字下画强调色条，文字和图标落在控件中线上。搜索框一律用 `search_input`：带放大镜前缀，高 32，与同一行的分段控件对齐。分段文字与按钮同为 13 |
| [控件家族](../crates/proxyfilter/src/ui/widgets/control.rs) | 按钮、下拉触发器、输入框、分段控件、选项按钮和下拉菜单项只用两档高度：页面、工具栏和对话框里一律 `CONTROL_H` 32，30 高的表格行或列表行里用 `CONTROL_DENSE_H` 24（`.dense()`）。文字一律 `BODY` 13（`.text_label()`，库默认是 14）。按钮、下拉、菜单项、分段和选项按钮的文字都用 [`widgets::label`](../crates/proxyfilter/src/ui/widgets/label.rs) 画：GPUI 把一行的基线放在半行距加上行内所有字体（含回退字体）最大的上升处，中文会带上 CJK 字体更大的上升和下降，比控件中线低 1 到 2 px，而旁边的图标是居中的。`label` 按实际排出的字形算出字形框（拉丁字母从基线到该字体的大写高度，汉字从基线下 0.07 em 到基线上 0.83 em，不计 g、p 等下伸部分），再把整行移到字形框居中。输入框由库的编辑器绘制，没法移动单行，改为上内边距少 1 px、下内边距多 1 px，前缀图标再下移回中线。次要按钮只有一种填充样式，不再混用描边与填充；主按钮悬停和按下分别加深到 90% 与 80%。下拉一律 `control::picker` 加 `.picker_menu()`：菜单左对齐触发器，宽度不小于触发器且不小于 `MENU_MIN_W` 160，菜单项用 `control::menu_item`，高 `MENU_ITEM_H` 32、文字 13，禁用项为次要色。输入框用 `control::input`，不要再写 `.small()`、`.xsmall()`、`.outline()` 或零散高度 |
| [拖动排序](../crates/proxyfilter/src/ui/widgets/reorder.rs) | 所有有先后顺序的列表共用：`reorder::grip` 六点握把、`reorder::drop_style` 落点线、`reorder::preview_frame` 拖动预览、`reorder::move_item` 取出再插入。编辑器内的短列表直接用 `reorder::attach` 接上拖动。规则见下节“有顺序的列表一律拖动排序” |
| [底部状态栏](../crates/proxyfilter/src/ui/shell/statusbar.rs) | 26 px 紧凑底栏实时展示引擎状态、活跃连接、驻留内存、匹配耗时、当前缩放、可点击语言开关（`language_picker`）与版本号 |
| 主题切换 | `Theme::change` 会恢复库默认值，随后调用 `palette::apply` 统一设置控件颜色、圆角与焦点环。不要每帧改全局主题。Argus 的同类做法与剩余项见[界面风格研究](STYLE_STUDY_AND_REMAINING_WORK.md) |
| 对比度 | 小字对比度测试下限 4.5∶1。区分错误文字、按钮背景和选中态，主操作、危险操作分别核对常态、悬停、按下。静态颜色测试后还要检查实窗焦点、禁用态和遮挡 |

[滚动容器](../crates/proxyfilter/src/ui/shell/scroll.rs)为每个导航目标保存独立的 `ScrollHandle`。首次进入从顶部开始，返回时恢复原位置。单靠内部元素 ID 无法保证 GPUI 跨页恢复。侧栏、正文与提示区分别滚动，采样刷新不能重置位置或输入草稿。

[处理中的视图](../crates/proxyfilter/src/ui/shell/busy.rs)替代普通页头、正文和滚动容器，保留侧栏与主题切换。核心仍工作或窗口尚未收到结果时，[定时刷新](../crates/proxyfilter/src/ui/mod.rs)仅通知重绘，不读取可能阻塞的诊断或遥测快照。后台计量继续。响应旧按钮前还须单独核对来源和版本，不能依赖页面已隐藏。

[总览](../crates/proxyfilter/src/ui/views/overview.rs)顶部采用 Argus 风格四卡 Vitais KPI 网格（实时下行、实时上行、活跃连接、代理占比/规则耗时），每张卡片内嵌 [PathBuilder 矢量迷你曲线](../crates/proxyfilter/src/ui/widgets/sparkline.rs) 与顶部高光边；宽窗右侧为 288 逻辑像素累计区，紧凑布局改为 2×2 卡片网格并将累计区移至趋势图下方。实时速率、采样趋势、累计字节分别标注，样本少于两次或没有转发时显示具体原因。`<其他>` 汇总项优先识别为合并统计，不反查同名节点。

[可视化分流拓扑](../crates/proxyfilter/src/ui/views/overview/topology.rs)是一张流向图：左列应用（最多 7 个，其余并入“其他应用”）、中列出口（节点、代理组、直连、指定网卡、防护放行、拦截，最多 6 个）、右列互联网。每个节点同高，连线在节点内按字节份额分段，颜色与速率图图例一致（代理用 `chart_1`、直连用 `chart_2`），流量越大的路径越不透明。拦截只到中列为止，显示拦截次数；没有字节的路径也画一条细线。[纯数据模型](../crates/proxyfilter/src/ui/views/overview/topology/graph.rs)与绘制分开，可单独测试。

## 有顺序的列表一律拖动排序

凡是先后顺序有意义的列表（规则优先级、代理链各跳、代理组成员、配置档案列表，以及以后新增的同类列表），一律用拖动调整顺序。以下是硬性规则，新代码和修改都要遵守：

1. **不放上移/下移按钮。** 行内不出现 ▲▼、↑↓ 或“上移”“下移”按钮。规则页工具栏的“置顶/置底”是对选中项的一步到位操作，可以保留，但不能再加逐格移动的按钮。
2. **握把在行首。** 每个可拖的行最左侧放 `reorder::grip`（2×3 六点，鼠标变抓手），整行都能按住拖起。不要换成箭头图标或别的握把。
3. **落点线说明位置。** 拖到目标行时用 `reorder::drop_style`：往上拖，目标行顶部出现 2 px 主色线；往下拖，线在底部；目标行再铺 10% 主色底。线所在的位置就是松手后被拖项的位置。
4. **预览外框一致。** 拖动时跟随鼠标的预览用 `reorder::preview_frame`（96% 弹层底色、1 px 主色边框、大阴影），里面放握把和名称；规则行可以放整行内容。
5. **移动语义一致。** 松手后把被拖项从原位取出、插入到目标位置（`reorder::move_item`，与规则的 `move_entry_to` 相同）。同一列表用 `DragItem.scope` 区分，别的列表的项不能拖进来。
6. **行内按钮不触发拖动。** 行里的移除、设为当前、开关等控件用 `reorder::shield` 包起来，按下按钮不会拖起或选中整行。
7. **有提示。** 列表多于一项时，在列表上方或底栏写一句拖动提示（`common::drag_reorder` 或规则页的 `drag_order_hint`），说明怎么拖、顺序代表什么。
8. **筛选时不能拖。** 列表被筛选或搜索后只显示一部分，此时不显示握把、不接受拖放，并说明要先清除筛选（规则页由 `nav_state` 统一判断）。
9. **键盘。** 键盘排序用焦点行加快捷键，不用按钮：规则行获得焦点后按 Ctrl + ↑/↓ 移动一格（有筛选时先清除筛选），工具栏“置顶/置底”一步到位。其他列表以后加键盘排序时照此做，不能换回上下按钮。

## 端口与工具

独立代理入口放在「代理端口」，标题栏区分独立端口运行与主引擎运行。客户端限制、路由选择、监听网卡及出口网卡分别编辑。端口、节点、Wi-Fi 优先级和规则的排序都按上一节的拖动规则。对配置的删除均需确认。工具页共享一排分段选项，切换工具保留输入。端口查询用有界快照和虚拟表格，公网查询单独触发。

## 连接记录的显示约定

- [列表与筛选](../crates/proxyfilter/src/ui/views/connections.rs)只用当前快照。协议选择存在窗口中，详情仅保留记录 ID，不复制一份历史记录。当前记录离开快照后收起。协议筛选、切页和刷新时的行为按[验收计划](NEXT_PHASE_PLAN.md)复核。
- [表格](../crates/proxyfilter/src/ui/views/connections/table.rs)只有一种紧凑布局，8 列可点表头排序，选中后在右侧（窄窗在下方）显示详情。列表支持多选和复制脱敏摘要。窄窗保留应用、目标、协议、动作和状态五列，流量与时长可在详情中查看。详情显示已记录的文本字段，每项最多 512 字节。持续时长与建立耗时分列。建立耗时为零时提示“未记录或不足 1 ms”。无具体失败原因时不从规则名猜测。
- [显示函数](../crates/proxyfilter/src/ui/views/connections/display.rs)统一处理未知进程、IPv6 端点和指定网卡直连的动作文字。只隐藏该动作携带的接口 ID，不改底层记录、不整行替换。文本日志仅在打开时生成。规则名、目标和自填文字仍可能含敏感内容，分享前需复查。

## 规则列表、草稿与试算

- [列表模型](../crates/proxyfilter/src/ui/views/rules/model.rs)按优先级从高到低稳定排序，不改配置中的存储顺序。列表不分页，全部规则在一个虚拟列表里连续滚动，默认规则固定在表格底部，每一行（包括默认规则）都有编辑笔图标。[规则页](../crates/proxyfilter/src/ui/views/rules.rs)在宽窗保留已保存列表，窄窗显示当前列表摘要。切换筛选不能改变草稿的动作。
- 返回列表只收起草稿，保留输入与独立的滚动位置。成功保存或明确确认放弃才结束编辑。使用[字段校验](../crates/proxyfilter/src/ui/rule_draft/validation.rs)定位输入错误，不能因改动其他字段拆分旧规则中的分号路径。
- [进程候选](../crates/proxyfilter/src/ui/views/rules/proc_modal.rs)一次只读取一批，至多暂存 2,048 对名称与 PID。过滤无法当作单项使用的名称。收起、离页或打开草稿使旧结果失效，不能在后台任务返回时重新显示。选择写入名称，不按 PID 匹配。
- [窗口试算](../crates/proxyfilter/src/ui/views/rules/decision.rs)只看已保存规则。完整路径仅用作匹配输入，结果展示文件名并复用[动作显示函数](../crates/proxyfilter/src/format.rs)。映射地址和 Unicode 主机名的接入限制见[引擎与分流](ENGINES_AND_ROUTING.md)。

## 新建页面

0. 所有可见文字、输入提示和无障碍名称先接入 [i18n 目录](../crates/proxyfilter/src/i18n/)，禁止直接写字面量；持久结果保存结构并按当前语言渲染。详见[本地化与诊断](LOCALIZATION_AND_DIAGNOSTICS.md)。
1. 在[视图目录](../crates/proxyfilter/src/ui/views/)按任务拆页，由[窗口外壳](../crates/proxyfilter/src/ui/shell.rs)管理导航和紧凑布局，[窗口入口](../crates/proxyfilter/src/ui/mod.rs)维护共享状态。表单、列表、对话框可继续拆为子模块。
2. 先找[尺寸令牌](../crates/proxyfilter/src/ui/tokens.rs)和[公共组件](../crates/proxyfilter/src/ui/components.rs)。重复的圆角、侧栏宽度、图表尺寸、间距和行数限制应集中定义。新交互优先复用已有按钮、输入框、开关和标签。
3. 卡片用 `card` / `subcard` / `subcard_hover`，分组用 `section_header`，语言切换统一复用 `language_picker`，同组区域间用 `vertical_rule`，开关与图标设置行用 `setting_switch_row` / `setting_icon_row` / `setting_icon_switch_row`。`stage_tag` 表示实现阶段，`engine_status_tag` 表示当前状态。两者不能互相代替。
4. 使用[共享格式化函数](../crates/proxyfilter/src/format.rs)统一大小与速率。明确单位、采样时段和统计范围。空数据、未知与真实零值分别呈现。不能用虚构流量填图。

## 交互验收

- 编辑保留草稿，保存前验证，失败按当前语言给出具体且安全的原因。导入先给出不含凭据的摘要，确认后应用。取消不得影响运行中配置。
- 系统能力不可用时禁用操作或说明限制。保存偏好与已写入系统分开显示。TCP 连接耗时不能标为带宽、代理握手成功或目的站可达。
- 用中英文分别检查宽窄布局、浅深主题、缩放、长进程路径与空表。英文长按钮应换行或调整分组，不能挤掉输入区域。图标配文字或提示，错误不能仅靠颜色区分。滚动后仍能触达确认和取消。截图只截测试窗口并用虚构的非敏感输入。
- 窗口模式、无窗口模式和发行文件大小各自测量。工作集受 GPU 后端、缓存、系统与负载影响，记录条件，不写固定内存承诺。

## 端口占用搜索与动效

端口占用页在顶部提供一个实时搜索框。`443` 精确匹配任一端的端口或 PID，`:443` 仅匹配端口，`PID:443` 仅匹配进程。可以用空格组合程序名、协议、状态、端口范围、IP、CIDR 和端点，例如 `browser TCP 8000-8090` 或 `[::1]:443`。同一查询中的地址与端口必须在同一端命中。从代理端口跳转时只查本地端口。更多筛选保留协议、方向、地址族与状态。

搜索和排序复用当前快照。程序列与详情共享后台加载的图标，归属无法确定时显示通用图标。复制内容仍限端点、协议、状态、程序名与 PID。鼠标离开输入框时淡出外圈并保留输入焦点，键盘聚焦仍显示焦点环。表格悬停淡出时保留选中标记。刷新按钮点击后转一圈，操作仍在进行时持续旋转。下载更新弹窗沿用当前主题，边缘显示四色渐变和柔光。关闭动画或系统要求减少动态效果时使用静态反馈。
