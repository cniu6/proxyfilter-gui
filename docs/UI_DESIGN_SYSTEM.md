# 桌面界面与组件复用

[文档索引](INDEX.md) · [开发规范](../CLAUDE.md) · [验证方法](TESTING.md)

## 选型

[工作区](../Cargo.toml)锁定 `gpui-kit = 1.1.0`（后端是官方 GPUI 0.3.0），启用 `gpui-pre`、`component`、`assets` 和 `x11`；Linux 下不开 `x11` 就只有 Wayland。在 Rust 进程内组织窗口、控件和资源，无需单独的 Web 前端进程。桌面功能与无窗口运行共用同一套模型和运行时。升级时先在目标工具链上编译并验证输入、字体、图表和主题，不能由库支持的平台推断本应用已通过验收。

## 窗口布局和两套主题

[窗口外壳](../crates/proxyfilter/src/ui/shell.rs)只构建当前页。左边是固定的[侧栏](../crates/proxyfilter/src/ui/shell/sidebar.rs)，按监控、分流、系统分组，带流量小图；其余照 Argus，从上到下四层，逐项对照见 [Argus 界面对照表](archive/ARGUS_UI_REVIEW.md)：

1. **标题栏**（48 高，[titlebar.rs](../crates/proxyfilter/src/ui/shell/titlebar.rs)）：左边图标和名称，正中是当前页的搜索框，右边置顶和窗口按钮。没有可搜内容的页不显示搜索框。新页面要能搜，在 `page_search` 里登记自己的输入框，不要在页内另放一个。
2. **页面栏**（40 高，在侧栏右边、页面顶上，[navbar.rs](../crates/proxyfilter/src/ui/shell/navbar.rs)、[pagebar.rs](../crates/proxyfilter/src/ui/shell/pagebar.rs)）：左边是当前页名称，右边是当前页的工具，顺序固定为视图切换、本页开关、分隔线、暂停、窗口定位、「更多」。不常用的操作进「更多」。
3. **正文**：页面从工具行或内容直接开始，不再放页面大标题。
4. **状态栏**（30 高，[statusbar.rs](../crates/proxyfilter/src/ui/shell/statusbar.rs)）：版本、引擎、指标、语言和刷新胶囊。窄窗先省略地址和次要指标。

默认导航是侧栏，改动界面时不要换掉它。想要更宽的正文，可以在设置里把导航放到顶部：页面栏左边换成九个页面标签，放不下时只留当前页的文字，其余变图标。两种导航都给按钮设置焦点顺序和可访问名称，选中态同时使用文字和底色。

**界面状态**放在 [`Desk`](../crates/proxyfilter/src/ui/shell/desk.rs)：导航位置、概况带、刷新间隔、暂停、详情面板宽度、各表列宽与隐藏列，都存进 `ui_prefs.toml`。刷新间隔、暂停和按住 `Ctrl` 只影响界面取快照，核心照常分流和计量。

**快捷键**集中在 [keys.rs](../crates/proxyfilter/src/ui/shell/keys.rs)，说明在 [shortcuts.rs](../crates/proxyfilter/src/ui/shell/shortcuts.rs)，加一个键要两处一起改。弹窗和菜单打开时全局键不生效；输入框里只保留换页、搜索和 `F1`。

| 复用入口 | 约定 |
| --- | --- |
| [尺寸](../crates/proxyfilter/src/ui/tokens.rs) | 以逻辑像素计。主窗口最小 560×440。视口宽度低于 1000 时侧栏由 180 缩至 156，低于 900 时变成 52 的图标栏（文字进悬停提示）；正文宽度低于 760 时，工具栏里带图标的按钮只留图标（`label_or_icon`），低于 600 时设置页左栏也只留图标。正文边距由 16 缩至 12，表格按剩余宽度决定显示哪些列，先隐藏最不重要的。视口高度低于 860 且宽度低于 1000 时，表格不再撑满窗口，改为固定 420 高、整页滚动，节点页标题换行不挤成一字一行；高度低于 680 时侧栏收起流量小图，让导航最后一项可见。总览速率图、侧栏和指标卡小图用 gpui 的 `PathBuilder` 绘制。官方 GPUI 0.3.0 不缓存路径形状，每秒变化的图表不会在缓存里堆积。标题栏 48（解锁、启动失败和远程控制小窗 36）、导航行 40、状态栏 30。字号只用 `PAGE_TITLE` 18、`SECTION_TITLE`/`BODY`/`TABLE_TEXT` 13、`CAPTION` 12、`BADGE_TEXT` 11 这几档，页面不再写 `text_xs`、`text_sm` 或零散的 `px` 字号。概况带数字 30（窄窗 24）。卡片、子卡片、行圆角分别为 8、6、6 |
| [调色板](../crates/proxyfilter/src/ui/palette.rs) | 颜色与磨砂参数集中定义在 [theme_tokens.rs](../crates/proxyfilter/src/ui/theme_tokens.rs)。包含中性窗口底色、内容层、深浅卡片表面、Acrylic 亮度遮罩、概况带曲线色与表状态色调，层次见[外观与主题](APPEARANCE_AND_THEME.md#云母配色与内容层)。页面只读语义色，不复制常量 |
| [资源与图标](../crates/proxyfilter/src/ui/assets.rs) | `ProductAssets` 按需打包内置 SVG/PNG 品牌图标与 Lucide 白名单子集，并将默认 `2 px` 描边统一微调为精细 `1.8 px` |
| [紧凑表格](../crates/proxyfilter/src/ui/widgets/dense_table.rs) | 连接记录、分流规则、代理节点、端口占用、选择程序的四张表和规则编辑器的两张连接列表共用一套 Argus 式表格：表头 32、行高 30、单元格左右各 10，只用一种紧凑布局。正文是 `uniform_list` 虚拟列表，连续滚动不分页。只有当前排序列显示箭头，选中行左侧有强调色竖条和浅底，底栏一行显示总数与说明。表头用[可调列](../crates/proxyfilter/src/ui/widgets/columns.rs)：每列写明最小宽度、伸缩比例和隐藏次序，`columns::fit` 按可用宽度算出显示哪些列，再把空出的宽度分给内容被截断的列；整个列头可点击排序，右边缘拖动改宽、双击适应内容，右键菜单排序、隐藏和恢复默认宽度，漏斗箭头放筛选。拖宽一列不挤窄别的列，放不下时表格横向滚动。内容宽度用[量字](../crates/proxyfilter/src/ui/widgets/measure.rs)估算。新表直接用它，不要再写固定列。勾选后的操作条放在表格下面，表格的行不会因此上下移动。单元格里的次要文字（`dt::muted`）与正文同为 13，只靠颜色区分主次，同一行文字共用一条基线。行内操作统一用 `icon_action`（带悬停提示的小图标按钮），删除用 `deletion_icon` 两步确认 |
| [可改大小的弹窗](../crates/proxyfilter/src/ui/widgets/resizable.rs) | 居中弹窗一律套 `resizable::dialog`：默认大小随窗口变大，拖四边或四角改大小（保持居中），双击拖动处恢复默认，大小存进 `ui_prefs.toml`。每个弹窗用 `Spec` 写明默认、最大和最小尺寸。内容放不下时弹窗内部滚动，底部按钮保持可见。组件库自带的消息对话框（更新、系统代理）用 `resizable::message`，只能从底部角标调宽度。弹出菜单、下拉和提示不能拖动 |
| [分段控件](../crates/proxyfilter/src/ui/widgets/segmented.rs)与[搜索框](../crates/proxyfilter/src/ui/components.rs) | 分段控件高 32（选中块 26，内缩 2，边框 1）。照 Argus 的做法，选中块是带 1 px 描边的浮起块（浅色主题另加 1 px 下移、2 px 模糊、8% 黑的阴影），不再在文字下画强调色条，文字和图标落在控件中线上。搜索框一律用 `search_input`：带放大镜前缀，高 32，与同一行的分段控件对齐。分段文字与按钮同为 13 |
| [控件家族](../crates/proxyfilter/src/ui/widgets/control.rs) | 按钮、下拉触发器、输入框、分段控件、选项按钮和下拉菜单项只用两档高度：页面、工具栏和对话框里一律 `CONTROL_H` 32，30 高的表格行或列表行里用 `CONTROL_DENSE_H` 24（`.dense()`）。弹窗、编辑面板和详情面板的关闭与返回按钮、表单里的快捷值按钮、侧栏的导航与主题按钮都不在行内，一律 32；弹窗标题用 `SECTION_TITLE`。文字一律 `BODY` 13（`.text_label()`，库默认是 14）。按钮、下拉、菜单项、分段和选项按钮的文字都用 [`widgets::label`](../crates/proxyfilter/src/ui/widgets/label.rs) 画：GPUI 把一行的基线放在半行距加上行内所有字体（含回退字体）最大的上升处，中文会带上 CJK 字体更大的上升和下降，比控件中线低 1 到 2 px，而旁边的图标是居中的。`label` 按实际排出的字形算出字形框（拉丁字母从基线到该字体的大写高度，汉字从基线下 0.07 em 到基线上 0.83 em，不计 g、p 等下伸部分），再把整行移到字形框居中。输入框由库的编辑器绘制，没法移动单行，改为上内边距少 1 px、下内边距多 1 px，前缀图标再下移回中线。次要按钮只有一种填充样式，不再混用描边与填充；主按钮悬停和按下分别加深到 90% 与 80%。下拉一律 `control::picker` 加 `.picker_menu()`：菜单左对齐触发器，宽度不小于触发器且不小于 `MENU_MIN_W` 160，菜单项用 `control::menu_item`，高 `MENU_ITEM_H` 32、文字 13，禁用项为次要色。输入框用 `control::input`，不要再写 `.small()`、`.xsmall()`、`.outline()` 或零散高度 |
| [网卡选择](../crates/proxyfilter/src/ui/widgets/nic_picker.rs) | 任何选网卡的地方都用 `nic_picker`，不要另写下拉、小标签或整行列表。固定 264 宽的卡片自动换行，悬停看完整信息；第一张可以是“系统默认”或“本机回环”；出口网卡用它上层的 `egress_picker`（可多选、标序号、「叠加网速」开关）；离线网卡灰显，保存过但已不在列表里的网卡单独显示一张说明 |
| [节点与代理链下拉](../crates/proxyfilter/src/ui/widgets/upstream_picker/mod.rs) | 任何选代理节点、代理组或代理链的地方都用 `upstream_picker`，不要另写菜单、按钮组或整列行。表单字段用 `single_field`，其他触发器用 `dropdown` 加 `Panel`，多选设 `multi`。面板带搜索，按代理组、代理链、节点分组；每行两行字（行高 46，是列表行不是控件）：名称、类型、TCP/UDP、延迟，下面是出口和服务器的地址、国旗与归属地。分组标题、名称和底栏文字左边对齐，对勾放右侧。行里的数据只取节点页已经查到的结果，打开下拉不发任何查询（归属地用 `known_place`，不用 `ip_place`） |
| [拖动排序](../crates/proxyfilter/src/ui/widgets/reorder.rs) | 所有有先后顺序的列表共用：`reorder::grip` 六点握把、`reorder::drop_zones` 落点线、`reorder::preview_frame` 拖动预览、`reorder::move_item` 取出再插入。编辑器内的短列表直接用 `reorder::attach` 接上拖动。规则见下节“有顺序的列表一律拖动排序” |
| [详情面板](../crates/proxyfilter/src/ui/widgets/side_panel.rs) | 表格右侧的详情一律用 `side_panel::beside`，几页共用一个宽度，拖左边缘改宽，双击恢复 |
| [搜索词](../crates/proxyfilter/src/ui/search.rs) | 列表搜索用 `Terms`：用竖线分隔几个词，命中任意一个即可，大小写不敏感 |
| [输入补全](../crates/proxyfilter/src/ui/widgets/suggest/mod.rs) | 域名/IP 与端口输入框用 `Field::new_host` / `Field::new_port`，其他无空格单值输入用 `Field::new_no_space`，纯整数输入用 `Field::new_uint` / `Field::new_int`（均保留输入法组合态与光标位置）。`widgets::suggest` 挂载浮层实时补全列表：支持域名/IP 与端口（已有节点、常用地址与端口、协议自适应排序、`host:port` 拆分填入），以及 [`suggest::net`](../crates/proxyfilter/src/ui/widgets/suggest/net.rs) 的监听地址（选中局域网网卡地址时同步 `listen_nic_id`）、节点/全局 DNS 与 DoH 逗号列表、DNS 监听端口和 FakeIP 网段补全 |
| 主题切换 | `Theme::change` 会恢复库默认值，随后调用 `palette::apply` 统一设置控件颜色、圆角与焦点环。不要每帧改全局主题。Argus 的同类做法与剩余项见[界面风格研究](archive/STYLE_STUDY_AND_REMAINING_WORK.md) |
| 对比度 | 小字对比度测试下限 4.5∶1。区分错误文字、按钮背景和选中态，主操作、危险操作分别核对常态、悬停、按下。静态颜色测试后还要检查实窗焦点、禁用态和遮挡 |

[滚动容器](../crates/proxyfilter/src/ui/shell/scroll.rs)为每个导航目标保存独立的 `ScrollHandle`。首次进入从顶部开始，返回时恢复原位置。单靠内部元素 ID 无法保证 GPUI 跨页恢复。侧栏、正文与提示区分别滚动，采样刷新不能重置位置或输入草稿。

[处理中的视图](../crates/proxyfilter/src/ui/shell/busy.rs)替代普通页头、正文和滚动容器，保留侧栏与主题切换。只用于启动、停止、切换引擎、换监听地址和整套配置替换；规则、节点、端口转发和开关这类不动引擎的改动保留原页面，避免整张表闪动和重新滑入，期间控件由 `Gate` 挡住。核心仍工作或窗口尚未收到结果时，[定时刷新](../crates/proxyfilter/src/ui/mod.rs)仅通知重绘，不读取可能阻塞的诊断或遥测快照。后台计量继续。响应旧按钮前还须单独核对来源和版本，不能依赖页面已隐藏。

[总览](../crates/proxyfilter/src/ui/views/overview.rs)顶部是一整条[概况带](../crates/proxyfilter/src/ui/views/overview/band.rs)：实时下行、实时上行、活跃连接、规则耗时四格相连，曲线贴底，右上角写本段峰值。连接页用同一条，可设为总显示、总收起或窗口矮时收起（默认）。宽窗右侧为 288 逻辑像素累计区，紧凑布局把累计区移到趋势图下方。实时速率、采样趋势、累计字节分别标注，样本少于两次或没有转发时显示具体原因。`<其他>` 汇总项优先识别为合并统计，不反查同名节点。

[可视化分流拓扑](../crates/proxyfilter/src/ui/views/overview/topology.rs)是一张流向图：左列应用（收起时最多 7 个节点，展开后最多 20 个）、中列出口（节点、代理组、直连、指定网卡、防护放行、拦截，最多 6 个）、右列互联网。每个节点同高，连线在节点内按字节份额分段，颜色与速率图图例一致（代理用 `chart_1`、直连用 `chart_2`），流量越大的路径越不透明。拦截只到中列为止，显示拦截次数；没有字节的路径也画一条细线。[纯数据模型](../crates/proxyfilter/src/ui/views/overview/topology/graph.rs)与绘制分开，可单独测试。

应用累计和拓扑图点名哪些应用由[同一规则](../crates/proxyfilter/src/ui/views/overview/featured.rs)决定：规则送往代理、指定网卡或由用户规则拦截的应用列在前面，直连和小流量的合成一行“其他应用（N 个）”，点这一行或节点展开，两处一起开合。没有任何应用走规则时按流量排，只收起不到首项 1% 的。

## 分流模式的图标和不可用状态

- 每种模式只有一个图标（[`mode_icons`](../crates/proxyfilter/src/ui/mode_icons.rs)，SVG 在 `resources/icons/modes/`），凡是点名某个模式供挑选的地方（快速切换菜单、引擎页两处、状态栏）都用它。新增模式要一起画图标。
- 现在开不了的模式（缺驱动、缺组件、系统不支持、尚未实装）不隐藏：整块底色压暗、文字和图标淡出，原因保持清晰可读（[`availability`](../crates/proxyfilter/src/ui/views/engines/availability.rs)）。只缺管理员权限不算开不了。
- 缺的东西能在软件里装上时（Linux 的 iproute2、nftables、tun 模块，Windows 的 wintun、WinDivert、WinpkFilter 安装包），那一行和说明块里给一个“安装”按钮，点了先弹确认框。确认框只说装什么，不写命令；安装过程在同一处的深色终端框里实时显示，可“复制全部”，失败可重试。关掉框不中断安装，按钮改为“查看进度”。需要厂商签名的部件（macOS 网络扩展）只写明装不了，不放按钮。
- 引擎页不用标签堆状态，写成一行文字。

## 从下拉跳到节点页再返回

下拉里每行右侧的箭头打开节点页并指出这一项，底栏「管理节点」只打开节点页。跳转前打开着的编辑页、选择程序弹窗和下拉原样收起（[returns.rs](../crates/proxyfilter/src/ui/shell/returns.rs)），页面栏出现「返回…」按钮，`Alt+←` 和鼠标后退键同样有效，一次跳转退一步。节点页里新打开的编辑器先关闭（有改动先确认），再退回。自己点导航换页即放弃返回路径，收起的编辑页仍留在原页面上。收起的节点、代理组、代理链编辑页对应的条目若在此期间被改过或删掉，不再恢复，并提示。

## 有顺序的列表一律拖动排序

凡是先后顺序有意义的列表（规则优先级、代理链各跳、代理组成员、配置档案列表，以及以后新增的同类列表），一律用拖动调整顺序。以下是硬性规则，新代码和修改都要遵守：

1. **不放上移/下移按钮。** 行内不出现 ▲▼、↑↓ 或“上移”“下移”按钮。规则页和节点页工具栏的“置顶/置底”是对选中项的一步到位操作，可以保留，但不能再加逐格移动的按钮。
2. **握把在行首。** 每个可拖的行最左侧放 `reorder::grip`（2×3 六点，鼠标变抓手），整行都能按住拖起。不要换成箭头图标或别的握把。
3. **落到目标行下面。** 所有列表一致：拖到哪一行，松手就插到那一行下面，该行底边出现 3 px 主色线（`reorder::drop_zones`），行上铺 10% 主色底（`reorder::drop_style`）。只有第一行的上半例外：线在顶边，落到最前。线所在的位置就是松手后被拖项的位置。多选拖动时预览逐行列出一起移动的项（`reorder::preview_names`，最多 10 行，其余报条数）；整行宽的预览挂在指针下方，不盖住落点线。
4. **预览外框一致。** 拖动时跟随鼠标的预览用 `reorder::preview_frame`（96% 弹层底色、1 px 主色边框、大阴影），里面放握把和名称；规则行可以放整行内容。
5. **移动语义一致。** 松手后把被拖项从原位取出、插入到目标位置（`reorder::move_item`，与规则的 `move_entry_to` 相同）。同一列表用 `DragItem.scope` 区分，别的列表的项不能拖进来。
6. **行内按钮不触发拖动。** 行里的移除、设为当前、开关等控件用 `reorder::shield` 包起来，按下按钮不会拖起或选中整行。
7. **有提示。** 列表多于一项时，在列表上方或底栏写一句拖动提示（`common::drag_reorder` 或规则页的 `drag_order_hint`），说明怎么拖、顺序代表什么。
8. **筛选时不能拖。** 列表被筛选或搜索后只显示一部分，此时不显示握把、不接受拖放，并说明要先清除筛选（规则页由 `nav_state` 统一判断）。
9. **键盘。** 键盘排序用焦点行加快捷键，不用按钮：规则行、代理节点/组/链行、代理端口行和 Wi-Fi 自动连接行获得焦点后按 Ctrl + ↑/↓ 移动一格（规则有筛选时先清除筛选），规则页和节点页工具栏的“置顶/置底”一步到位。以后新增的列表照此做，不能换回上下按钮。

## 端口与工具

独立代理入口放在「代理端口」，标题栏区分独立端口运行与主引擎运行。客户端限制、路由选择、监听网卡及出口网卡分别编辑。端口、节点、Wi-Fi 优先级和规则的排序都按上一节的拖动规则。对配置的删除均需确认。[小工具页](../crates/proxyfilter/src/ui/views/tools.rs)顶部是一排 `segmented_tabs` 标签，带图标和名称，一个标签只显示一个小工具，不在一页里并排放多个；名称始终显示，按正文宽度算出放得下几个，一行放不下就平均分行，不留单独一个在末行。单个小工具用一张通栏卡片：标题与说明、输入、分隔线、逐行结果，输入与结果最宽 640，可复制的结果行尾放复制按钮。离开再回来仍停在上次的小工具，切换保留输入。端口查询用有界快照和虚拟表格，公网查询单独触发。

## 连接记录的显示约定

- [列表与筛选](../crates/proxyfilter/src/ui/views/connections.rs)只用当前快照。协议和状态在表头里筛选，搜索在标题栏。视图有列表、按程序（默认，全部折叠）和文本日志三种（[view.rs](../crates/proxyfilter/src/ui/views/connections/view.rs)、[lines.rs](../crates/proxyfilter/src/ui/views/connections/lines.rs)），按程序时一行给出这个程序的合计（各连接不同的目标写个数、规则写“多条规则”），搜索会自动展开。不按表头排序时，走代理等规则的程序在前，其次是还有活跃连接的，再按流量。界面偏好里这一项记作 `conn_by_program`。
- **看和选是两件事**。点一行只是把它设为焦点并在右侧（窄窗在下方）显示详情，列表照常刷新；勾选框、`Ctrl` 点、`Shift` 点、空格和 `Ctrl+A` 才是勾选，勾选后和右键菜单打开时列表冻结。记录离开快照后焦点收起。
- **行不乱跳**。指针停在列表上时行保持原来的次序，新来的排在最后，数字照常更新；离开、换排序或换筛选后重新排。
- [速度](../crates/proxyfilter/src/ui/views/connections/speeds.rs)由相邻两次计数算出，计数停住 3.5 秒算空闲。速度列的底色按数量级加深，只是辅助，数字始终在。
- [导出](../crates/proxyfilter/src/ui/views/connections/export.rs)写当前列表的次序和筛选，带 UTF-8 BOM，以 `=`、`+`、`-`、`@` 开头的文字前加撇号，不含来源地址和文件路径。
- 详情显示已记录的文本字段，每项最多 512 字节。持续时长与建立耗时分列。建立耗时为零时提示“未记录或不足 1 ms”。失败的连接记下原因类别（找不到网卡、网卡地址族不符、被拒绝、超时、被重置、解析失败、代理拒绝、其他），详情按当前语言显示；没有类别时写“未记录具体原因”，不从规则名猜测。已经传过数据后才断开的连接算正常关闭。同一来源端口对同一目标和规则重发的被拒 TCP SYN（两次之间不超过 35 秒）只记一条阻断（`TelemetryStore::repeats_block`），计数和日志都不重复。DirectNIC 借用 TUN 协议栈时，“引擎”一栏写 DirectNIC。
- [显示函数](../crates/proxyfilter/src/ui/views/connections/display.rs)统一处理未知进程、IPv6 端点和指定网卡直连的动作文字。只隐藏该动作携带的接口 ID，不改底层记录、不整行替换。文本日志仅在打开时生成，动作里的节点、代理组和代理链显示名称；切换档案后，本次运行里记过的名称继续用于总览、拓扑和日志，不退回内部 ID。规则名、目标和自填文字仍可能含敏感内容，分享前需复查。

## 时间、图表与悬停

- 界面上的时间一律用本机时钟（时:分:秒），不写“启动后第几秒”“几秒前”或 UTC。总览速率图的横轴、读数，指标卡和侧栏小图的读数，连接记录的文本日志都按这一条。
- 画了曲线的地方，指针停上去要能读出那一刻的时间和数值：[速率图](../crates/proxyfilter/src/ui/widgets/rate_chart.rs)弹读数框；[指标卡](../crates/proxyfilter/src/ui/views/overview/band.rs)把读数写在卡内（窄窗时间占标题行），侧栏小图写在图下。
- 可能被省略号截断的文字要能悬停看全。提示框只在指针进入时生成一次，里面不放每秒变化的数字。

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

切换类动效（分段选择的滑块、设置页左栏指示条、各处标签（含设置页分类）切换后内容的淡入上移）与侧边栏指示条一样，只看“页面与控件动画”开关，远程桌面或系统关闭透明效果时也照常播放；新的切换一律用 [`widgets::motion`](../crates/proxyfilter/src/ui/widgets/motion.rs)。刷新旋转、提示条、主题扩散和更新弹窗光效仍按低开销与系统设置降级。

弹窗、页面切换和原地打开的编辑页用 `motion::shown` 淡入上移，靠值过渡实现，纯 X11 上也能播放；只看“页面与控件动画”开关和系统的减少动效。
