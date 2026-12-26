const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { render, slug } = require('../js/md.js');

const html = (s) => render(s).html;

test('标题生成 GitHub 式锚点，重复时编号', () => {
  const r = render('## 引擎 与 分流（TUN）\n## 引擎 与 分流（TUN）');
  assert.deepEqual(
    r.headings.map((h) => h.id),
    ['引擎-与-分流tun', '引擎-与-分流tun-1'],
  );
  assert.equal(slug('`a_b` [链接](x.md)'), 'a_b-链接');
});

test('表格：竖线转义和代码里的尖括号', () => {
  const out = html('| a | b |\n| --- | :-: |\n| `<x>` | 1 \\| 2 |');
  assert.match(out, /<td><code>&lt;x&gt;<\/code><\/td><td align="center">1 \| 2<\/td>/);
});

test('嵌套列表和代码块', () => {
  const out = html('- 一\n  - 二\n- 三\n\n```bash\ncargo build # <ok>\n```');
  assert.match(out, /<ul><li>一\n<ul><li>二<\/li><\/ul><\/li>\n?<li>三<\/li><\/ul>/);
  assert.match(out, /<pre><code class="lang-bash">cargo build # &lt;ok&gt;<\/code><\/pre>/);
});

test('链接、粗体、中文换行不加空格', () => {
  assert.equal(html('见 [**安装**](INSTALL.md)。'), '<p>见 <a href="INSTALL.md"><strong>安装</strong></a>。</p>');
  assert.equal(html('第一行\n第二行'), '<p>第一行第二行</p>');
});

test('危险协议与属性注入不会逃出 href 或 alt', () => {
  const jsLink = html('[点我](javascript:alert(1))');
  assert.doesNotMatch(jsLink, /javascript:/i);
  const ctrlJsLink = html('[点我](\x01javascript:alert(1))');
  assert.doesNotMatch(ctrlJsLink, /javascript:/i);
  const entityJsLink = html('[点我](&#106;avascript:alert(1))');
  assert.doesNotMatch(entityJsLink, /href=/i);
  const dataLink = html('[点我](data:text/html,<script>alert(1)</script>)');
  assert.doesNotMatch(dataLink, /href="data:/i);
  const tagInHref = html('[点我](https://example.com/<b title="x" onclick="alert(1)">)');
  assert.doesNotMatch(tagInHref, /onclick=/i);
  const codeInAlt = html('![图示 `code` <b>x</b>](docs/screenshots/overview-light.png)');
  assert.match(codeInAlt, /alt="图示 code x"/);
  const parenHref = html('[维基](https://example.com/a_\\(b\\))');
  assert.match(parenHref, /href="https:\/\/example\.com\/a_\(b\)"/);
});

test('仓库里的每篇文档都能渲染，正文里不残留 Markdown 记号', () => {
  const repo = path.join(__dirname, '..', '..');
  const files = ['README.md', 'agent-readme.md', ...fs.readdirSync(path.join(repo, 'docs')).filter((f) => f.endsWith('.md')).map((f) => `docs/${f}`)];
  for (const f of files) {
    const out = html(fs.readFileSync(path.join(repo, f), 'utf8'));
    const prose = out.replace(/<pre>[\s\S]*?<\/pre>|<code>[\s\S]*?<\/code>/g, '');
    assert.ok(!prose.includes('\u0000'), `${f}: 占位符没换回`);
    assert.doesNotMatch(prose, /\]\((?!\s)[^)\s]+\.md/, `${f}: 链接没渲染`);
    assert.doesNotMatch(prose, /^\s*\|\s*-{3}/m, `${f}: 表格没渲染`);
    assert.doesNotMatch(prose, /^#{1,6} /m, `${f}: 标题没渲染`);
  }
});

test('docs/ 里的每篇文档都在文档页目录里', () => {
  const script = fs.readFileSync(path.join(__dirname, '..', 'js', 'docs.js'), 'utf8');
  for (const f of fs.readdirSync(path.join(__dirname, '..', '..', 'docs'))) {
    if (f.endsWith('.md')) assert.ok(script.includes(`['${f.slice(0, -3)}',`), `site/js/docs.js 的目录缺少 ${f}`);
  }
});
