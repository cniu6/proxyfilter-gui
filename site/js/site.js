// 页面本身的交互：主题、语言、搜索、路径试算、各个小演示。
(function () {
  'use strict';
  const $ = (s, scope) => (scope || document).querySelector(s);
  const $$ = (s, scope) => [...(scope || document).querySelectorAll(s)];
  const html = document.documentElement;
  const en = () => html.lang.startsWith('en');
  const L = (zh, english) => (en() ? english : zh);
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
  const emit = (name) => document.dispatchEvent(new CustomEvent(name));

  /* ───── 主题 ───── */
  const dark = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  let mode = store.get('pf-theme') || 'system';
  function applyTheme() {
    html.dataset.theme = mode === 'system' ? (dark && dark.matches ? 'dark' : 'light') : mode;
    $('[data-theme-icon]').setAttribute('href', `#i-${{ system: 'monitor', light: 'sun', dark: 'moon' }[mode]}`);
    $('[data-theme-cycle]').title = L(`主题：${{ system: '跟随系统', light: '浅色', dark: '深色' }[mode]}`, `Theme: ${mode}`);
    $$('#theme-seg button').forEach((b) => b.setAttribute('aria-pressed', b.dataset.mode === mode));
    applyShot();
    emit('pf:theme');
  }
  function setTheme(next) {
    mode = next;
    store.set('pf-theme', mode);
    applyTheme();
  }
  dark?.addEventListener?.('change', applyTheme);
  $('[data-theme-cycle]').addEventListener('click', () => setTheme({ system: 'light', light: 'dark', dark: 'system' }[mode]));
  $('#theme-seg').addEventListener('click', (e) => e.target.dataset.mode && setTheme(e.target.dataset.mode));

  /* ───── 语言 ───── */
  const translated = $$('[data-en]');
  translated.forEach((n) => (n.dataset.zh = n.innerHTML));
  function setLang(next) {
    html.lang = next === 'en' ? 'en' : 'zh-CN';
    store.set('pf-lang', next);
    translated.forEach((n) => (n.innerHTML = en() ? n.dataset.en : n.dataset.zh));
    document.title = L('ProxyFilterGUI · 决定每个程序的流量从哪里出去', "ProxyFilterGUI · Decide where every program's traffic goes");
    $('[data-lang-toggle]').textContent = L('English', '中文');
    renderDynamic();
    applyTheme();
    emit('pf:lang');
  }
  $('[data-lang-toggle]').addEventListener('click', () => setLang(en() ? 'zh' : 'en'));

  /* ───── 复制 ───── */
  async function copy(text, button) {
    let ok = true;
    try {
      await navigator.clipboard.writeText(text);
    } catch (e) {
      const t = Object.assign(document.createElement('textarea'), { value: text });
      document.body.appendChild(t);
      t.select();
      ok = document.execCommand && document.execCommand('copy');
      t.remove();
    }
    if (button) {
      const old = button.textContent;
      button.textContent = ok ? L('已复制', 'Copied') : L('请手动复制', 'Copy by hand');
      setTimeout(() => (button.textContent = old), 1400);
    }
  }
  document.addEventListener('click', (e) => {
    const b = e.target.closest('[data-copy]');
    if (b) copy(document.getElementById(b.dataset.copy).textContent, b);
  });

  /* ───── 路径试算 ───── */
  const form = $('#try-form');
  function renderTry() {
    const demo = window.PFDemo;
    if (!demo) return;
    const select = form.elements.proc;
    if (!select.options.length) select.innerHTML = demo.processes().map((p) => `<option>${esc(p)}</option>`).join('');
    $('#try-hosts').innerHTML = demo.targets().map((t) => `<option value="${esc(t.host)}">${esc(t.proc)}</option>`).join('');
    const conn = { proc: select.value, host: form.elements.host.value.trim(), port: +form.elements.port.value || 443, proto: form.elements.proto.value };
    const r = demo.evaluate(conn);
    const cls = r.ok ? 'ok' : 'bad';
    const hop = (label, value, c) => `<div class="hop ${c || ''}"><small>${label}</small><b>${esc(value)}</b></div>`;
    $('#route').innerHTML = [
      hop(L('应用程序', 'Program'), conn.proc),
      '<div class="wire"></div>',
      hop(L('命中', 'Matches'), r.rule, 'ok'),
      `<div class="wire${r.ok ? '' : ' off'}"></div>`,
      hop(L('出口', 'Outlet'), r.via.length ? `${r.action}${r.via.length > 1 ? ` (${r.via.join(' → ')})` : ''}` : r.action, cls),
      `<div class="wire${r.ok ? '' : ' off'}"></div>`,
      hop(L('目标', 'Target'), `${conn.host || '—'}:${conn.port}`, cls),
    ].join('');
    $('#verdict').textContent = r.ok
      ? L(`${conn.proc} 访问 ${conn.host}:${conn.port}，命中 ${r.rule}，走${r.action}。`, `${conn.proc} → ${conn.host}:${conn.port} matches ${r.rule}: ${r.action}.`)
      : L(`这条连接出不去：${r.reason}（${r.rule}）。`, `This connection does not go out: ${r.reason} (${r.rule}).`);
  }
  form.addEventListener('input', renderTry);
  form.addEventListener('submit', (e) => e.preventDefault());
  document.addEventListener('pf:config', renderTry);

  $$('[data-recipe]').forEach((b) =>
    b.addEventListener('click', () => {
      window.PFDemo.go('rules', { filter: 'all' });
      window.PFDemo.highlight(b.dataset.recipe);
    }),
  );

  /* ───── 接管方式表 ───── */
  const ENGINE_ROWS = [
    ['wld', '本地代理端口', 'Local proxy port', '无需提权', 'No elevation', 'ok'],
    ['wld', 'TUN 虚拟网卡（推荐）', 'TUN adapter (recommended)', '管理员／root；Windows 需 wintun.dll', 'admin / root; wintun.dll on Windows', 'ok'],
    ['w', 'WinDivert 拦截', 'WinDivert', '管理员和 WinDivert 驱动', 'admin and the WinDivert driver', 'ok'],
    ['l', 'nftables 按程序重定向', 'nftables redirect', 'root、nft 和 iproute2', 'root, nft, iproute2', 'ok'],
    ['l', 'eBPF 连接重定向', 'eBPF connect redirect', 'root、cgroup v2、内核 5.14+', 'root, cgroup v2, kernel 5.14+', 'ok'],
    ['d', 'pf 重定向', 'pf redirect', 'root，仅 TCP', 'root, TCP only', 'exp'],
    ['d', 'Network Extension', 'Network Extension', '自己签名打包系统扩展', 'sign and package it yourself', 'exp'],
    ['w', 'WFP 内核重定向', 'WFP kernel redirect', '微软签名的驱动，项目不附带', 'a Microsoft-signed driver, not shipped', 'exp'],
    ['w', 'Windows 防火墙规则', 'Windows firewall rules', '管理员；只能拦截或放行', 'admin; block or allow only', 'ok'],
    ['wld', '指定网卡出站', 'Direct NIC', '管理员／root', 'admin / root', 'ok'],
  ];
  let os = 'windows';
  function renderEngines() {
    const key = { windows: 'w', linux: 'l', macos: 'd' }[os];
    $('#engine-table').innerHTML = `<thead><tr><th>${L('模式', 'Mode')}</th><th>${L('需要什么', 'Requirements')}</th><th>${L('状态', 'Status')}</th></tr></thead><tbody>${ENGINE_ROWS.filter((r) => r[0].includes(key))
      .map((r) => `<tr><th>${L(r[1], r[2])}</th><td class="dim">${L(r[3], r[4])}</td><td>${r[5] === 'ok' ? `<span class="tag ok">${L('已实装', 'Implemented')}</span>` : `<span class="tag warn">${L('实验', 'Experimental')}</span>`}</td></tr>`)
      .join('')}</tbody>`;
    $$('#os-seg button').forEach((b) => b.setAttribute('aria-pressed', b.dataset.os === os));
  }
  $('#os-seg').addEventListener('click', (e) => {
    if (!e.target.dataset.os) return;
    os = e.target.dataset.os;
    renderEngines();
  });

  /* ───── 网卡叠加 ───── */
  const NICS = [
    { zh: '有线网卡', en: 'Ethernet', mbps: 300, on: true, color: 'var(--primary)' },
    { zh: '无线网络', en: 'Wi-Fi', mbps: 180, on: true, color: 'var(--teal)' },
    { zh: '手机热点', en: 'Phone hotspot', mbps: 60, on: false, color: 'var(--violet)' },
  ];
  function renderNics() {
    const max = NICS.reduce((a, n) => a + n.mbps, 0);
    const sum = NICS.reduce((a, n) => a + (n.on ? n.mbps : 0), 0);
    $('#nics').innerHTML = NICS.map((n, i) => `<label class="nic-row"><input type="checkbox" data-nic="${i}" ${n.on ? 'checked' : ''}> ${L(n.zh, n.en)}<span>${n.mbps} Mbps</span></label>`).join('');
    $('#meter').innerHTML = NICS.map((n) => `<i style="width:${n.on ? (n.mbps / max) * 100 : 0}%;background:${n.color}"></i>`).join('');
    $('#meter-note').textContent = sum ? L(`合计约 ${sum} Mbps（按多条连接分摊）`, `About ${sum} Mbps in total, spread over many connections`) : L('没有勾选网卡时使用系统默认出口', 'With none ticked, the system default is used');
  }
  $('#nics').addEventListener('change', (e) => {
    const i = e.target.dataset.nic;
    if (i === undefined) return;
    NICS[i].on = e.target.checked;
    renderNics();
    $(`[data-nic="${i}"]`).focus();
  });

  /* ───── 强调色 ───── */
  const ACCENTS = [
    ['蓝', 'Blue', '#0067c0', '#4cc2ff'],
    ['橙', 'Orange', '#b8470a', '#ffa46b'],
    ['红', 'Red', '#b4232c', '#ff8f85'],
    ['绿', 'Green', '#0b7a55', '#5fd7ab'],
    ['紫', 'Purple', '#6246ea', '#b4a6ff'],
  ];
  let accent = 0;
  function renderSwatches() {
    $('#swatches').innerHTML = ACCENTS.map((a, i) => `<button type="button" data-accent="${i}" style="background:${a[2]}" aria-pressed="${i === accent}" aria-label="${L(a[0], a[1])}" title="${L(a[0], a[1])}"></button>`).join('');
  }
  $('#swatches').addEventListener('click', (e) => {
    const i = e.target.dataset.accent;
    if (i === undefined) return;
    accent = +i;
    html.style.setProperty('--accent', ACCENTS[accent][2]);
    html.style.setProperty('--accent-dark', ACCENTS[accent][3]);
    renderSwatches();
    $(`[data-accent="${i}"]`).focus();
  });

  /* ───── 命令行对话 ───── */
  const ASKS = [
    {
      q: ['api.github.com 走哪条规则？', 'Which rule does api.github.com hit?'],
      calls: [['proxyfilter rules test --domain api.github.com --process devtool', '{"ok":true,"rule_id":"rule-6","rule_name":"dev-tools","action":{"Proxy":"auto"},"eval_ns":1420}']],
      a: ['它命中 dev-tools 这条规则，走 auto 代理组。', 'It matches the dev-tools rule and goes through the auto group.'],
    },
    {
      q: ['让 chrome 走香港节点', 'Send chrome through Hong Kong'],
      calls: [
        ['proxyfilter proxies list', '{"ok":true,"proxies":[{"id":"hk","name":"HK 01","has_auth":true}]}'],
        ['proxyfilter rules add --action proxy:hk --process chrome.exe', '{"ok":true,"rule":{"name":"chrome.exe","action":{"Proxy":"hk"}},"reloaded":true}'],
      ],
      a: ['已添加规则并热重载。节点密码没有出现在任何输出里。', 'Rule added and reloaded. The node password never appeared in the output.'],
    },
    {
      q: ['现在引擎开着吗？', 'Is the engine running?'],
      calls: [['proxyfilter status', '{"ok":true,"running":true,"engine":"Tun","listen_addr":"127.0.0.1:8765","rules_count":8}']],
      a: ['开着：TUN 模式，本机端口 127.0.0.1:8765，共 8 条规则。', 'Yes: TUN mode, local port 127.0.0.1:8765, 8 rules.'],
    },
  ];
  let ask = 0;
  let termTimers = [];
  function renderTerm(animate) {
    const item = ASKS[ask];
    termTimers.forEach(clearTimeout);
    termTimers = [];
    const parts = [
      `<div class="ask">${esc(L(...item.q))}</div>`,
      ...item.calls.map(([cmd, out]) => `<div class="call">$ ${esc(cmd)}<span class="out">${esc(out)}</span></div>`),
      `<p class="answer">${esc(L(...item.a))}</p>`,
    ];
    const box = $('#term');
    const still = !animate || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    box.innerHTML = still ? parts.join('') : parts[0];
    if (!still) parts.slice(1).forEach((p, i) => termTimers.push(setTimeout(() => box.insertAdjacentHTML('beforeend', p), 450 * (i + 1))));
    $('#asks').innerHTML = ASKS.map((a, i) => `<button type="button" class="chip" data-ask="${i}" aria-pressed="${i === ask}">${esc(L(...a.q))}</button>`).join('');
  }
  $('#asks').addEventListener('click', (e) => {
    const i = e.target.dataset.ask;
    if (i === undefined) return;
    ask = +i;
    renderTerm(true);
    $(`[data-ask="${i}"]`).focus();
  });

  /* ───── 构建命令 ───── */
  const CLONE = 'git clone https://github.com/cniu6/proxyfilter-gui.git\ncd proxyfilter-gui\ncargo build --locked --release -p proxyfilter';
  let build = 'windows';
  function block(id, text) {
    return `<div class="code"><pre id="${id}">${esc(text)}</pre><button type="button" class="btn sm" data-copy="${id}">${L('复制', 'Copy')}</button></div>`;
  }
  function renderBuild() {
    let body = '';
    if (build === 'windows') {
      body = block('cmd-main', `${CLONE}\n.\\target\\release\\proxyfilter.exe`) + `<p>${L('要用 TUN 或 WinDivert，改用打包脚本，它会下载并校验驱动（普通 cargo build 不带驱动）：', 'For TUN or WinDivert use the packaging script; it downloads and verifies the drivers, which a plain cargo build does not include:')}</p>` + block('cmd-extra', 'powershell -File installer/build.ps1 -Arch x64 -PortableOnly');
    } else if (build === 'linux') {
      body = `<p>${L('先装开发库（Debian / Ubuntu）：', 'Install the development libraries first (Debian / Ubuntu):')}</p>` + block('cmd-extra', 'sudo apt-get install -y build-essential pkg-config libfontconfig1-dev libfreetype6-dev \\\n  libsqlite3-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \\\n  libxcb1-dev libxcb-render0-dev libxcb-shm0-dev libvulkan-dev libasound2-dev') + block('cmd-main', `${CLONE}\n./target/release/proxyfilter`);
    } else {
      body = block('cmd-main', `${CLONE}\n./target/release/proxyfilter`) + `<p class="note">${L('pf 和 Network Extension 仍是实验功能；系统扩展需要你自己的 Apple 开发者签名。', 'pf and Network Extension are still experimental; the system extension needs your own Apple developer signature.')}</p>`;
    }
    $('#build-code').innerHTML = body;
    $$('#build-seg button').forEach((b) => b.setAttribute('aria-pressed', b.dataset.build === build));
  }
  $('#build-seg').addEventListener('click', (e) => {
    if (!e.target.dataset.build) return;
    build = e.target.dataset.build;
    renderBuild();
  });

  /* ───── 实拍 ───── */
  const SHOTS = [
    ['overview', '总览', 'Overview'],
    ['rules', '分流规则', 'Rules'],
    ['connections', '连接记录', 'Connections'],
    ['proxies', '代理节点', 'Proxies'],
    ['ports', '代理端口', 'Ports'],
    ['engines', '引擎', 'Engines'],
    ['protection', '高级防护', 'Protection'],
    ['settings', '设置', 'Settings'],
  ];
  let shot = 'overview';
  function applyShot() {
    const img = $('#shot');
    const src = `shots/${shot}-${html.dataset.theme === 'dark' ? 'dark' : 'light'}.png`;
    if (img.getAttribute('src') !== src) img.setAttribute('src', src);
    const s = SHOTS.find((x) => x[0] === shot);
    img.alt = L(s[1], s[2]);
  }
  function renderShotSeg() {
    $('#shot-seg').innerHTML = SHOTS.map((s) => `<button type="button" data-shot="${s[0]}" aria-pressed="${s[0] === shot}">${L(s[1], s[2])}</button>`).join('');
  }
  $('#shot-seg').addEventListener('click', (e) => {
    if (!e.target.dataset.shot) return;
    shot = e.target.dataset.shot;
    renderShotSeg();
    applyShot();
    $(`[data-shot="${shot}"]`).focus();
  });
  let box = null;
  const closeBox = () => {
    box?.remove();
    box = null;
  };
  document.addEventListener('click', (e) => {
    const z = e.target.closest('[data-zoom]');
    if (!z) return;
    const img = z.querySelector('img');
    closeBox();
    box = document.createElement('div');
    box.className = 'lightbox';
    box.tabIndex = -1;
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-label', img.alt);
    box.innerHTML = `<img src="${esc(img.getAttribute('src'))}" alt="${esc(img.alt)}">`;
    box.addEventListener('click', closeBox);
    document.body.appendChild(box);
    box.focus();
  });

  /* ───── 搜索面板（Ctrl K） ───── */
  const DOC = 'https://github.com/cniu6/proxyfilter-gui/blob/main/';
  const entries = () => [
    ...[
      ['#demo-section', '界面演示', 'Interactive demo'],
      ['#routing', '分流与路径试算', 'Routing and rule test'],
      ['#engines', '接管方式（TUN、WinDivert、eBPF…）', 'Capture engines (TUN, WinDivert, eBPF…)'],
      ['#features', '网卡叠加、代理端口、小工具', 'Adapters, proxy ports, tools'],
      ['#cli', '命令行与 AI Agent', 'CLI and agents'],
      ['#shots', '实拍界面', 'Screenshots'],
      ['#updates', '最近更新', 'Recent changes'],
      ['#build', '从源码构建', 'Build from source'],
    ].map((x) => ({ href: x[0], text: L(x[1], x[2]), kind: L('本页', 'Page') })),
    ...$$('#faq details').map((d, i) => {
      d.id = d.id || `faq-${i}`;
      return { href: `#${d.id}`, text: $('summary', d).textContent, kind: L('常见问题', 'FAQ'), body: d.textContent };
    }),
    ...[
      ['docs/INDEX.md', '文档总索引', 'Documentation index'],
      ['docs/INSTALL.md', '下载与安装', 'Download and install'],
      ['docs/ENGINES_AND_ROUTING.md', '引擎与分流', 'Engines and routing'],
      ['docs/RULES_PAGE.md', '规则页与配置档案', 'Rules page and profiles'],
      ['docs/PROXY_PORTS.md', '代理端口', 'Proxy ports'],
      ['docs/QUICK_TOOLS.md', '小工具', 'Quick tools'],
      ['docs/ARCHITECTURE.md', '架构', 'Architecture'],
      ['agent-readme.md', 'Agent 调用指南', 'Agent guide'],
    ].map((x) => ({ href: DOC + x[0], text: L(x[1], x[2]), kind: L('文档', 'Docs'), out: true })),
  ];
  let palette = null;
  let returnTo = null;
  function closePalette() {
    if (!palette) return;
    palette.remove();
    palette = null;
    returnTo?.focus?.();
  }
  function openPalette() {
    if (palette) return;
    returnTo = document.activeElement;
    const all = entries();
    palette = document.createElement('div');
    palette.className = 'palette';
    palette.innerHTML = `<div class="palette-box" role="dialog" aria-modal="true" aria-label="${L('搜索', 'Search')}"><input type="search" placeholder="${L('搜索本页、常见问题和文档…', 'Search this page, FAQ and docs…')}" aria-label="${L('搜索', 'Search')}"><ul></ul></div>`;
    document.body.appendChild(palette);
    const input = $('input', palette);
    const ul = $('ul', palette);
    let on = 0;
    let shown = [];
    const draw = () => {
      const q = input.value.trim().toLowerCase();
      shown = all.filter((e) => !q || `${e.text} ${e.body || ''}`.toLowerCase().includes(q));
      on = Math.min(on, Math.max(0, shown.length - 1));
      ul.innerHTML = shown.map((e, i) => `<li><a class="${i === on ? 'on' : ''}" href="${esc(e.href)}"${e.out ? ' target="_blank" rel="noopener"' : ''}><span>${esc(e.text)}</span><small>${e.kind}</small></a></li>`).join('') || `<li class="none">${L('没有匹配的内容', 'Nothing found')}</li>`;
      $('a.on', ul)?.scrollIntoView?.({ block: 'nearest' });
    };
    input.addEventListener('input', () => {
      on = 0;
      draw();
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        on = (on + (e.key === 'ArrowDown' ? 1 : -1) + shown.length) % (shown.length || 1);
        draw();
      } else if (e.key === 'Enter') {
        e.preventDefault();
        $('a.on', ul)?.click();
      }
    });
    palette.addEventListener('click', (e) => {
      const a = e.target.closest('a');
      if (a) {
        const target = a.getAttribute('href').startsWith('#') && $(a.getAttribute('href'));
        if (target && target.tagName === 'DETAILS') target.open = true;
        returnTo = null;
        setTimeout(closePalette, 0);
      } else if (e.target === palette) closePalette();
    });
    draw();
    input.focus();
  }
  $('[data-open-search]').addEventListener('click', openPalette);
  document.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      openPalette();
    } else if (e.key === 'Escape') {
      closePalette();
      closeBox();
    }
  });

  /* ───── 启动 ───── */
  function renderDynamic() {
    renderTry();
    renderEngines();
    renderNics();
    renderSwatches();
    renderTerm(false);
    renderBuild();
    renderShotSeg();
  }
  window.PFSite = { theme: () => mode, setTheme, setLang, copy: (text) => copy(text) };
  const wanted = store.get('pf-lang') || ((navigator.language || 'zh').toLowerCase().startsWith('zh') ? 'zh' : 'en');
  setLang(wanted);
})();
