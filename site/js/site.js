// 页面本身的交互：主题、语言、搜索、路径试算、各个小演示。
(function () {
  'use strict';
  const $ = (s, scope) => (scope || document).querySelector(s);
  const $$ = (s, scope) => [...(scope || document).querySelectorAll(s)];
  const html = document.documentElement;
  const en = () => html.lang.startsWith('en');
  // {name} 占位符由 vars 填入，方便整句翻译。
  const L = (zh, english, vars) => {
    const text = en() ? english : zh;
    return vars ? text.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m)) : text;
  };
  const still = () => !!window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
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
    $('[data-theme-cycle]').title = L('主题：{mode}', 'Theme: {mode}', { mode: { system: L('跟随系统', 'system'), light: L('浅色', 'light'), dark: L('深色', 'dark') }[mode] });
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
  const labelled = $$('[data-en-aria]');
  labelled.forEach((n) => (n.dataset.zhAria = n.getAttribute('aria-label')));
  function setLang(next) {
    html.lang = next === 'en' ? 'en' : 'zh-CN';
    store.set('pf-lang', next);
    translated.forEach((n) => (n.innerHTML = en() ? n.dataset.en : n.dataset.zh));
    labelled.forEach((n) => n.setAttribute('aria-label', en() ? n.dataset.enAria : n.dataset.zhAria));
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
      ? L('{proc} 访问 {target}，命中 {rule}，走{action}。', '{proc} → {target} matches {rule}: {action}.', { proc: conn.proc, target: `${conn.host}:${conn.port}`, rule: r.rule, action: r.action })
      : L('这条连接出不去：{reason}（{rule}）。', 'This connection does not go out: {reason} ({rule}).', { reason: r.reason, rule: r.rule });
    renderTrace(conn);
  }

  const WHY = {
    hit: ['命中，到此为止', 'Matched, checking stops'],
    disabled: ['已停用，跳过', 'Disabled, skipped'],
    after: ['不再检查', 'Not checked'],
    proc: ['程序不符', 'Program differs'],
    host: ['域名／地址不符', 'Domain or address differs'],
    port: ['端口不符', 'Port differs'],
    proto: ['协议不符', 'Protocol differs'],
  };
  let traceKey = '';
  function renderTrace(conn) {
    const rows = window.PFDemo.trace(conn);
    const box = $('#trace');
    const key = JSON.stringify(conn) + html.lang;
    box.classList.toggle('animate', key !== traceKey);
    traceKey = key;
    box.innerHTML = rows
      .map((r, i) => `<li class="${r.why === 'hit' ? 'hit' : r.why === 'after' ? 'after' : ''}" style="animation-delay:${i * 60}ms"><span>${r.n || '∗'}</span><span>${esc(r.name)}${r.why === 'hit' ? ` → ${esc(r.action)}` : ''}</span><small>${L(...WHY[r.why])}</small></li>`)
      .join('');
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
    $('#meter-note').textContent = sum ? L('合计约 {sum} Mbps（按多条连接分摊）', 'About {sum} Mbps in total, spread over many connections', { sum }) : L('没有勾选网卡时使用系统默认出口', 'With none ticked, the system default is used');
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
    const plain = !animate || still();
    box.innerHTML = plain ? parts.join('') : parts[0];
    if (!plain) parts.slice(1).forEach((p, i) => termTimers.push(setTimeout(() => box.insertAdjacentHTML('beforeend', p), 450 * (i + 1))));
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

  /* ───── 实拍轮播 ───── */
  const SHOTS = [
    ['overview', '总览', 'Overview', '实时速率、直连与代理占比、按应用累计流量。', 'Live rates, the direct and proxied share, and totals per application.'],
    ['rules', '分流规则', 'Rules', '一张自上而下的规则表，可拖动排序、按程序分组。', 'One top-to-bottom rule table; drag to reorder, group by program.'],
    ['connections', '连接记录', 'Connections', '哪个程序连了哪里、命中哪条规则、走哪个出口。', 'Which program connected where, which rule matched, which outlet it used.'],
    ['proxies', '代理节点', 'Proxies', '节点、代理组和代理链，测速后能看到延迟。', 'Nodes, groups and chains, with measured latency.'],
    ['ports', '代理端口', 'Ports', '多个本地 HTTP／SOCKS 入口，各走各的出口。', 'Several local HTTP or SOCKS listeners, each with its own outlet.'],
    ['engines', '引擎', 'Engines', '选择接管方式，查看每种方式需要什么。', 'Pick a capture mode and see what each one needs.'],
    ['protection', '高级防护', 'Protection', 'DNS、FakeIP 和防泄漏相关的开关。', 'DNS, FakeIP and leak protection switches.'],
    ['settings', '设置', 'Settings', '语言、主题、开机启动和配置加密。', 'Language, theme, start at boot and configuration encryption.'],
    ['platforms/macos-overview', 'macOS', 'macOS', 'macOS 上的主窗口。', 'The main window on macOS.', true],
    ['platforms/macos-tray', 'macOS 托盘', 'macOS tray', 'macOS 菜单栏里的快捷菜单。', 'The menu bar menu on macOS.', true],
    ['platforms/linux-wayland-gnome', 'GNOME', 'GNOME', 'Linux GNOME Wayland 下的窗口。', 'The window on Linux with GNOME Wayland.', true],
    ['platforms/linux-kde-tray', 'KDE 托盘', 'KDE tray', 'Linux KDE Plasma 的托盘菜单。', 'The tray menu on Linux with KDE Plasma.', true],
  ];
  const carousel = $('#carousel');
  const stage = $('#car-stage');
  const thumbs = $('#car-thumbs');
  let shot = 0;
  let playing = !still();
  const shotSrc = (s) => (s[5] ? `shots/${s[0]}.png` : `shots/${s[0]}-${html.dataset.theme === 'dark' ? 'dark' : 'light'}.png`);
  stage.innerHTML = SHOTS.map((s, i) => `<figure class="slide" data-slide="${i}"><img alt="" loading="lazy"></figure>`).join('');
  const slides = $$('.slide', stage);
  function applyShot() {
    slides.forEach((slide, i) => {
      const img = slide.firstChild;
      const src = shotSrc(SHOTS[i]);
      if (img.getAttribute('src') !== src) img.setAttribute('src', src);
      img.alt = L(SHOTS[i][1], SHOTS[i][2]);
    });
    $$('img', thumbs).forEach((img, i) => img.setAttribute('src', shotSrc(SHOTS[i])));
  }
  function renderShot() {
    const n = SHOTS.length;
    slides.forEach((slide, i) => {
      let pos = (i - shot + n) % n;
      if (pos > n / 2) pos -= n;
      slide.dataset.pos = Math.max(-2, Math.min(2, pos));
      slide.setAttribute('aria-hidden', pos !== 0);
    });
    const s = SHOTS[shot];
    $('#car-caption').innerHTML = `<b>${esc(L(s[1], s[2]))}</b><span>${esc(L(s[3], s[4]))}</span>`;
    $$('button', thumbs).forEach((b, i) => {
      b.setAttribute('aria-selected', i === shot);
      b.tabIndex = i === shot ? 0 : -1;
    });
    const active = thumbs.children[shot];
    // 只横向滚动缩略图条，不能让整页跳动。
    if (active) thumbs.scrollTo?.({ left: active.offsetLeft - thumbs.offsetLeft - (thumbs.clientWidth - active.clientWidth) / 2, behavior: 'smooth' });
  }
  function renderThumbs() {
    thumbs.innerHTML = SHOTS.map((s, i) => `<button type="button" role="tab" data-shot="${i}"><img src="${shotSrc(s)}" alt="" loading="lazy">${esc(L(s[1], s[2]))}<i></i></button>`).join('');
    renderShot();
  }
  function showShot(i) {
    shot = (i + SHOTS.length) % SHOTS.length;
    renderShot();
  }
  function renderPlay() {
    carousel.classList.toggle('playing', playing);
    const label = playing ? L('暂停自动轮播', 'Pause the slideshow') : L('开始自动轮播', 'Start the slideshow');
    $('#car-play').setAttribute('aria-label', label);
    $('#car-play').title = label;
    $('#car-play use').setAttribute('href', playing ? '#i-pause' : '#i-play');
  }
  $('#car-play').addEventListener('click', () => {
    playing = !playing;
    renderPlay();
  });
  // 进度条走完就换下一张；悬停、聚焦、看大图或滚出屏幕时进度条停住。
  thumbs.addEventListener('animationend', (e) => {
    if (e.animationName === 'fill') showShot(shot + 1);
  });
  const holds = new Set();
  const hold = (why, on) => {
    holds[on ? 'add' : 'delete'](why);
    carousel.classList.toggle('held', holds.size > 0);
  };
  stage.addEventListener('pointerenter', () => hold('hover', true));
  stage.addEventListener('pointerleave', () => hold('hover', false));
  carousel.addEventListener('focusin', (e) => hold('focus', !!e.target.matches?.(':focus-visible')));
  carousel.addEventListener('focusout', () => hold('focus', false));
  thumbs.addEventListener('click', (e) => {
    const b = e.target.closest('[data-shot]');
    if (b) showShot(+b.dataset.shot);
  });
  $$('[data-car]').forEach((b) => b.addEventListener('click', () => showShot(shot + +b.dataset.car)));
  carousel.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    showShot(shot + (e.key === 'ArrowRight' ? 1 : -1));
    if (thumbs.contains(e.target)) thumbs.children[shot].focus({ preventScroll: true });
  });
  let swipeFrom = null;
  let swiped = false;
  stage.addEventListener('pointerdown', (e) => {
    swipeFrom = e.clientX;
    swiped = false;
  });
  stage.addEventListener('pointerup', (e) => {
    if (swipeFrom === null) return;
    const dx = e.clientX - swipeFrom;
    swipeFrom = null;
    if (Math.abs(dx) < 40) return;
    swiped = true;
    showShot(shot + (dx < 0 ? 1 : -1));
  });
  stage.addEventListener('dragstart', (e) => e.preventDefault());
  stage.addEventListener('click', (e) => {
    const slide = e.target.closest('.slide');
    if (!slide || swiped) return;
    if (+slide.dataset.slide === shot) zoom(slide.firstChild);
    else showShot(+slide.dataset.slide);
  });

  let box = null;
  const closeBox = () => {
    box?.remove();
    box = null;
    hold('zoom', false);
  };
  function zoom(img) {
    closeBox();
    box = document.createElement('div');
    box.className = 'lightbox';
    box.tabIndex = -1;
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-label', img.alt);
    box.innerHTML = `<img src="${esc(img.getAttribute('src'))}" alt="${esc(img.alt)}">`;
    box.addEventListener('click', closeBox);
    document.body.appendChild(box);
    hold('zoom', true);
    box.focus();
  }

  /* ───── 分流写法说明 ───── */
  const tb = (head, rows) => `<div class="table-card"><table class="cmp"><thead><tr>${head.map((h) => `<th>${L(...h)}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c, i) => (i ? `<td>${c}</td>` : `<th>${c}</th>`)).join('')}</tr>`).join('')}</tbody></table></div>`;
  const ul = (items) => `<ul>${items.map((i) => `<li>${i}</li>`).join('')}</ul>`;
  const c = (t) => `<code>${t}</code>`;
  const GUIDES = {
    order: () =>
      `<h3>${L('自上而下，第一条命中就停', 'Top to bottom, the first match wins')}</h3>` +
      ul([
        L('每条规则有一个整数优先级，数字大的先判定；同样大小按列表顺序。', 'Each rule has an integer priority; higher numbers go first, ties keep the list order.'),
        L('拖动排序或置顶、置底时，优先级按新位置重新排。', 'Dragging a rule, or moving it to the top or bottom, renumbers priorities to match the new position.'),
        L('一条规则被更靠前的启用规则完全盖住时，表里会标出“被 #K 遮蔽”。', 'When an earlier enabled rule covers a rule completely, the table marks it as shadowed by #K.'),
        L('全都没命中时走默认规则，默认是直连。', 'If nothing matches, the default rule applies; it is direct unless you change it.'),
        L('改动保存后立即生效，不用重启引擎。', 'Changes take effect as soon as they are saved; the engine does not restart.'),
      ]),
    fields: () =>
      `<h3>${L('字段之间是“且”，字段内多项是“或”', 'Fields are ANDed, items inside a field are ORed')}</h3><p>${L('多项用分号分开。留空的字段不参与判断。', 'Separate items with a semicolon. An empty field is ignored.')}</p>` +
      tb(
        [['条件', 'Condition'], ['可以这样写', 'You can write'], ['注意', 'Note']],
        [
          [L('程序', 'Program'), `${c('editor.exe')} ${c('edit*.exe')} ${c('C:\\Apps\\?ditor.exe')}`, L('不分大小写；查不到进程的连接不会命中带程序条件的规则', 'Case-insensitive; a connection whose process is unknown never matches a program condition')],
          [L('域名', 'Domain'), `${c('example.org')} ${c('.example.org')} ${c('*.example.org')} ${c('*example*')}`, L('点开头和 *. 开头包含根域名和子域，不会匹配 badexample.org', 'A leading dot or *. covers the domain and its subdomains, not badexample.org')],
          [L('地址', 'Address'), `${c('10.0.0.0/8')} ${c('192.168.1.10-192.168.1.20')} ${c('192.168.*.*')} ${c('fc00::/7')}`, L('需要已知目标 IP；客户端只给域名时本机不会额外解析', 'Needs a known target IP; no extra lookup is made when a client sends only a name')],
          [L('端口', 'Port'), `${c('443')} ${c('8000-8099')} ${c('80; 443')}`, L('范围 1–65535', '1 to 65535')],
          [L('协议', 'Protocol'), `${c('TCP')} ${c('UDP')} ${c('QUIC')} ${c('ICMP')} ${L('任意', 'Any')}`, L('标为 QUIC 的请求也能匹配 UDP 规则', 'A request marked as QUIC also matches UDP rules')],
        ],
      ),
    actions: () =>
      `<h3>${L('命中之后往哪走', 'Where a matched connection goes')}</h3>` +
      tb(
        [['动作', 'Action'], ['做什么', 'What it does']],
        [
          [L('直连', 'Direct'), L('不经过代理', 'No proxy')],
          [L('阻断', 'Block'), L('拒绝连接，应用立即收到失败', 'Refuses the connection; the program sees the failure at once')],
          [L('代理节点', 'Proxy node'), 'SOCKS5 · SOCKS4a · HTTP · HTTPS · Shadowsocks'],
          [L('代理组', 'Group'), L('手动、自动最快、故障转移、负载均衡、随机', 'Manual, fastest, failover, load balance or random')],
          [L('代理链', 'Chain'), L('多跳依次转发，只走 TCP', 'Several hops in order, TCP only')],
          [L('指定网卡', 'Specific adapter'), L('从选定的网卡直连出去', 'Goes out directly through the chosen adapter')],
        ],
      ) +
      `<p>${L('指定了代理、阻断或网卡的连接，出错时直接失败，不会悄悄改走直连。代理类动作还能单独指定出口网卡。', 'A connection sent to a proxy, block or adapter fails when something goes wrong; it is never quietly sent direct. Proxy actions can also name the adapter to use.')}</p>`,
    hosts: () =>
      `<h3>${L('域名和地址一起填', 'Filling in both domain and address')}</h3>` +
      ul([
        L('在编辑器里两栏都填，保存后是“任一命中”即可。', 'When the editor saves a rule with both, either one is enough.'),
        L('旧配置里可能是“两者同时满足”。走代理端口的域名请求不带 IP，这样的规则通常不会命中，编辑器会提示并给出“改为任一匹配”按钮。', 'Older configurations may require both. A name sent to a proxy port carries no IP, so such a rule rarely matches; the editor warns and offers a button to switch to either.'),
      ]),
    udp: () =>
      `<h3>${L('UDP 和 QUIC 可以单独处理', 'UDP and QUIC can be handled separately')}</h3>` +
      ul([
        L('协议为“任意”的规则可以给 UDP／QUIC 另设动作和出口网卡，例如网页走香港、语音走东京。', 'A rule with protocol Any can give UDP and QUIC their own action and adapter, for example web through Hong Kong and voice through Tokyo.'),
        L('节点不支持 UDP 时连接失败，不改走直连。', 'If the node has no UDP, the connection fails instead of going direct.'),
        L('代理链只走 TCP；需要 UDP 的规则在“UDP 单独动作”里另选节点或直连。', 'Chains carry TCP only; give UDP another node or direct in the separate UDP action.'),
        L('想让浏览器退回 TCP，可以用“阻断 QUIC（UDP 443）”模板。', 'To make browsers fall back to TCP, use the Block QUIC (UDP 443) template.'),
      ]),
    sniff: () =>
      `<h3>${L('只看得到 IP 时，怎么按域名分流', 'Routing by domain when only the IP is visible')}</h3>` +
      ul([
        L('TUN、eBPF、WinDivert 等方式只看得到目标 IP。程序从连接最开头的几个字节里读域名：TLS 的 SNI、HTTP 的 Host、QUIC 的首个包。字节只读不改。', 'TUN, eBPF, WinDivert and similar modes see only the IP. The app reads the name from the first bytes: TLS SNI, the HTTP Host header or the first QUIC packet. The bytes are not changed.'),
        L('只有某条域名规则可能改变结果时才读，其余连接照常立即判定。', 'It reads only when a domain rule could change the result; other connections are decided at once.'),
        L('加密的 ClientHello（ECH）只露出外层域名。要按这类域名分流，启用 FakeIP。', 'With Encrypted ClientHello only the outer name shows. To route such names, turn on FakeIP.'),
      ]),
  };
  let guide = 'order';
  function renderGuide() {
    $('#guide').innerHTML = GUIDES[guide]() + `<p class="note"><a href="${DOC}docs/ENGINES_AND_ROUTING.md" target="_blank" rel="noopener">${L('完整边界说明（仓库文档）→', 'Full details in the repository docs →')}</a></p>`;
    $$('#guide-seg button').forEach((b) => b.setAttribute('aria-selected', b.dataset.guide === guide));
  }
  $('#guide-seg').addEventListener('click', (e) => {
    const b = e.target.closest('[data-guide]');
    if (!b) return;
    guide = b.dataset.guide;
    renderGuide();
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

  /* ───── 滚动、悬停动效 ───── */
  const TOOLS = [['按程序分流', 'Rules per program'], ['按域名分流', 'Rules by domain'], ['按 IP 网段分流', 'Rules by IP range'], ['代理组', 'Proxy groups'], ['代理链', 'Proxy chains'], ['TUN 接管', 'TUN capture'], ['WinDivert', 'WinDivert'], ['eBPF', 'eBPF'], ['nftables', 'nftables'], ['FakeIP DNS', 'FakeIP DNS'], ['多网卡叠加', 'Multiple adapters'], ['连接记录', 'Connection log'], ['流量图表', 'Traffic charts'], ['命令行', 'CLI'], ['规则导入导出', 'Import and export']];
  function renderMarquee() {
    const items = TOOLS.map((t) => `<span>${esc(L(...t))}</span>`).join('');
    $('#marquee').innerHTML = `<div class="marquee-track">${items}${items}</div>`;
  }
  const nav = $('.nav');
  const sections = $$('.nav-links a').map((a) => [a, $(a.getAttribute('href'))]);
  let ticking = false;
  function onScroll() {
    ticking = false;
    const y = window.scrollY || 0;
    const room = html.scrollHeight - window.innerHeight;
    nav.classList.toggle('scrolled', y > 10);
    $('#progress').style.transform = `scaleX(${room > 0 ? Math.min(1, y / room) : 0})`;
    const current = sections.filter(([, s]) => s.getBoundingClientRect().top < window.innerHeight * 0.45).pop();
    sections.forEach(([a]) => a.classList.toggle('on', a === current?.[0]));
  }
  window.addEventListener(
    'scroll',
    () => {
      if (ticking) return;
      ticking = true;
      requestAnimationFrame(onScroll);
    },
    { passive: true },
  );
  // 光斑跟着指针走。
  document.addEventListener(
    'pointermove',
    (e) => {
      const card = e.target.closest?.('.card.hover');
      if (!card) return;
      const r = card.getBoundingClientRect();
      card.style.setProperty('--mx', `${e.clientX - r.left}px`);
      card.style.setProperty('--my', `${e.clientY - r.top}px`);
    },
    { passive: true },
  );
  function countUp(el) {
    const end = +el.dataset.count;
    const t0 = performance.now();
    const tick = (t) => {
      const k = Math.min(1, (t - t0) / 900);
      el.textContent = Math.round(end * (1 - (1 - k) ** 3));
      if (k < 1) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }
  if (window.IntersectionObserver) {
    if (!still()) {
      html.classList.add('js');
      const seen = new IntersectionObserver(
        (list) =>
          list.forEach((x) => {
            if (!x.isIntersecting) return;
            x.target.classList.add('in');
            seen.unobserve(x.target);
            $$('[data-count]', x.target).forEach(countUp);
          }),
        { rootMargin: '0px 0px -8% 0px' },
      );
      $$('.reveal').forEach((n) => seen.observe(n));
    }
    // 轮播滚出屏幕时不空转。
    new IntersectionObserver((list) => hold('offscreen', !list[0].isIntersecting), { threshold: 0.25 }).observe(carousel);
  }

  /* ───── 启动 ───── */
  function renderDynamic() {
    renderTry();
    renderEngines();
    renderNics();
    renderSwatches();
    renderTerm(false);
    renderBuild();
    renderThumbs();
    renderPlay();
    renderGuide();
    renderMarquee();
  }
  window.PFSite = { theme: () => mode, setTheme, setLang, copy: (text) => copy(text) };
  const wanted = store.get('pf-lang') || ((navigator.language || 'zh').toLowerCase().startsWith('zh') ? 'zh' : 'en');
  setLang(wanted);
  onScroll();
})();
