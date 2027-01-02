const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const siteDir = path.join(__dirname, '..');
const repoDir = path.join(siteDir, '..');

test('所有 12 份网页语言包键集一致、占位符一致且覆盖全部页面文案', () => {
  const sandbox = { window: {} };
  const files = fs.readdirSync(path.join(siteDir, 'i18n')).filter((f) => f.endsWith('.js')).sort();
  assert.equal(files.length, 12);
  for (const f of files) {
    vm.runInNewContext(fs.readFileSync(path.join(siteDir, 'i18n', f), 'utf8'), sandbox);
  }
  const siteText = sandbox.window.PFSiteText;
  const langs = Object.keys(siteText).sort();
  const baseKeys = Object.keys(siteText.ar).sort();

  for (const lang of langs) {
    assert.deepEqual(Object.keys(siteText[lang]).sort(), baseKeys, `site/i18n/${lang}.js keys differ`);
    for (const [en, tr] of Object.entries(siteText[lang])) {
      const phEn = [...en.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      const phTr = [...String(tr).matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
      assert.deepEqual(phTr, phEn, `placeholder mismatch in ${lang} for ${en}`);
    }
  }

  const appEn = new Set();
  for (const jf of fs.readdirSync(path.join(repoDir, 'crates/proxyfilter/locales/en')).filter((f) => f.endsWith('.json'))) {
    const data = JSON.parse(fs.readFileSync(path.join(repoDir, 'crates/proxyfilter/locales/en', jf), 'utf8'));
    for (const v of Object.values(data)) if (typeof v === 'string') appEn.add(v);
  }
  const knownEn = new Set([...baseKeys, ...appEn]);

  // HTML data-en* attributes
  for (const hf of ['index.html', 'docs.html']) {
    const html = fs.readFileSync(path.join(siteDir, hf), 'utf8');
    for (const m of html.matchAll(/data-en(?:-(?:aria|placeholder|title))?="([^"]+)"/g)) {
      const en = m[1].replace(/&amp;/g, '&').replace(/&quot;/g, '"');
      assert.ok(knownEn.has(en), `${hf}: missing translation for "${en}"`);
    }
  }

  // JS L(zh, en) calls and SHOTS captions
  for (const jf of ['site.js', 'docs.js', 'demo.js', 'demo-detail.js']) {
    const src = fs.readFileSync(path.join(siteDir, 'js', jf), 'utf8');
    const reL = /\bL\(\s*(['"])((?:\\.|(?!\1).)*)\1\s*,\s*(['"])((?:\\.|(?!\3).)*)\3/g;
    for (const m of src.matchAll(reL)) {
      const en = m[4].replace(/\\(['"\\])/g, '$1');
      assert.ok(knownEn.has(en), `js/${jf}: missing translation for "${en}"`);
    }
  }
  const siteSrc = fs.readFileSync(path.join(siteDir, 'js', 'site.js'), 'utf8');
  const shotsBlock = siteSrc.split('const SHOTS = [')[1].split('];')[0];
  for (const m of shotsBlock.matchAll(/\[\s*'[^']+',\s*'[^']+',\s*'([^']+)',\s*'[^']+',\s*'([^']+)'/g)) {
    if (!['macOS', 'GNOME'].includes(m[1])) assert.ok(knownEn.has(m[1]), `SHOTS title missing translation: ${m[1]}`);
    assert.ok(knownEn.has(m[2]), `SHOTS caption missing translation: ${m[2]}`);
  }
});

test('docs.js 路径解析拒绝编码斜杠穿越并只放行白名单截图', () => {
  const docsHelper = require('../js/docs.js');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/overview-light.png'), 'shots/overview-light.png');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/platforms/macos-overview.png'), 'shots/platforms/macos-overview.png');
  assert.equal(docsHelper.mapImageSrc('README.md', 'crates/proxyfilter/resources/icons/logo-128.png'), 'assets/logo.png');
  // Percent-encoded slash / dot / backslash (including double-encoded) traversal attempts must be rejected
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/x%2f..%2f..%2fsecret.png'), '');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/x%252f..%252f..%252fsecret.png'), '');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/%2e%2e%2f%2e%2e%2fsecret.png'), '');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots/..%5c..%5csecret.png'), '');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'screenshots\\..\\..\\secret.png'), '');
  assert.equal(docsHelper.mapImageSrc('docs/INSTALL.md', 'https://evil.example/a.png'), '');
  assert.throws(() => docsHelper.resolve('docs/INSTALL.md', '%2e%2e%2fsecret.md'));
  assert.throws(() => docsHelper.resolve('docs/INSTALL.md', '..%5csecret.md'));
  assert.throws(() => docsHelper.resolve('docs/INSTALL.md', '..%255csecret.md'));
  assert.throws(() => docsHelper.resolve('docs/INSTALL.md', 'x%252f..%252fsecret.md'));
  assert.equal(docsHelper.resolve('docs/INSTALL.md', 'https://example.com/a%2fb').external, 'https://example.com/a%2fb');
});

test('RTL 样式不为目录缩进、轮播箭头或流向动画写死反向物理左偏移', () => {
  const docsCss = fs.readFileSync(path.join(siteDir, 'css', 'docs.css'), 'utf8');
  const siteCss = fs.readFileSync(path.join(siteDir, 'css', 'site.css'), 'utf8');
  assert.doesNotMatch(docsCss, /\.docs-toc\s+\.l3\s+a\s*\{[^}]*padding-left:/);
  assert.match(siteCss, /flow-rtl/);
  assert.match(siteCss, /\.car-arrow\s*\{[^}]*direction:\s*ltr/);
});

test('表格数值排序解析器不会把 IPv4:端口 当成 NaN，焦点恢复转义反斜杠与引号', () => {
  const detailSrc = fs.readFileSync(path.join(siteDir, 'js', 'demo-detail.js'), 'utf8');
  const m = detailSrc.match(/const num = \(s\) => \{[\s\S]*?\n  \};/);
  assert.ok(m, 'found num() in demo-detail.js');
  const num = vm.runInNewContext(`(function(){ ${m[0]} return num; })()`);
  assert.equal(num('192.168.1.1:80'), null);
  assert.equal(num('127.0.0.1:8765'), null);
  assert.equal(num('2001:db8::1'), null);
  assert.equal(num('12.5 KiB/s'), 12.5 * 1024);
  assert.equal(num('<1 ms'), 1);
  assert.equal(num('45 s'), 45);
  assert.equal(num('4120'), 4120);

  const demoSrc = fs.readFileSync(path.join(siteDir, 'js', 'demo.js'), 'utf8');
  assert.match(demoSrc, /key\.replace\(\/\["\\\\\]\/g/);
});

test('README、各语言 README 和安装文档里的下载表与官网版本、文件清单一致', () => {
  const { spawnSync } = require('node:child_process');
  const py = process.platform === 'win32' ? 'python' : 'python3';
  const run = spawnSync(py, ['-I', path.join(siteDir, 'tools', 'download-tables.py'), '--check'], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr || String(run.error));
});
