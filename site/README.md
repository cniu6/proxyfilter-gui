# 产品网页

[GitHub Pages](https://cniu6.github.io/proxyfilter-gui/) 上的产品介绍页，纯静态，不依赖任何框架或外部资源。

- `index.html`：文案（中文写在页面里，英文在 `data-en` 属性里）。
- `js/demo.js`：可操作的界面演示，全部是模拟数据；`js/engine.js` 是它用的分流判定。
- `css/demo.css` 的颜色取自应用的 `ui/theme_tokens.rs`。

```bash
node --test site/test/engine.test.js      # 分流判定
bash site/build.sh /tmp/site              # 拼出发布目录（图标和实拍图从仓库里取）
python3 -m http.server -d /tmp/site 8000  # 本地查看
```

合进 `main` 后由 [Pages 工作流](../.github/workflows/pages.yml)部署。首次使用前，在仓库 Settings → Pages 把 Source 选为 “GitHub Actions”。
应用行为变了（引擎、规则语义、默认端口、语言数量、是否已发布安装包）要同步改这一页。
