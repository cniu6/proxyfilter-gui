# 产品网页

[GitHub Pages](https://cniu6.github.io/proxyfilter-gui/) 上的产品页和文档页。纯静态，不依赖任何框架或外部资源。

## 文件

- `index.html`：产品页。中文写在页面里，英文写在 `data-en` 属性里。
- `docs.html`、`js/docs.js`、`js/md.js`：文档页，直接渲染仓库里的 Markdown。`docs/` 新增文档要在 `js/docs.js` 的目录里加一行。
- `js/demo.js`、`js/demo-detail.js`：可操作的界面演示，全部是模拟数据；`js/engine.js` 是它用的分流判定。
- `css/base.css`：页面的颜色、版式和通用部件；`css/site.css`、`css/docs.css` 是两页各自的部件。
- `css/demo.css`：演示窗口内部的样式，颜色取自应用的 `ui/theme_tokens.rs`。

## 多语言

页面支持和应用相同的 14 种语言，切换逻辑在 `js/i18n.js`。文字有两个来源：

- 应用里已有的句子：发布时由 `tools/app-strings.py` 从 `crates/proxyfilter/locales` 生成。
- 网页自己的句子：`i18n/<语言>.js`，按英文原句查；查不到就显示英文。

改了或新增了网页文字，要同步改这 12 个文件。`docs/` 里的文档只有中文，总览页有 14 种语言。

## 下载表

README、各语言 README 和 `docs/INSTALL.md` 里的下载表由 `tools/download-tables.py` 生成，版本号取 `js/site.js`。新版本发布后运行 `python3 -I site/tools/download-tables.py <版本号>`，再改表格外写着版本号的句子。手改表格或文件清单对不上时，网页测试会失败。

## 本地查看

```bash
node --test site/test/*.test.js           # 分流判定、Markdown 渲染、文档目录
bash site/build.sh /tmp/site              # 拼出发布目录（图标和实拍图从仓库里取）
python3 -m http.server -d /tmp/site 8000  # 本地查看
```

## 发布

合进 `main` 后由 [Pages 工作流](../.github/workflows/pages.yml)部署。首次使用前，在仓库 Settings → Pages 把 Source 选为 “GitHub Actions”。

应用行为变了（引擎、规则语义、默认端口、语言数量、是否已发布安装包）要同步改这两页。
