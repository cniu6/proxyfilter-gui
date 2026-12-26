// 文档页：读仓库里的 Markdown（发布时原样拷进 docs/），在页面里渲染。
(function () {
  'use strict';
  const $ = (s, scope) => (scope || document).querySelector(s);
  const $$ = (s, scope) => [...(scope || document).querySelectorAll(s)];
  const html = document.documentElement;
  const I18N = window.PFI18N;
  const L = I18N.t;
  const en = () => !html.lang.startsWith('zh');
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const store = {
    get(k) {
      try {
        return localStorage.getItem(k);
      } catch (e) {
        return null;
      }
    },
    set(k, v) {
      try {
        localStorage.setItem(k, v);
      } catch (e) {
        /* 隐私模式下不记忆 */
      }
    },
  };
  const REPO = 'https://github.com/cniu6/proxyfilter-gui/blob/main/';

  const GROUPS = [
    ['开始使用', 'Getting started', [['README', '项目说明', 'Overview'], ['INSTALL', '下载与安装', 'Download and install'], ['INDEX', '文档索引', 'Documentation index'], ['INSTALL_STARTUP_AND_MEMORY', '安装、自启动与内存', 'Install, startup and memory'], ['UPDATES_AND_ACCESSIBILITY', '更新与无障碍', 'Updates and accessibility'], ['UNIX_PACKAGING', 'Unix 打包', 'Unix packaging']]],
    ['分流与引擎', 'Routing and engines', [['ENGINES_AND_ROUTING', '引擎、规则与出口', 'Engines, rules and outlets'], ['RULES_PAGE', '规则页与配置档案', 'Rules page and profiles'], ['PROXY_PORTS', '独立代理端口', 'Proxy ports'], ['PROXY_CHAIN', '代理链', 'Proxy chains'], ['NODE_BATCH', '节点批量操作', 'Node batch actions'], ['TABLE_BATCH', '表格批量操作', 'Table batch actions'], ['ADVANCED_PROTECTION', '防护开关与 DNS 循环', 'Protection and DNS loops'], ['IPV6_TUN', 'IPv6 与 TUN', 'IPv6 and TUN']]],
    ['小工具', 'Tools', [['QUICK_TOOLS', '小工具', 'Quick tools'], ['PORT_LOOKUP', '端口占用', 'Port usage'], ['WIFI', '无线网络', 'Wi-Fi'], ['IP_INFO', 'IP 信息', 'IP info']]],
    ['界面与语言', 'Interface', [['APPEARANCE_AND_THEME', '外观与主题', 'Appearance and theme'], ['UI_DESIGN_SYSTEM', '界面与组件', 'UI components'], ['LOCALIZATION_AND_DIAGNOSTICS', '语言与诊断', 'Languages and diagnostics']]],
    ['开发与验收', 'Development', [['agent-readme', 'Agent 调用指南', 'Agent guide'], ['ARCHITECTURE', '架构与状态', 'Architecture'], ['TESTING', '构建与测试', 'Build and test'], ['REQUIREMENTS', '产品需求', 'Requirements'], ['ROADMAP_AND_ISSUES', '未完成事项', 'Roadmap'], ['ENGINE_COMPATIBILITY_AND_IMPLEMENTATION', '引擎技术调研', 'Engine research'], ['REFERENCES', '同类工具对照', 'References'], ['REAL_DEVICE_TESTING', '审计与待办清单', 'Audit and to-do list'], ['R12_WINDOW_ACCEPTANCE', '实窗验收记录', 'Window acceptance']]],
  ];
  const ENTRIES = GROUPS.flatMap((g) => g[2].map(([id, zh, english]) => ({ id, zh, en: english, group: g })));
  const READMES = ['zh-CN', 'zh-TW', 'en', 'ja', 'ko', 'fr', 'de', 'es', 'pt-BR', 'ru', 'uk', 'tr', 'ar', 'he'];
  const readmeLang = () => (READMES.includes(html.lang) ? html.lang : en() ? 'en' : 'zh-CN');

  // 仓库里的路径（用来解析相对链接）和发布目录里的路径。
  function paths(id) {
    if (id === 'README') id = `README.${readmeLang()}`;
    if (id === 'README.zh-CN') return { repo: 'README.md', url: 'docs/readme/README.zh-CN.md' };
    if (id.startsWith('README.')) return { repo: `docs/readme/${id}.md`, url: `docs/readme/${id}.md` };
    if (id === 'agent-readme') return { repo: 'agent-readme.md', url: 'docs/agent-readme.md' };
    return { repo: `docs/${id}.md`, url: `docs/${id}.md` };
  }
  function idOf(repo) {
    if (repo === 'README.md') return 'README.zh-CN';
    if (repo === 'agent-readme.md') return 'agent-readme';
    let m = repo.match(/^docs\/readme\/(README\.[\w-]+)\.md$/);
    if (m && READMES.includes(m[1].slice(7))) return m[1];
    m = repo.match(/^docs\/([\w-]+)\.md$/);
    return m && ENTRIES.some((e) => e.id === m[1]) ? m[1] : null;
  }
  const known = (id) => ENTRIES.some((e) => e.id === id) || READMES.some((l) => id === `README.${l}`);
  const hashFor = (id, anchor) => `#${id}${anchor ? `/${anchor}` : ''}`;
  const decode = (s) => {
    try {
      return decodeURIComponent(s);
    } catch (e) {
      return s;
    }
  };

  /* ───── 清理与改链接 ───── */
  const ALLOWED = new Set('h1 h2 h3 h4 h5 h6 p a img ul ol li table thead tbody tr th td pre code blockquote strong em b i br hr details summary sub sup kbd div span del'.split(' '));
  const DROPPED = new Set('script style iframe object embed form input button textarea select link meta base svg math template noscript'.split(' '));
  const ATTRS = new Set(['href', 'src', 'alt', 'title', 'width', 'height', 'align', 'id', 'class', 'open', 'colspan', 'rowspan', 'start']);
  const DARK_SHOTS = /^shots\/(overview|rules|connections|proxies|ports|engines|protection|settings)-(light|dark)\.png$/;

  // 解码路径并拒绝编码后的点、斜杠、反斜杠或多层编码绕过，避免在 URL 规范化后逃出允许前缀。
  function decodeRepoPath(raw) {
    let cur = raw;
    for (let i = 0; i < 8; i++) {
      if (/%(?:2e|2f|5c)/i.test(cur)) return null;
      if (!/%[0-9a-f]{2}/i.test(cur)) break;
      let next;
      try {
        next = decodeURIComponent(cur);
      } catch (e) {
        return null;
      }
      if (next === cur) break;
      cur = next;
    }
    if (/%[0-9a-f]{2}/i.test(cur) || cur.includes('\\')) return null;
    const segs = cur.split('/');
    if (segs.some((seg) => seg === '..' || seg === '.')) return null;
    return cur;
  }

  function resolve(base, href) {
    const u = new URL(href, `https://repo.invalid/${base}`);
    if (u.host !== 'repo.invalid') return { external: u.href, protocol: u.protocol };
    const repo = decodeRepoPath(u.pathname.slice(1));
    return repo === null ? null : { repo, anchor: decode(u.hash.slice(1)) };
  }

  function clean(source, id) {
    const doc = new DOMParser().parseFromString(source, 'text/html');
    const base = paths(id).repo;
    const walk = (node) => {
      for (const child of [...node.children]) {
        const tag = child.localName;
        if (DROPPED.has(tag)) {
          child.remove();
          continue;
        }
        walk(child);
        if (!ALLOWED.has(tag)) {
          child.replaceWith(...child.childNodes);
          continue;
        }
        for (const a of [...child.attributes]) {
          if (!ATTRS.has(a.name)) child.removeAttribute(a.name);
        }
        // id 和 class 只留渲染器自己生成的那几种，免得撞上页面的样式。
        if (child.hasAttribute('class') && !/^lang-[\w+-]*$/.test(child.getAttribute('class'))) child.removeAttribute('class');
        if (child.hasAttribute('id') && !/^h[1-6]$/.test(tag)) child.removeAttribute('id');
        if (child.id) child.id = `d-${child.id}`;
        if (tag === 'a' && child.hasAttribute('href')) fixLink(child, base, id);
        if (tag === 'img') fixImage(child, base);
      }
    };
    walk(doc.body);
    return doc.body.innerHTML;
  }

  function fixLink(a, base, id) {
    const href = a.getAttribute('href');
    if (href.startsWith('#')) {
      a.setAttribute('href', hashFor(id, decode(href.slice(1))));
      return;
    }
    let to;
    try {
      to = resolve(base, href);
    } catch (e) {
      a.removeAttribute('href');
      return;
    }
    if (!to) {
      a.removeAttribute('href');
      return;
    }
    if (to.external) {
      if (!/^(https?|mailto):$/.test(to.protocol)) return a.removeAttribute('href');
      a.setAttribute('href', to.external);
    } else {
      const target = idOf(to.repo);
      if (target) return a.setAttribute('href', hashFor(target, to.anchor));
      a.setAttribute('href', `${REPO}${to.repo.split('/').map(encodeURIComponent).join('/')}${to.anchor ? `#${encodeURIComponent(to.anchor)}` : ''}`);
    }
    a.setAttribute('target', '_blank');
    a.setAttribute('rel', 'noopener');
  }

  function safeShotPath(repo) {
    if (!repo.startsWith('docs/screenshots/')) return '';
    const rel = repo.slice('docs/screenshots/'.length);
    if (!rel || rel.includes('\\') || rel.includes('?') || rel.includes('#')) return '';
    const segs = rel.split('/');
    if (segs.some((seg) => !seg || seg === '.' || seg === '..')) return '';
    return `shots/${segs.map(encodeURIComponent).join('/')}`;
  }

  function fixImage(img, base) {
    let to = null;
    try {
      to = resolve(base, img.getAttribute('src') || '');
    } catch (e) {
      /* 写坏的地址按取不到处理 */
    }
    const repo = to?.repo || '';
    let src = '';
    if (repo.startsWith('docs/screenshots/')) src = safeShotPath(repo);
    else if (repo === 'crates/proxyfilter/resources/icons/logo-128.png') src = 'assets/logo.png';
    // 外站图片不加载（本页不引用任何外部资源）。
    if (!src) return img.replaceWith(img.getAttribute('alt') || '');
    img.setAttribute('src', src);
    img.setAttribute('loading', 'lazy');
  }

  function themeShots() {
    const dark = html.dataset.theme === 'dark';
    $$('#doc img').forEach((img) => {
      const m = img.getAttribute('src').match(DARK_SHOTS);
      if (m) img.setAttribute('src', `shots/${m[1]}-${dark ? 'dark' : 'light'}.png`);
    });
  }

  /* ───── 读取与渲染 ───── */
  const cache = new Map();
  function load(id) {
    const { url } = paths(id);
    if (!cache.has(url)) {
      cache.set(
        url,
        fetch(url).then((r) => {
          if (!r.ok) throw new Error(`${r.status}`);
          return r.text();
        }),
      );
      cache.get(url).catch(() => cache.delete(url));
    }
    return cache.get(url);
  }

  let current = null;
  let headings = [];
  function parseHash() {
    const raw = decode(location.hash.slice(1));
    const cut = raw.indexOf('/');
    const id = cut < 0 ? raw : raw.slice(0, cut);
    return known(id) ? { id, anchor: cut < 0 ? '' : raw.slice(cut + 1) } : { id: 'README', anchor: '' };
  }

  async function show() {
    const { id, anchor } = parseHash();
    const url = paths(id).url;
    renderSide(id);
    if (current !== url) {
      current = url;
      const article = $('#doc');
      article.setAttribute('aria-busy', 'true');
      let text;
      try {
        text = await load(id);
      } catch (e) {
        if (current !== url) return;
        current = null;
        article.removeAttribute('aria-busy');
        article.innerHTML = `<p>${L('这篇文档没读出来。', 'This document could not be loaded.')} <a class="more" href="${esc(REPO + paths(id).repo)}" target="_blank" rel="noopener">${L('在 GitHub 上看', 'Read it on GitHub')}</a></p>`;
        $('#toc').innerHTML = '';
        return;
      }
      // 读的过程中又点了别的文档。
      if (current !== url) return;
      const out = window.PFMarkdown.render(text);
      headings = out.headings;
      article.innerHTML = clean(out.html, id);
      article.removeAttribute('aria-busy');
      // 宽表格单独横向滚动。
      $$('table', article).forEach((t) => {
        const box = document.createElement('div');
        box.className = 'table-scroll';
        t.replaceWith(box);
        box.appendChild(t);
      });
      themeShots();
      renderToc(id);
      renderFoot(id);
    }
    const target = anchor && document.getElementById(`d-${anchor}`);
    if (target) target.scrollIntoView();
    else window.scrollTo(0, 0);
    const entry = ENTRIES.find((e) => e.id === (id.startsWith('README.') ? 'README' : id));
    document.title = `${L(entry.zh, entry.en)} · ProxyFilterGUI`;
    spy();
  }

  function renderSide(id) {
    const at = id.startsWith('README.') ? 'README' : id;
    $('#side-list').innerHTML = GROUPS.map(
      (g) => `<h2>${L(g[0], g[1])}</h2><ul>${g[2].map(([i, zh, english]) => `<li><a href="#${i}"${i === at ? ' aria-current="page"' : ''}>${L(zh, english)}</a></li>`).join('')}</ul>`,
    ).join('');
    const entry = ENTRIES.find((e) => e.id === at);
    $('#side-now').textContent = L(entry.zh, entry.en);
    const note = $('#doc-note');
    const chinese = en() && at !== 'README';
    note.hidden = !chinese;
    note.textContent = chinese ? L('这些文档只有中文。', 'These documents are written in Chinese. The overview is available in 14 languages.') : '';
  }

  function renderToc(id) {
    const list = headings.filter((h) => h.level === 2 || h.level === 3);
    $('#toc').innerHTML = list.length ? `<h2>${L('本页目录', 'On this page')}</h2><ul>${list.map((h) => `<li class="l${h.level}"><a href="${esc(hashFor(id, h.id))}" data-at="${esc(h.id)}">${esc(h.text)}</a></li>`).join('')}</ul>` : '';
  }

  function renderFoot(id) {
    const at = ENTRIES.findIndex((e) => e.id === (id.startsWith('README.') ? 'README' : id));
    const link = (e, label, cls) => (e ? `<a class="card ${cls}" href="#${e.id}"><small>${label}</small><b>${L(e.zh, e.en)}</b></a>` : '<span></span>');
    $('#doc-foot').innerHTML = `${link(ENTRIES[at - 1], L('上一篇', 'Previous'), 'prev')}${link(ENTRIES[at + 1], L('下一篇', 'Next'), 'next')}`;
    $('#doc-source').href = REPO + paths(id).repo;
  }

  function spy() {
    let on = '';
    for (const h of headings) {
      const el = document.getElementById(`d-${h.id}`);
      if (el && (h.level === 2 || h.level === 3) && el.getBoundingClientRect().top < 160) on = h.id;
    }
    $$('#toc a').forEach((a) => a.classList.toggle('on', a.dataset.at === on));
  }

  /* ───── 全文搜索 ───── */
  let searching = 0;
  async function search() {
    const q = $('#doc-search').value.trim().toLowerCase();
    const box = $('#doc-results');
    const ticket = ++searching;
    $('#side-list').hidden = !!q;
    box.hidden = !q;
    if (!q) return;
    box.innerHTML = `<p class="note">${L('正在查找…', 'Searching…')}</p>`;
    const found = await Promise.all(
      ENTRIES.map(async (e) => {
        let text = '';
        try {
          text = await load(e.id);
        } catch (err) {
          /* 读不到的文档跳过 */
        }
        const lines = text.split('\n');
        const line = lines.find((l) => l.toLowerCase().includes(q));
        const title = `${e.zh} ${e.en}`.toLowerCase().includes(q);
        if (!line && !title) return null;
        const plain = (line || '').replace(/<[^>]*>|[#*`|>]|\]\([^)]*\)|\[/g, ' ').replace(/\s+/g, ' ').trim();
        const hit = plain.toLowerCase().indexOf(q);
        const heading = [...lines.slice(0, line ? lines.indexOf(line) + 1 : 0)].reverse().find((l) => /^#{2,3}\s/.test(l));
        return {
          e,
          title,
          excerpt: plain.slice(Math.max(0, hit - 24), Math.max(0, hit - 24) + 80),
          anchor: heading ? window.PFMarkdown.slug(heading.replace(/^#+\s+/, '')) : '',
        };
      }),
    );
    if (ticket !== searching) return;
    const list = found.filter(Boolean).sort((a, b) => b.title - a.title);
    box.innerHTML = list.length
      ? `<ul>${list.map((r) => `<li><a href="${esc(hashFor(r.e.id, r.anchor))}"><b>${L(r.e.zh, r.e.en)}</b><span>${esc(r.excerpt)}</span></a></li>`).join('')}</ul>`
      : `<p class="note">${L('没有匹配的内容', 'Nothing found')}</p>`;
  }
  $('#doc-search').addEventListener('input', search);
  $('#doc-results').addEventListener('click', (e) => {
    if (e.target.closest('a')) $('#side').open = !narrow();
  });
  $('#side-list').addEventListener('click', (e) => {
    if (e.target.closest('a') && narrow()) $('#side').open = false;
  });

  /* ───── 主题、语言 ───── */
  const dark = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  const narrow = () => !!window.matchMedia?.('(max-width: 860px)').matches;
  let mode = store.get('pf-theme') || 'system';
  function applyTheme() {
    html.dataset.theme = mode === 'system' ? (dark && dark.matches ? 'dark' : 'light') : mode;
    $('[data-theme-icon]').setAttribute('href', `#i-${{ system: 'monitor', light: 'sun', dark: 'moon' }[mode]}`);
    themeShots();
  }
  dark?.addEventListener?.('change', applyTheme);
  $('[data-theme-cycle]').addEventListener('click', () => {
    mode = { system: 'light', light: 'dark', dark: 'system' }[mode];
    store.set('pf-theme', mode);
    applyTheme();
  });

  function relabel() {
    $('#doc-search').placeholder = L('搜索文档…', 'Search docs…');
    current = null;
    show();
    search();
  }
  document.addEventListener('pf:lang', relabel);
  I18N.menu($('.lang'));

  document.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      $('#side').open = true;
      $('#doc-search').focus();
    }
  });
  $('[data-open-search]').addEventListener('click', () => {
    $('#side').open = true;
    $('#doc-search').focus();
  });
  window.addEventListener('scroll', spy, { passive: true });
  window.addEventListener('hashchange', show);

  $('#side').open = !narrow();
  applyTheme();
  I18N.set(I18N.detect(), false);
})();
