// 可直接操作的界面演示。全部是浏览器里的模拟数据：不发任何网络请求，刷新页面即复原。
(function () {
  'use strict';
  const E = window.PFEngine;
  const root = document.getElementById('demo');
  if (!root || !E) return;

  const en = () => document.documentElement.lang.startsWith('en');
  const L = (zh, english) => (en() ? english : zh);
  const tx = (v) => (v && typeof v === 'object' ? v[en() ? 'en' : 'zh'] : v);
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const icon = (name) => `<svg class="ico" aria-hidden="true"><use href="#i-${name}"/></svg>`;
  const bytes = (n) => (n < 1024 ? `${Math.round(n)} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KiB` : `${(n / 1048576).toFixed(1)} MiB`);
  const rate = (n) => `${bytes(n)}/s`;

  /* ───────── 数据 ───────── */

  const net = {
    nodes: {
      hk: { name: { zh: '香港 01', en: 'Hong Kong 01' }, proto: 'SOCKS5', udp: true, up: true, addr: '198.51.100.10:1080', ms: 38 },
      tk: { name: { zh: '东京 02', en: 'Tokyo 02' }, proto: 'Shadowsocks', udp: true, up: true, addr: '198.51.100.22:8388', ms: 61 },
      sg: { name: { zh: '新加坡 03', en: 'Singapore 03' }, proto: 'SOCKS5', udp: true, up: true, addr: '198.51.100.31:1080', ms: 72 },
      la: { name: { zh: '洛杉矶 04', en: 'Los Angeles 04' }, proto: 'HTTPS', udp: false, up: true, addr: '198.51.100.44:443', ms: 156 },
    },
    groups: {
      auto: { name: { zh: '自动选择', en: 'Auto' }, mode: 'failover', members: ['hk', 'tk'] },
      media: { name: { zh: '流媒体', en: 'Streaming' }, mode: 'manual', members: ['sg', 'la'], selected: 'sg' },
    },
    chains: { hkla: { name: { zh: '香港转洛杉矶', en: 'HK → LA' }, hops: ['hk', 'la'] } },
    nics: {
      wlan: { name: { zh: '无线网络', en: 'Wi-Fi' }, ip: '192.168.1.23', up: true },
      eth: { name: { zh: '有线网卡', en: 'Ethernet' }, ip: '192.168.2.5', up: true },
    },
  };

  const rules = [
    { id: 'ads', name: { zh: '广告与跟踪', en: 'Ads and trackers' }, procs: '', hosts: '*.ads.test; *.track.example', ports: '', proto: 'any', action: 'block', enabled: true, hits: 0 },
    { id: 'lan', name: { zh: '局域网直连', en: 'LAN stays direct' }, procs: '', hosts: '192.168.0.0/16; 10.0.0.0/8', ports: '', proto: 'any', action: 'direct', enabled: true, hits: 0 },
    { id: 'db', name: { zh: '数据库禁止外连', en: 'No external database' }, procs: '', hosts: '', ports: '3306', proto: 'tcp', action: 'block', enabled: true, hits: 0 },
    { id: 'web', name: { zh: '浏览器走香港', en: 'Browser via Hong Kong' }, procs: 'browser', hosts: '', ports: '', proto: 'any', action: 'proxy:hk', enabled: true, hits: 0 },
    { id: 'music', name: { zh: '音乐走东京', en: 'Music via Tokyo' }, procs: 'musicbox', hosts: '', ports: '', proto: 'any', action: 'proxy:tk', enabled: true, hits: 0 },
    { id: 'dev', name: { zh: '开发工具自动选择', en: 'Dev tools auto' }, procs: 'devtool', hosts: '', ports: '', proto: 'any', action: 'group:auto', enabled: true, hits: 0 },
    { id: 'game', name: { zh: '游戏语音走东京', en: 'Game voice via Tokyo' }, procs: 'game', hosts: '', ports: '', proto: 'any', action: 'proxy:hk', udp: 'proxy:tk', enabled: true, hits: 0 },
    { id: 'dl', name: { zh: '下载走第二张网卡', en: 'Downloads on 2nd NIC' }, procs: 'downloader', hosts: '', ports: '', proto: 'any', action: 'nic:eth', enabled: true, hits: 0 },
    { id: 'media', name: { zh: '视频走流媒体组', en: 'Video via streaming group' }, procs: '', hosts: '*.video.example', ports: '', proto: 'tcp', action: 'group:media', enabled: false, hits: 0 },
  ];

  const flows = [
    { proc: 'browser', host: 'news.example.com', ip: '203.0.113.10', port: 443, proto: 'tcp', kib: 90 },
    { proc: 'browser', host: 'live.video.example', ip: '203.0.113.24', port: 443, proto: 'udp', kib: 150 },
    { proc: 'browser', host: 'cdn.ads.test', ip: '203.0.113.66', port: 443, proto: 'tcp', kib: 4 },
    { proc: 'browser', host: '192.168.1.1', ip: '192.168.1.1', port: 80, proto: 'tcp', kib: 3 },
    { proc: 'musicbox', host: 'stream.music.example', ip: '203.0.113.80', port: 443, proto: 'tcp', kib: 46 },
    { proc: 'devtool', host: 'api.github.com', ip: '203.0.113.91', port: 443, proto: 'tcp', kib: 22 },
    { proc: 'devtool', host: 'db.example.net', ip: '198.51.100.90', port: 3306, proto: 'tcp', kib: 6 },
    { proc: 'game', host: 'voice.game.example', ip: '203.0.113.120', port: 27015, proto: 'udp', kib: 26 },
    { proc: 'game', host: 'match.game.example', ip: '203.0.113.121', port: 443, proto: 'tcp', kib: 11 },
    { proc: 'chat', host: 'im.example.org', ip: '203.0.113.140', port: 443, proto: 'tcp', kib: 5 },
    { proc: 'downloader', host: 'mirror.example.org', ip: '203.0.113.200', port: 443, proto: 'tcp', kib: 320 },
  ];

  const APP_COLORS = { browser: '#2563eb', musicbox: '#db2777', devtool: '#475569', game: '#7c3aed', chat: '#16a34a', downloader: '#ea580c' };
  const appIcon = (p) => `<span class="app-ico" style="background:${APP_COLORS[p] || '#64748b'}">${esc((p[0] || '?').toUpperCase())}</span>`;

  const S = {
    page: 'overview',
    nav: 'side',
    running: true,
    paused: false,
    os: 'windows',
    main: 'tun',
    mixed: true,
    wfp: false,
    def: { action: 'direct', hits: 0 },
    policy: { udp: 'follow', quic: 'follow', ipv6: true, loop: true, exempt: true, max: 8192 },
    ports: [
      { id: 'p0', name: { zh: '默认端口', en: 'Default port' }, addr: '127.0.0.1:8765', route: 'rules', on: true, main: true },
      { id: 'p1', name: { zh: '浏览器专用', en: 'Browser only' }, addr: '127.0.0.1:8761', route: 'rules', on: true },
      { id: 'p2', name: { zh: '固定走东京', en: 'Always Tokyo' }, addr: '127.0.0.1:8763', route: 'proxy:tk', on: false },
    ],
    conns: [],
    seq: 0,
    hist: [],
    total: { direct: 0, proxy: 0, nic: 0, down: 0, up: 0 },
    apps: {},
    nodeBytes: {},
    blocked: 0,
    opened: 0,
    view: 'list',
    filter: 'all',
    search: '',
    sel: null,
    modal: null,
    confirmDel: null,
    tool: 'ports',
    toolOut: null,
    hover: null,
    hidden: false,
    tray: false,
    flash: null,
    testing: false,
  };

  /* ───────── 分流与模拟 ───────── */

  const actionLabel = (action) => {
    const [kind, id] = String(action).split(':');
    if (kind === 'direct') return L('直连', 'Direct');
    if (kind === 'block') return L('阻断', 'Block');
    if (kind === 'nic') return `${L('网卡', 'NIC')} · ${tx(net.nics[id]?.name) || id}`;
    if (kind === 'group') return `${L('代理组', 'Group')} · ${tx(net.groups[id]?.name) || id}`;
    if (kind === 'chain') return `${L('代理链', 'Chain')} · ${tx(net.chains[id]?.name) || id}`;
    return `${L('代理', 'Proxy')} · ${tx(net.nodes[id]?.name) || id}`;
  };
  const actions = () => [
    'direct',
    'block',
    ...Object.keys(net.nodes).map((k) => `proxy:${k}`),
    ...Object.keys(net.groups).map((k) => `group:${k}`),
    ...Object.keys(net.chains).map((k) => `chain:${k}`),
    ...Object.keys(net.nics).map((k) => `nic:${k}`),
  ];
  const actionOptions = (current) => actions().map((a) => `<option value="${a}"${a === current ? ' selected' : ''}>${esc(actionLabel(a))}</option>`).join('');

  const REASONS = {
    'rule-block': ['规则阻断', 'Blocked by rule'],
    'quic-dropped': ['丢弃 UDP 443', 'UDP 443 dropped'],
    'udp-blocked': ['UDP 策略拦截', 'Blocked by UDP policy'],
    'node-down': ['节点连不上，不回退直连', 'Node unreachable, no direct fallback'],
    'udp-unsupported': ['该节点不支持 UDP', 'Node has no UDP'],
    'chain-no-udp': ['代理链只走 TCP', 'Chains carry TCP only'],
    'nic-missing': ['网卡离线', 'NIC offline'],
    missing: ['出口不存在', 'Outlet missing'],
  };
  const reason = (r) => (REASONS[r] ? L(...REASONS[r]) : '');

  const decide = (conn) => {
    const hit = E.match(rules, S.def.action, conn);
    return Object.assign(hit, { out: E.resolve(hit.action, net, conn, S.policy) });
  };

  function open(flow) {
    const { rule, action, out } = decide(flow);
    if (rule) rule.hits++;
    else S.def.hits++;
    const state = out.ok ? 'active' : out.reason === 'rule-block' || out.reason.includes('block') || out.reason === 'quic-dropped' ? 'blocked' : 'failed';
    if (state === 'blocked') S.blocked++;
    S.opened++;
    S.conns.push({ id: ++S.seq, flow, rule: rule ? rule.id : null, action, out, state, down: 0, up: 0, dr: 0, ur: 0, age: 0 });
    if (S.conns.length > 60) {
      const old = S.conns.findIndex((c) => c.state !== 'active');
      S.conns.splice(old < 0 ? 0 : old, 1);
    }
  }

  const activeConns = () => S.conns.filter((c) => c.state === 'active');
  const ruleName = (id) => (id ? tx(rules.find((r) => r.id === id)?.name) || id : L('默认规则', 'Default rule'));

  // 配置一变，连接像真实程序那样重连一遍，马上能看到新的走向。
  function reconnect() {
    for (const c of S.conns) if (c.state === 'active') Object.assign(c, { state: 'closed', dr: 0, ur: 0 });
    S.conns = S.conns.slice(-18);
    if (S.running) flows.forEach(open);
    step(0.35);
    document.dispatchEvent(new CustomEvent('pf:config'));
  }

  function step(weight) {
    let down = 0;
    let up = 0;
    let direct = 0;
    let proxy = 0;
    for (const c of S.conns) {
      if (c.state !== 'active') continue;
      const jitter = 0.65 + Math.random() * 0.7;
      c.dr = c.flow.kib * 1024 * jitter * (weight || 1);
      c.ur = c.dr * (c.flow.proto === 'udp' ? 0.45 : 0.14);
      c.down += c.dr;
      c.up += c.ur;
      c.age++;
      down += c.dr;
      up += c.ur;
      const sum = c.dr + c.ur;
      const kind = c.out.kind;
      if (kind === 'direct') {
        direct += sum;
        S.total.direct += sum;
      } else if (kind === 'nic') {
        direct += sum;
        S.total.nic += sum;
      } else {
        proxy += sum;
        S.total.proxy += sum;
        for (const n of c.out.path) S.nodeBytes[n] = (S.nodeBytes[n] || 0) + sum;
      }
      S.apps[c.flow.proc] = (S.apps[c.flow.proc] || 0) + sum;
    }
    S.total.down += down;
    S.total.up += up;
    S.hist.push({ t: new Date(), down, up, direct, proxy, active: activeConns().length, eval: 6 + Math.random() * 6 });
    if (S.hist.length > 60) S.hist.shift();
  }

  // 启动时先铺满一分钟的历史，图表一打开就有内容。
  function seed() {
    flows.forEach(open);
    for (let i = 0; i < 45; i++) {
      step(1);
      S.hist[S.hist.length - 1].t = new Date(Date.now() - (45 - i) * 1000);
    }
  }

  /* ───────── 画图 ───────── */

  function area(values, w, h, color, max) {
    if (values.length < 2) return '';
    const top = max || Math.max(...values, 1) * 1.15;
    const x = (i) => ((i / (values.length - 1)) * w).toFixed(1);
    const y = (v) => (h - 2 - (v / top) * (h - 6)).toFixed(1);
    const line = values.map((v, i) => `${i ? 'L' : 'M'}${x(i)} ${y(v)}`).join('');
    return `<path d="${line}L${w} ${h}L0 ${h}Z" fill="${color}" fill-opacity="0.14"/><path d="${line}" fill="none" stroke="${color}" stroke-width="1.6" vector-effect="non-scaling-stroke"/>`;
  }
  const spark = (values, color, h = 38) => `<svg viewBox="0 0 200 ${h}" preserveAspectRatio="none" aria-hidden="true">${area(values, 200, h, color)}</svg>`;

  function band() {
    const last = S.hist[S.hist.length - 1] || { down: 0, up: 0, active: 0, eval: 0 };
    const col = (label, color, value, unit, sub, series, extra) => `
      <div><div class="lbl"><span><i style="background:${color}"></i>${label}</span><small class="hide-mid">${extra || ''}</small></div>
      <div class="num">${value}<small>${unit}</small></div><div class="sub">${sub}</div>${spark(series, color)}</div>`;
    const split = (n) => bytes(n).split(' ');
    const [dv, du] = split(last.down);
    const [uv, uu] = split(last.up);
    const peak = (k) => bytes(Math.max(0, ...S.hist.map((h) => h[k])));
    const act = activeConns();
    return `<div class="band">
      ${col(L('实时下行', 'Download'), 'var(--w-down)', dv, `${du}/s`, `${L('累计下行', 'Total')} ${bytes(S.total.down)}`, S.hist.map((h) => h.down), `${L('峰值', 'Peak')} ${peak('down')}/s`)}
      ${col(L('实时上行', 'Upload'), 'var(--w-up)', uv, `${uu}/s`, `${L('累计上行', 'Total')} ${bytes(S.total.up)}`, S.hist.map((h) => h.up), `${L('峰值', 'Peak')} ${peak('up')}/s`)}
      ${col(L('活跃连接', 'Connections'), 'var(--w-active)', last.active, '', `TCP ${act.filter((c) => c.flow.proto === 'tcp').length} · UDP ${act.filter((c) => c.flow.proto === 'udp').length}`, S.hist.map((h) => h.active))}
      ${col(L('规则耗时', 'Match time'), 'var(--w-eval)', last.eval.toFixed(2), 'µs', `${L('已拦截', 'Blocked')} ${S.blocked}`, S.hist.map((h) => h.eval))}
    </div>`;
  }

  function rateChart() {
    const h = S.hist;
    const max = Math.max(...h.map((x) => Math.max(x.direct, x.proxy)), 1024) * 1.18;
    let readout = '';
    let cursor = '';
    if (S.hover != null && h.length > 1) {
      const i = Math.round(S.hover * (h.length - 1));
      const p = h[i];
      cursor = `<line x1="${(i / (h.length - 1)) * 600}" x2="${(i / (h.length - 1)) * 600}" y1="0" y2="150" stroke="var(--w-faint)" stroke-dasharray="3 3" vector-effect="non-scaling-stroke"/>`;
      readout = `<div class="readout" style="${S.hover > 0.6 ? `right:${(1 - S.hover) * 100}%` : `left:${S.hover * 100}%`}">${p.t.toLocaleTimeString([], { hour12: false })}<br>${L('直连', 'Direct')} ${rate(p.direct)}<br>${L('代理', 'Proxy')} ${rate(p.proxy)}</div>`;
    }
    const time = (p) => (p ? p.t.toLocaleTimeString([], { hour12: false }) : '');
    return `<div class="box"><div class="between"><div><h5>${L('分流速率', 'Routed traffic')}</h5><div class="sub">${L('最近 60 秒 · 上下行合计', 'Last 60 s · both directions')}</div></div>
      <div class="legend"><span><i style="background:var(--w-up)"></i>${L('直连', 'Direct')}</span><span><i style="background:var(--w-down)"></i>${L('代理', 'Proxy')}</span></div></div>
      <div class="chart-wrap" data-chart><svg class="chart" viewBox="0 0 600 150" preserveAspectRatio="none" role="img" aria-label="${L('分流速率曲线', 'Routed traffic chart')}">
      ${[0.25, 0.5, 0.75].map((f) => `<line x1="0" x2="600" y1="${150 * f}" y2="${150 * f}" stroke="var(--w-line)" vector-effect="non-scaling-stroke"/>`).join('')}
      ${area(h.map((x) => x.proxy), 600, 150, 'var(--w-down)', max)}${area(h.map((x) => x.direct), 600, 150, 'var(--w-up)', max)}${cursor}</svg>${readout}</div>
      <div class="between faint"><span>${time(h[0])}</span><span>${time(h[h.length - 1])}</span></div></div>`;
  }

  function ranking(title, entries, nameOf) {
    const top = Object.entries(entries).sort((a, b) => b[1] - a[1]).slice(0, 5);
    const max = top[0]?.[1] || 1;
    return `<div class="box"><h5>${title}</h5><div class="sub">${L('按上下行合计取前 5 项', 'Top 5 by total bytes')}</div>
      ${top.map(([k, v]) => `<div class="rank"><span>${nameOf(k)}</span><span class="bar"><i style="width:${(v / max) * 100}%"></i></span><b>${bytes(v)}</b></div>`).join('') || `<p class="faint">${L('还没有流量', 'No traffic yet')}</p>`}</div>`;
  }

  function sankey() {
    const links = new Map();
    const appSet = new Map();
    const outSet = new Map();
    for (const c of S.running ? S.conns : []) {
      if (c.state !== 'active' && c.state !== 'blocked') continue;
      const out = c.state === 'blocked' ? ['block', L('已拦截', 'Blocked')] : c.out.kind === 'direct' ? ['direct', L('直连出口', 'Direct')] : c.out.kind === 'nic' ? [c.out.id, tx(net.nics[c.out.id].name)] : [c.out.path[0], tx(net.nodes[c.out.path[0]].name)];
      const w = c.state === 'blocked' ? 2048 : c.dr + c.ur;
      appSet.set(c.flow.proc, (appSet.get(c.flow.proc) || 0) + w);
      outSet.set(out[0], { name: out[1], w: (outSet.get(out[0])?.w || 0) + w });
      const key = `${c.flow.proc}>${out[0]}`;
      links.set(key, (links.get(key) || 0) + w);
    }
    const apps = [...appSet.keys()].sort();
    const outs = [...outSet.keys()].sort();
    const H = Math.max(apps.length, outs.length, 1) * 40 + 8;
    const total = [...links.values()].reduce((a, b) => a + b, 0) || 1;
    const ya = (i) => 8 + i * ((H - 8) / apps.length);
    const yo = (i) => 8 + i * ((H - 8) / outs.length);
    const color = (o) => (o === 'block' ? '#c42b1c' : o === 'direct' ? 'var(--w-up)' : net.nics[o] ? 'var(--w-active)' : 'var(--w-down)');
    const width = (v) => Math.max(1.5, Math.sqrt(v / total) * 24);
    const curve = (x1, y1, x2, y2, w, col) => `<path d="M${x1} ${y1}C${(x1 + x2) / 2} ${y1} ${(x1 + x2) / 2} ${y2} ${x2} ${y2}" fill="none" stroke="${col}" stroke-opacity="0.38" stroke-width="${w}"/>`;
    const box = (x, y, label) => `<rect x="${x}" y="${y}" width="140" height="28" rx="6"/><text x="${x + 10}" y="${y + 18}">${esc(label)}</text>`;
    let svg = '';
    for (const [key, v] of links) {
      const [a, o] = key.split('>');
      svg += curve(150, ya(apps.indexOf(a)) + 14, 330, yo(outs.indexOf(o)) + 14, width(v), color(o));
    }
    outs.forEach((o, i) => {
      if (o !== 'block') svg += curve(470, yo(i) + 14, 560, H / 2 + 4, width(outSet.get(o).w), color(o));
    });
    apps.forEach((a, i) => (svg += box(10, ya(i), a)));
    outs.forEach((o, i) => (svg += box(330, yo(i), outSet.get(o).name)));
    svg += `<rect x="560" y="${H / 2 - 10}" width="90" height="28" rx="6"/><text x="575" y="${H / 2 + 8}">${L('互联网', 'Internet')}</text>`;
    return `<div class="box"><h5>${L('可视化分流拓扑', 'Routing topology')}</h5><div class="sub">${L('应用 → 出口 → 互联网，改规则后连线马上跟着变', 'App → outlet → internet. Edit a rule and the lines move.')}</div>
      <div style="overflow-x:auto"><svg class="sankey" style="min-width:520px" viewBox="0 0 660 ${H}" role="img" aria-label="${L('分流拓扑图', 'Routing topology')}">${links.size ? svg : `<text x="10" y="24">${L('引擎已停止，没有连接', 'Engine stopped, no connections')}</text>`}</svg></div></div>`;
  }

  /* ───────── 页面 ───────── */

  const PAGES = [
    ['overview', 'gauge', '流量总览', 'Overview', 0],
    ['connections', 'activity', '连接记录', 'Connections', 0],
    ['rules', 'split', '分流规则', 'Rules', 1],
    ['proxies', 'globe', '代理节点', 'Proxies', 1],
    ['ports', 'port', '代理端口', 'Ports', 1],
    ['engines', 'radio', '代理分流引擎', 'Engines', 2],
    ['protection', 'shield', '高级防护', 'Protection', 2],
    ['tools', 'terminal', '小工具', 'Tools', 2],
    ['settings', 'gear', '设置', 'Settings', 3],
  ];
  const pageTitle = (id) => {
    const p = PAGES.find((x) => x[0] === id);
    return L(p[2], p[3]);
  };

  const engineButton = () =>
    `<button class="wb${S.running ? '' : ' primary'}" data-act="run" data-f="run">${icon(S.running ? 'stop' : 'play')}${S.running ? L('停止监听', 'Stop') : L('启动', 'Start')}</button>`;

  const VIEW = {
    overview() {
      return `${band()}${rateChart()}
        <div class="two-col">${ranking(L('应用累计', 'By app'), S.apps, (k) => appIcon(k) + esc(k))}${ranking(L('节点累计', 'By node'), S.nodeBytes, (k) => esc(tx(net.nodes[k]?.name)))}</div>
        ${sankey()}`;
    },

    connections() {
      const terms = S.search.toLowerCase().split('|').map((s) => s.trim()).filter(Boolean);
      const rows = S.conns.filter((c) => !terms.length || terms.some((t) => `${c.flow.proc} ${c.flow.host}:${c.flow.port} ${ruleName(c.rule)} ${actionLabel(c.action)}`.toLowerCase().includes(t)));
      const status = (c) =>
        ({ active: `<span class="dot on"></span>${L('活跃', 'Active')}`, closed: `<span class="dot"></span>${L('已关闭', 'Closed')}`, blocked: `<span class="dot bad"></span>${L('已阻断', 'Blocked')}`, failed: `<span class="dot bad"></span>${L('失败', 'Failed')}` })[c.state];
      const heat = (v) => (v > 0 ? `style="background:color-mix(in srgb, var(--w-eval) ${Math.min(30, Math.max(4, Math.log10(v / 100) * 9)).toFixed(0)}%, transparent)"` : '');
      let body;
      if (S.view === 'log') {
        body = `<div class="grid-scroll"><pre class="log">${rows.slice(-40).map((c) => esc(`${c.state.padEnd(7)} ${c.flow.proto.toUpperCase()} ${c.flow.proc} -> ${c.flow.host}:${c.flow.port}  ${actionLabel(c.action)}  [${ruleName(c.rule)}]${c.out.ok ? '' : '  ' + reason(c.out.reason)}`)).join('\n')}</pre></div>`;
      } else {
        let list = rows.map((c) => `<tr class="${S.sel === c.id ? 'sel' : ''}${c.state === 'closed' ? ' off' : ''}" data-act="sel" data-id="${c.id}" data-f="c${c.id}" tabindex="0">
          <td>${appIcon(c.flow.proc)}${esc(c.flow.proc)}</td><td>${esc(c.flow.host)}:${c.flow.port}</td><td class="muted hide-narrow">${c.flow.proto.toUpperCase()}</td>
          <td>${esc(actionLabel(c.action))} <span class="faint hide-mid">· ${esc(ruleName(c.rule))}</span></td><td>${status(c)}</td>
          <td class="r" ${heat(c.dr)}>${rate(c.dr)}</td><td class="r hide-mid" ${heat(c.ur)}>${rate(c.ur)}</td><td class="r hide-mid">${bytes(c.down)}</td></tr>`);
        if (S.view === 'apps') {
          list = [...new Set(rows.map((c) => c.flow.proc))].sort().flatMap((p) => {
            const mine = rows.filter((c) => c.flow.proc === p);
            const sum = (k) => mine.reduce((a, c) => a + c[k], 0);
            return [`<tr><td colspan="4"><b>${appIcon(p)}${esc(p)}</b> <span class="faint">${mine.length} ${L('条', 'connections')}</span></td><td></td><td class="r">${rate(sum('dr'))}</td><td class="r hide-mid">${rate(sum('ur'))}</td><td class="r hide-mid">${bytes(sum('down'))}</td></tr>`, ...rows.map((c, i) => (c.flow.proc === p ? list[i] : null)).filter(Boolean)];
          });
        }
        body = `<div class="grid-scroll"><table class="wt"><thead><tr><th>${L('应用', 'App')}</th><th>${L('目标', 'Target')}</th><th class="hide-narrow">${L('协议', 'Protocol')}</th><th>${L('动作 / 规则', 'Action / rule')}</th><th>${L('状态', 'State')}</th><th class="r">${L('下行速度', 'Down')}</th><th class="r hide-mid">${L('上行速度', 'Up')}</th><th class="r hide-mid">${L('下行', 'Received')}</th></tr></thead>
          <tbody>${list.join('') || `<tr><td colspan="8" class="faint">${S.running ? L('没有匹配的连接', 'No matching connections') : L('引擎已停止', 'Engine stopped')}</td></tr>`}</tbody></table>
          <div class="foot-line"><span>${L('活跃', 'Active')} ${activeConns().length} · ${L('已阻断', 'Blocked')} ${S.blocked}</span><span>${L('当前快照', 'Snapshot')} ${rows.length} / ${S.conns.length}</span></div></div>`;
      }
      const c = S.conns.find((x) => x.id === S.sel);
      const detail = c
        ? `<aside class="box detail"><div class="between"><h5>${appIcon(c.flow.proc)}${esc(c.flow.proc)}</h5><button class="icon-btn" data-act="sel" data-id="0" data-f="close-detail" aria-label="${L('关闭详情', 'Close details')}">${icon('x')}</button></div>
          <dl><dt>${L('目标', 'Target')}</dt><dd>${esc(c.flow.host)}:${c.flow.port}</dd><dt>IP</dt><dd>${c.flow.ip}</dd><dt>${L('协议', 'Protocol')}</dt><dd>${c.flow.proto.toUpperCase()}</dd>
          <dt>${L('规则', 'Rule')}</dt><dd>${esc(ruleName(c.rule))}</dd><dt>${L('动作', 'Action')}</dt><dd>${esc(actionLabel(c.action))}</dd>
          <dt>${L('经过', 'Via')}</dt><dd>${c.out.path.map((n) => esc(tx(net.nodes[n]?.name || net.nics[n]?.name))).join(' → ') || '—'}</dd>
          ${c.out.ok ? '' : `<dt>${L('原因', 'Reason')}</dt><dd>${reason(c.out.reason)}</dd>`}
          <dt>${L('下行', 'Received')}</dt><dd>${bytes(c.down)}</dd><dt>${L('上行', 'Sent')}</dt><dd>${bytes(c.up)}</dd><dt>${L('时长', 'Age')}</dt><dd>${c.age} s</dd></dl></aside>`
        : '';
      return `${band()}<div class="with-detail${c ? ' open' : ''}"><div>${body}</div>${detail}</div>`;
    },

    rules() {
      const groups = { all: L('全部', 'All'), direct: L('直连', 'Direct'), proxy: L('代理', 'Proxy'), nic: L('网卡', 'NIC'), block: L('阻断', 'Block') };
      const kindOf = (a) => (a.startsWith('group') || a.startsWith('chain') || a.startsWith('proxy') ? 'proxy' : a.split(':')[0]);
      const terms = S.search.toLowerCase().split('|').map((s) => s.trim()).filter(Boolean);
      const visible = rules.filter((r) => (S.filter === 'all' || kindOf(r.action) === S.filter) && (!terms.length || terms.some((t) => `${tx(r.name)} ${r.procs} ${r.hosts} ${actionLabel(r.action)}`.toLowerCase().includes(t))));
      const filtered = visible.length !== rules.length;
      const any = `<span class="muted">${L('任意', 'Any')}</span>`;
      const hosts = (h) => {
        const l = E.list(h);
        return l.length ? `<span class="pill" title="${esc(h)}">${esc(l[0])}</span>${l.length > 1 ? ` <span class="pill">+${l.length - 1}</span>` : ''}` : any;
      };
      const maxHits = Math.max(1, ...rules.map((r) => r.hits));
      const rows = visible.map((r) => {
        const i = rules.indexOf(r);
        const kind = r.action.split(':')[0];
        return `<tr data-row="${r.id}" class="${r.enabled ? '' : 'off'}${S.flash === r.id ? ' hit' : ''}">
          <td><button class="grip" data-grip="${r.id}" data-f="g${r.id}" ${filtered ? 'disabled' : ''} aria-label="${L('拖动调整顺序，或按 Ctrl 加上下键', 'Drag to reorder, or Ctrl + arrow keys')}">⠿</button></td>
          <td class="muted">${i + 1}</td><td>${esc(tx(r.name))}</td>
          <td>${r.procs ? E.list(r.procs).map((p) => `<span class="pill">${appIcon(p)}${esc(p)}</span>`).join(' ') : any}</td>
          <td class="hide-narrow">${hosts(r.hosts)}</td><td class="hide-mid">${r.ports ? esc(r.ports) : any}</td>
          <td class="hide-mid"><span class="badge">${r.proto === 'any' ? L('任意', 'Any') : r.proto.toUpperCase()}</span></td>
          <td><select class="act ${kind}" data-act="rule-action" data-id="${r.id}" data-f="a${r.id}" aria-label="${L('动作', 'Action')}">${actionOptions(r.action)}</select>${r.udp ? ` <span class="faint hide-mid">UDP: ${esc(actionLabel(r.udp))}</span>` : ''}</td>
          <td class="r muted hide-narrow" title="${r.hits}"><span style="display:inline-block;width:${(r.hits / maxHits) * 30}px;height:4px;background:var(--w-primary);border-radius:2px;margin-right:6px;vertical-align:middle"></span>${r.hits} ${L('次', 'hits')}</td>
          <td><button class="switch" role="switch" aria-checked="${r.enabled}" aria-label="${L('启用', 'Enabled')} ${esc(tx(r.name))}" data-act="toggle" data-id="${r.id}" data-f="t${r.id}"></button></td>
          <td class="r"><button class="icon-btn" data-act="edit" data-id="${r.id}" data-f="e${r.id}" aria-label="${L('编辑', 'Edit')}">${icon('edit')}</button><button class="icon-btn${S.confirmDel === r.id ? ' confirm' : ''}" data-act="del" data-id="${r.id}" data-f="d${r.id}" aria-label="${S.confirmDel === r.id ? L('再点一次删除', 'Click again to delete') : L('删除', 'Delete')}" title="${S.confirmDel === r.id ? L('再点一次删除', 'Click again to delete') : L('删除', 'Delete')}">${icon('trash')}</button></td></tr>`;
      });
      rows.push(`<tr><td></td><td class="muted">${rules.length + 1}</td><td><span class="badge">${L('默认', 'Default')}</span> ${L('未命中的连接', 'Everything else')}</td><td>${any}</td><td class="hide-narrow">${any}</td><td class="hide-mid">${any}</td><td class="hide-mid"><span class="badge">${L('任意', 'Any')}</span></td>
        <td><select class="act ${S.def.action.split(':')[0]}" data-act="def-action" data-f="def" aria-label="${L('默认动作', 'Default action')}">${actionOptions(S.def.action)}</select></td><td class="r muted hide-narrow">${S.def.hits} ${L('次', 'hits')}</td><td></td><td></td></tr>`);
      return `<div class="row-tools">${engineButton()}<span class="badge ${S.running ? 'ok' : ''}">${S.running ? L('运行中', 'Running') : L('已停止', 'Stopped')}</span><span class="grow"></span>
          <button class="wb" data-act="modal" data-id="test" data-f="test">${L('规则试算', 'Test a rule')}</button>
          <button class="wb primary" data-act="modal" data-id="add" data-f="add">${icon('plus')}${L('添加', 'Add')}</button></div>
        <div class="row-tools"><div class="wseg">${Object.entries(groups).map(([k, v]) => `<button data-act="filter" data-id="${k}" data-f="f${k}" aria-pressed="${S.filter === k}">${v}</button>`).join('')}</div></div>
        <div class="grid-scroll"><table class="wt"><thead><tr><th></th><th>#</th><th>${L('名称', 'Name')}</th><th>${L('应用程序', 'Process')}</th><th class="hide-narrow">${L('目标主机', 'Host')}</th><th class="hide-mid">${L('端口', 'Port')}</th><th class="hide-mid">${L('协议', 'Protocol')}</th><th>${L('动作', 'Action')}</th><th class="r hide-narrow">${L('命中', 'Hits')}</th><th>${L('启用', 'On')}</th><th></th></tr></thead><tbody data-rules>${rows.join('')}</tbody></table>
        <div class="foot-line"><span>${L('已启用', 'Enabled')} ${rules.filter((r) => r.enabled).length} / ${rules.length}</span><span>${filtered ? L('清除筛选和搜索后可调序', 'Clear filters to reorder') : L('按住左侧 ⠿ 拖动调整顺序，越靠上优先级越高', 'Drag ⠿ to reorder. Higher rows win.')}</span></div></div>`;
    },

    proxies() {
      const row = (id, member) => {
        const n = net.nodes[id];
        return `<div class="line-row${member ? ' member' : ''}">${icon('server')}<div class="grow"><b>${esc(tx(n.name))}</b> <span class="badge blue">${n.proto}${n.udp ? ' + UDP' : ''}</span><div class="faint">${n.addr}</div></div>
          <span><span class="dot ${!n.up ? 'bad' : n.ms == null ? '' : 'on'}"></span>${!n.up ? L('连不上', 'Unreachable') : n.ms == null ? L('尚未探测', 'Not tested') : `${n.ms} ms`}</span>
          <span class="muted hide-narrow">${bytes(S.nodeBytes[id] || 0)}</span>
          <button class="wb dense" data-act="fail" data-id="${id}" data-f="x${id}" aria-pressed="${!n.up}">${n.up ? L('模拟故障', 'Simulate outage') : L('恢复', 'Restore')}</button></div>`;
      };
      const grouped = new Set();
      const groups = Object.entries(net.groups).map(([gid, g]) => {
        const now = g.mode === 'manual' ? g.selected : g.members.find((m) => net.nodes[m].up);
        g.members.forEach((m) => grouped.add(m));
        return `<div class="group-box"><div class="line-row">${icon('layers')}<div class="grow"><b>${esc(tx(g.name))}</b> <span class="badge blue">${g.mode === 'manual' ? L('手动选择', 'Manual') : L('故障转移', 'Failover')}</span></div>
          ${g.mode === 'manual' ? `<select class="wsel dense" data-act="pick" data-id="${gid}" data-f="m${gid}" aria-label="${L('当前成员', 'Active member')}">${g.members.map((m) => `<option value="${m}"${m === g.selected ? ' selected' : ''}>${esc(tx(net.nodes[m].name))}</option>`).join('')}</select>` : `<span class="muted">${L('当前', 'Now')}: ${now ? esc(tx(net.nodes[now].name)) : L('无可用成员', 'none available')}</span>`}</div>
          ${g.members.map((m) => row(m, true)).join('')}</div>`;
      });
      const rest = Object.keys(net.nodes).filter((id) => !grouped.has(id));
      return `<div class="row-tools"><span class="grow muted">${L('点「模拟故障」，看故障转移和“不退回直连”。', 'Try “Simulate outage” to see failover, and that nothing falls back to direct.')}</span>
          <button class="wb" data-act="speed" data-f="speed" ${S.testing ? 'disabled' : ''}>${icon('activity')}${S.testing ? L('测速中…', 'Testing…') : L('全部测速', 'Test all')}</button>
          <button class="wb primary" data-act="modal" data-id="node" data-f="addnode">${icon('plus')}${L('添加节点', 'Add node')}</button></div>
        ${groups.join('')}
        ${Object.values(net.chains).map((c) => `<div class="line-row">${icon('link')}<div class="grow"><b>${esc(tx(c.name))}</b> <span class="badge blue">${L('代理链 · 2 跳', 'Chain · 2 hops')}</span><div class="faint">${c.hops.map((h) => esc(tx(net.nodes[h].name))).join(' → ')} · ${L('只走 TCP', 'TCP only')}</div></div></div>`).join('')}
        ${rest.map((id) => row(id)).join('')}`;
    },

    ports() {
      const routes = ['rules', 'direct', ...Object.keys(net.nodes).map((k) => `proxy:${k}`), 'group:auto'];
      return `<div class="box between"><div><h5>${L('代理端口', 'Proxy ports')}</h5><div class="sub">${L('独立监听端口，各自配置路由、网卡与客户端限制。最多 32 个。', 'Independent listeners, each with its own route, NIC and client limits. Up to 32.')}</div></div></div>
        ${S.ports.map((p) => `<div class="line-row">${icon('port')}<div class="grow"><b>${esc(tx(p.name))}</b> <span class="badge ${p.on ? 'ok' : ''}">${p.on ? L('运行中', 'Running') : L('已保存但未运行', 'Saved, not running')}</span><div class="faint">${p.addr} · HTTP / SOCKS</div></div>
          <select class="wsel dense" data-act="route" data-id="${p.id}" data-f="r${p.id}" aria-label="${L('路由方式', 'Route')}">${routes.map((r) => `<option value="${r}"${r === p.route ? ' selected' : ''}>${r === 'rules' ? L('跟随规则', 'Follow rules') : `${L('固定', 'Fixed')} ${esc(actionLabel(r))}`}</option>`).join('')}</select>
          <button class="wb dense" data-act="copy" data-id="${p.addr}" data-f="y${p.id}">${L('复制地址', 'Copy')}</button>
          <button class="switch" role="switch" aria-checked="${p.on}" aria-label="${esc(tx(p.name))}" data-act="port" data-id="${p.id}" data-f="q${p.id}"></button></div>`).join('')}
        <p class="faint">${L('停止系统接管不影响独立端口；固定目标不可用时直接失败，不回退直连。', 'Stopping system capture leaves these ports up. A fixed target that is down fails, it never falls back to direct.')}</p>`;
    },

    engines() {
      const table = ENGINES.filter((e) => e.os.includes(S.os));
      return `<div class="row-tools"><span class="muted">${L('查看系统', 'System')}</span><div class="wseg">${[['windows', 'Windows'], ['linux', 'Linux'], ['macos', 'macOS']].map(([k, v]) => `<button data-act="os" data-id="${k}" data-f="os${k}" aria-pressed="${S.os === k}">${v}</button>`).join('')}</div><span class="grow"></span>${engineButton()}</div>
        ${table.map((e, i) => {
          const on = e.id === 'mixed' ? S.mixed : e.id === 'wfpfw' ? S.wfp : S.main === e.id;
          return `<div class="line-row"><span class="badge blue">${i + 1}</span><div class="grow"><b>${L(...e.name)}</b> ${e.exp ? `<span class="badge warn">${L('实验', 'Experimental')}</span>` : ''}${e.rec ? `<span class="badge ok">${L('推荐', 'Recommended')}</span>` : ''}<div class="muted">${L(...e.desc)}</div><div class="faint">${L('需要', 'Needs')}: ${L(...e.need)}</div></div>
            <button class="switch" role="switch" aria-checked="${on}" aria-label="${L(...e.name)}" data-act="engine" data-id="${e.id}" data-f="n${e.id}"></button></div>`;
        }).join('')}
        <div class="box"><h5>${L('能叠加的会一起运行', 'What stacks')}</h5><div class="sub">${L('接管全部流量的主引擎一次只开一个；本机端口可以和任何主引擎同时开。全部都不往别的程序里注入代码。', 'Only one capture engine runs at a time; the local port stacks with any of them. None of them injects code into other programs.')}</div></div>`;
    },

    protection() {
      const sel = (key, opts, label, help) => `<div class="line-row"><div class="grow"><b>${label}</b><div class="faint">${help}</div></div><select class="wsel" data-act="policy" data-id="${key}" data-f="p${key}" aria-label="${label}">${opts.map(([v, t]) => `<option value="${v}"${S.policy[key] === v ? ' selected' : ''}>${t}</option>`).join('')}</select></div>`;
      const sw = (key, label, help) => `<div class="line-row"><div class="grow"><b>${label}</b><div class="faint">${help}</div></div><button class="switch" role="switch" aria-checked="${S.policy[key]}" aria-label="${label}" data-act="flag" data-id="${key}" data-f="h${key}"></button></div>`;
      return `${sel('udp', [['follow', L('跟随规则', 'Follow rules')], ['block', L('拦截全部 UDP', 'Block all UDP')]], L('UDP 策略', 'UDP policy'), L('改成拦截后，看连接记录里游戏语音的变化。', 'Switch to block, then check game voice in Connections.'))}
        ${sel('quic', [['follow', L('跟随规则', 'Follow rules')], ['drop', L('丢弃 UDP 443', 'Drop UDP 443')]], L('QUIC（UDP 443）', 'QUIC (UDP 443)'), L('丢弃后，浏览器会回落到 TCP。', 'Dropping it makes browsers fall back to TCP.'))}
        ${sw('ipv6', L('IPv6 防泄漏', 'IPv6 leak protection'), L('IPv4 上游时限制已知的 IPv6 目标。', 'Restricts known IPv6 targets behind an IPv4 upstream.'))}
        ${sw('loop', L('连接与解析循环检测', 'Loop detection'), L('拒绝指回本程序的请求。', 'Rejects requests that point back at the app itself.'))}
        ${sw('exempt', L('自动绕过本机代理内核', 'Bypass local proxy cores'), L('mihomo、xray、sing-box 等自身的连接直接放行。', 'Lets mihomo, xray, sing-box and friends through.'))}
        <div class="line-row"><div class="grow"><b>${L('并发连接上限', 'Max concurrent flows')}</b></div><div class="wseg">${[2048, 8192, 32768].map((n) => `<button data-act="max" data-id="${n}" data-f="max${n}" aria-pressed="${S.policy.max === n}">${n}</button>`).join('')}</div></div>`;
    },

    tools() {
      const tabs = [['ports', L('端口占用', 'Port usage')], ['dns', L('域名解析', 'DNS lookup')], ['check', L('端口检测', 'Port check')]];
      let body;
      if (S.tool === 'ports') {
        body = `<table class="wt"><thead><tr><th>${L('进程', 'Process')}</th><th>${L('本地地址', 'Local')}</th><th>${L('协议', 'Protocol')}</th><th>${L('状态', 'State')}</th></tr></thead><tbody>
          ${[['proxyfilter', '127.0.0.1:8765', 'TCP', 'LISTEN'], ['proxyfilter', '127.0.0.1:8761', 'TCP', 'LISTEN'], ['devtool', '127.0.0.1:5173', 'TCP', 'LISTEN'], ['musicbox', '192.168.1.23:52114', 'TCP', 'ESTABLISHED'], ['game', '0.0.0.0:27015', 'UDP', '—']].map((r) => `<tr><td>${appIcon(r[0])}${r[0]}</td><td>${r[1]}</td><td>${r[2]}</td><td class="muted">${r[3]}</td></tr>`).join('')}</tbody></table>`;
      } else {
        const dns = S.tool === 'dns';
        body = `<div style="max-width:520px"><h5>${dns ? L('域名解析', 'DNS lookup') : L('端口检测', 'Port check')}</h5><p class="muted">${dns ? L('用系统 DNS 查询域名。这里给出的是模拟结果。', 'Resolves with the system DNS. Results here are simulated.') : L('从本机直接连一次 TCP 再关闭，不经过代理节点。这里是模拟结果。', 'Opens one direct TCP connection and closes it. Simulated here.')}</p>
          <form class="row-tools" data-form="tool"><input class="winput" style="flex:1" name="q" data-f="q" value="${esc(S.toolInput ?? (dns ? 'example.com' : 'example.com:443'))}" aria-label="${L('目标', 'Target')}"><button class="wb primary" data-f="go">${L('查询', 'Run')}</button></form>
          ${S.toolOut ? `<div class="result">${S.toolOut}</div>` : ''}</div>`;
      }
      return `<div class="row-tools"><div class="wseg">${tabs.map(([k, v]) => `<button data-act="tool" data-id="${k}" data-f="tool${k}" aria-pressed="${S.tool === k}">${v}</button>`).join('')}</div></div><div class="box">${body}</div>`;
    },

    settings() {
      const theme = window.PFSite?.theme() || 'system';
      const line = (label, help, control) => `<div class="line-row"><div class="grow"><b>${label}</b><div class="faint">${help}</div></div>${control}</div>`;
      const seg = (act, current, opts) => `<div class="wseg">${opts.map(([v, t]) => `<button data-act="${act}" data-id="${v}" data-f="${act}${v}" aria-pressed="${current === v}">${t}</button>`).join('')}</div>`;
      return `${line(L('主题', 'Theme'), L('网页和演示窗口一起换。', 'Changes the page and this window.'), seg('theme', theme, [['system', L('跟随系统', 'System')], ['light', L('浅色', 'Light')], ['dark', L('深色', 'Dark')]]))}
        ${line(L('导航位置', 'Navigation'), L('左侧栏或顶部标签。', 'Sidebar or top tabs.'), seg('nav', S.nav, [['side', L('左侧', 'Sidebar')], ['top', L('顶部', 'Top')]]))}
        ${line(L('界面语言', 'Language'), L('应用内置 14 种语言，网页提供中英两种。', 'The app ships 14 languages; this page has two.'), seg('lang', en() ? 'en' : 'zh', [['zh', '简体中文'], ['en', 'English']]))}
        ${line(L('实时内存日志', 'In-memory log'), L('上限 10 MiB，绝不写入磁盘。', 'Capped at 10 MiB, never written to disk.'), '')}
        ${line(L('关于', 'About'), 'ProxyFilterGUI 0.01 · MIT', `<a class="wb" href="https://github.com/cniu6/proxyfilter-gui" target="_blank" rel="noopener">GitHub</a>`)}`;
    },
  };

  const ENGINES = [
    { id: 'mixed', os: ['windows', 'linux', 'macos'], name: ['本地代理端口', 'Local proxy port'], desc: ['只接主动连它的程序，HTTP 和 SOCKS 都行。', 'Serves programs that point at it, HTTP or SOCKS.'], need: ['无需提权', 'no elevation'] },
    { id: 'tun', rec: true, os: ['windows', 'linux', 'macos'], name: ['TUN 虚拟网卡', 'TUN adapter'], desc: ['接管所有程序的 TCP 和 UDP，程序里什么都不用设。', 'Captures TCP and UDP from every program, nothing to configure in them.'], need: ['管理员 / root', 'admin / root'] },
    { id: 'windivert', os: ['windows'], name: ['WinDivert 拦截', 'WinDivert'], desc: ['用户态改包，不建虚拟网卡。', 'Rewrites packets in user space, no virtual adapter.'], need: ['管理员和 WinDivert 驱动', 'admin and the WinDivert driver'] },
    { id: 'directnic', os: ['windows', 'linux', 'macos'], name: ['指定网卡出站', 'Direct NIC'], desc: ['只决定从哪张网卡出去。', 'Only decides which adapter traffic leaves from.'], need: ['管理员 / root', 'admin / root'] },
    { id: 'wfpfw', os: ['windows'], name: ['Windows 防火墙规则', 'Windows firewall rules'], desc: ['只能拦截或放行，不能转发，可叠加。', 'Blocks or allows only, cannot forward. Stacks.'], need: ['管理员', 'admin'] },
    { id: 'wfp', exp: true, os: ['windows'], name: ['WFP 内核重定向', 'WFP kernel redirect'], desc: ['按程序重定向 TCP，项目不附带驱动。', 'Per-program TCP redirect; the driver is not shipped.'], need: ['微软签名的驱动', 'a Microsoft-signed driver'] },
    { id: 'nft', os: ['linux'], name: ['nftables 按程序重定向', 'nftables redirect'], desc: ['系统防火墙重定向 TCP 和 UDP，停止时整张表删除。', 'Redirects TCP and UDP with the system firewall; removed on stop.'], need: ['root、nft、iproute2', 'root, nft, iproute2'] },
    { id: 'ebpf', os: ['linux'], name: ['eBPF 连接重定向', 'eBPF redirect'], desc: ['在 cgroup 连接钩子上改写目的地址。', 'Rewrites destinations at cgroup connect hooks.'], need: ['root、cgroup v2、内核 5.14+', 'root, cgroup v2, kernel 5.14+'] },
    { id: 'pf', exp: true, os: ['macos'], name: ['pf 重定向', 'pf redirect'], desc: ['系统自带包过滤，仅 TCP。', 'The built-in packet filter, TCP only.'], need: ['root', 'root'] },
    { id: 'ne', exp: true, os: ['macos'], name: ['Network Extension', 'Network Extension'], desc: ['系统扩展按程序接管 TCP 和 UDP。', 'A system extension captures per program.'], need: ['自己签名打包', 'your own signing'] },
  ];
  const engineName = () => {
    const e = ENGINES.find((x) => x.id === S.main);
    return e ? L(...e.name) : S.mixed ? 'Mixed' : L('无', 'none');
  };

  /* ───────── 弹窗 ───────── */

  function modal() {
    if (!S.modal) return '';
    const field = (name, label, value, hint) => `<label>${label}<input class="winput" name="${name}" value="${esc(value || '')}" placeholder="${esc(hint || '')}" data-f="m-${name}"></label>`;
    const protoSel = (value) => `<label>${L('协议', 'Protocol')}<select class="wsel" name="proto">${[['any', L('任意', 'Any')], ['tcp', 'TCP'], ['udp', 'UDP']].map(([v, t]) => `<option value="${v}"${v === value ? ' selected' : ''}>${t}</option>`).join('')}</select></label>`;
    const actionsRow = (submit) => `<div class="actions"><button type="button" class="wb" data-act="close" data-f="m-close">${L('关闭', 'Close')}</button><button class="wb primary" data-f="m-ok">${submit}</button></div>`;
    let html;
    if (S.modal.kind === 'test') {
      const v = S.modal.values || { proc: 'browser', host: '192.168.1.1', port: '80', proto: 'tcp' };
      html = `<h5>${L('规则试算', 'Test a rule')}</h5>${field('proc', L('应用程序', 'Process'), v.proc)}${field('host', L('域名或 IP', 'Domain or IP'), v.host)}${field('port', L('端口', 'Port'), v.port)}${protoSel(v.proto)}
        ${S.modal.result ? `<div class="result">${S.modal.result}</div>` : ''}${actionsRow(L('试算', 'Run'))}`;
    } else if (S.modal.kind === 'node') {
      html = `<h5>${L('添加节点', 'Add node')}</h5>${field('name', L('名称', 'Name'), '', L('例如：法兰克福 05', 'e.g. Frankfurt 05'))}<label>${L('协议', 'Protocol')}<select class="wsel" name="proto">${['SOCKS5', 'SOCKS4a', 'HTTP', 'HTTPS', 'Shadowsocks'].map((p) => `<option>${p}</option>`).join('')}</select></label>${field('addr', L('地址:端口', 'Host:port'), '198.51.100.50:1080')}
        <p class="faint">${L('这是演示，什么都不会连接或保存。', 'This is a demo: nothing is connected or saved.')}</p>${actionsRow(L('添加', 'Add'))}`;
    } else {
      const r = rules.find((x) => x.id === S.modal.id) || {};
      html = `<h5>${r.id ? L('编辑规则', 'Edit rule') : L('添加规则', 'Add rule')}</h5>${field('name', L('名称', 'Name'), tx(r.name))}${field('procs', L('应用程序（; 分隔，支持 * ?）', 'Processes (split with ; , * and ? work)'), r.procs, 'browser; devtool')}
        ${field('hosts', L('目标主机：域名或 IP/网段', 'Hosts: domains, IPs or CIDRs'), r.hosts, '*.example.com; 10.0.0.0/8')}${field('ports', L('端口', 'Ports'), r.ports, '443; 8000-9000')}${protoSel(r.proto || 'any')}
        <label>${L('动作', 'Action')}<select class="wsel" name="action">${actionOptions(r.action || 'proxy:hk')}</select></label>${actionsRow(L('保存', 'Save'))}`;
    }
    return `<div class="modal" data-backdrop><form data-form="${S.modal.kind}" role="dialog" aria-modal="true">${html}</form></div>`;
  }

  /* ───────── 外框与渲染 ───────── */

  root.innerHTML = `
    <div class="stage">
      <div class="win" data-win>
        <div class="tbar"><div class="app"><img src="assets/logo.png" alt=""><span>ProxyFilterGUI</span></div><label class="tsearch">${icon('search')}<input data-search></label>
          <div class="wbtns"><button class="pin" data-act="pin" aria-pressed="false">${icon('pin')}</button><button data-act="minimize">${icon('min')}</button><button class="max" data-act="full">${icon('max')}</button><button class="close" data-act="minimize">${icon('x')}</button></div></div>
        <div class="wbody" data-body><nav class="side" data-side></nav><div class="wmain"><div class="pbar" data-pbar></div><div class="pane" data-pane></div></div></div>
        <div class="sbar" data-sbar></div>
        <div data-modal></div>
      </div>
      <div class="taskbar"><span class="hint" data-hint></span><button class="tray" data-act="tray"><img src="assets/logo.png" alt=""><i></i></button><span data-clock></span><div data-traymenu></div></div>
    </div>
    <div class="demo-bar"><div class="demo-state"><span data-tour-label></span><button type="button" data-act="tour"></button></div><div class="seg" data-chapters></div><button type="button" class="btn" data-act="full" data-fullbtn></button></div>`;

  const $ = (s) => root.querySelector(s);
  const el = { win: $('[data-win]'), body: $('[data-body]'), side: $('[data-side]'), pbar: $('[data-pbar]'), pane: $('[data-pane]'), sbar: $('[data-sbar]'), modal: $('[data-modal]'), search: $('[data-search]'), menu: $('[data-traymenu]') };

  const SEARCHABLE = { connections: ['程序、目标、规则，用 | 分隔多个', 'Process, target, rule. Split with |'], rules: ['规则名、程序、域名、节点', 'Rule, process, domain, node'] };

  function renderChrome() {
    const nav = (id, ico) => `<button class="navi" data-act="go" data-id="${id}" data-f="nav${id}" ${S.page === id ? 'aria-current="page"' : ''} title="${pageTitle(id)}">${icon(ico)}<span>${pageTitle(id)}</span></button>`;
    const top = S.nav === 'top';
    el.body.classList.toggle('tabs', top);
    el.side.hidden = top;
    const last = S.hist[S.hist.length - 1] || { down: 0, up: 0 };
    const theme = window.PFSite?.theme() || 'system';
    el.side.innerHTML = [L('监控', 'Monitor'), L('分流', 'Routing'), L('系统', 'System')].map((g, i) => `<h4>${g}</h4>${PAGES.filter((p) => p[4] === i).map((p) => nav(p[0], p[1])).join('')}`).join('') +
      `<div class="side-foot"><svg class="spark" viewBox="0 0 150 40" preserveAspectRatio="none" aria-hidden="true">${area(S.hist.map((h) => h.down), 150, 40, 'var(--w-down)')}${area(S.hist.map((h) => h.up), 150, 40, 'var(--w-eval)', Math.max(...S.hist.map((h) => h.down), 1) * 1.15)}</svg>
        <div class="side-rate"><span>↑</span><b>${rate(last.up)}</b></div><div class="side-rate"><span>↓</span><b>${rate(last.down)}</b></div>
        <div class="between" style="align-items:center"><div class="themes">${[['system', 'monitor'], ['light', 'sun'], ['dark', 'moon']].map(([v, i]) => `<button data-act="theme" data-id="${v}" data-f="th${v}" aria-pressed="${theme === v}" aria-label="${v}">${icon(i)}</button>`).join('')}</div>${nav('settings', 'gear').replace('class="navi"', 'class="navi" style="width:32px;padding:0;justify-content:center;margin-top:8px"').replace(/<span>.*?<\/span>/, '')}</div></div>`;

    const tools = [];
    if (S.page === 'connections') tools.push(`<div class="wseg">${[['list', 'list', L('列表', 'List')], ['apps', 'layers', L('按程序', 'By app')], ['log', 'file', L('文本日志', 'Log')]].map(([v, i, t]) => `<button data-act="view" data-id="${v}" data-f="v${v}" aria-pressed="${S.view === v}" title="${t}" aria-label="${t}">${icon(i)}</button>`).join('')}</div><button class="wb sq" data-act="export" data-f="export" title="${L('导出 CSV', 'Export CSV')}" aria-label="${L('导出 CSV', 'Export CSV')}">${icon('download')}</button>`);
    tools.push(`<button class="wb sq" data-act="pause" data-f="pause" aria-pressed="${S.paused}" title="${L('暂停刷新（分流照常）', 'Pause refresh (routing continues)')}" aria-label="${L('暂停刷新', 'Pause refresh')}">${icon(S.paused ? 'play' : 'pause')}</button>`);
    el.pbar.innerHTML = `${top ? `<div class="ptabs">${PAGES.map((p) => `<button data-act="go" data-id="${p[0]}" data-f="nav${p[0]}" ${S.page === p[0] ? 'aria-current="page"' : ''} title="${pageTitle(p[0])}">${icon(p[1])}<span>${pageTitle(p[0])}</span></button>`).join('')}</div>` : `<h3>${pageTitle(S.page)}</h3>`}<div class="ptools">${tools.join('')}</div>`;

    const main = S.ports[0];
    el.sbar.innerHTML = `<span class="cap opt">v0.01</span><button class="cap" data-act="go" data-id="engines" data-f="sb"><span class="dot ${S.running ? 'on' : ''}"></span>${esc(engineName())} ${S.running ? L('运行中', 'running') : L('已停止', 'stopped')}${main.on && S.running ? ` · ${main.addr}` : ''}</button>
      <span>${L('活跃', 'Active')} ${activeConns().length}</span><span class="opt">${L('累计', 'Total')} ${bytes(S.total.down + S.total.up)}</span><span class="end opt"><span>${en() ? 'English' : '简体中文'}</span><span class="cap">${S.paused ? L('已暂停', 'Paused') : L('每 1 秒刷新', 'Every 1 s')}</span></span>`;

    $('[data-hint]').textContent = S.hidden ? L('窗口已收进托盘，点右边图标叫回来。分流照常运行。', 'Hidden to the tray. Click the icon to bring it back; routing keeps running.') : L('托盘图标可以点', 'The tray icon works');
    $('.tray i').className = S.running ? 'on' : '';
    $('.tray').setAttribute('aria-label', L('托盘菜单', 'Tray menu'));
    $('[data-clock]').textContent = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    el.menu.innerHTML = S.tray ? `<div class="tray-menu"><button data-act="show">${S.hidden ? L('打开主窗口', 'Show window') : L('收进托盘', 'Hide window')}</button><button data-act="run">${S.running ? L('停止引擎', 'Stop engine') : L('启动引擎', 'Start engine')}</button><button data-act="go" data-id="rules">${L('分流规则', 'Rules')}</button></div>` : '';
    el.win.classList.toggle('min', S.hidden);

    const search = SEARCHABLE[S.page];
    el.search.parentElement.classList.toggle('off', !search);
    if (search) {
      el.search.placeholder = L(...search);
      el.search.setAttribute('aria-label', L(...search));
    }
    for (const [act, zh, english] of [['pin', '置顶', 'Pin'], ['minimize', '最小化到托盘', 'Minimise to tray'], ['full', '全屏预览', 'Full screen']]) root.querySelectorAll(`.wbtns [data-act="${act}"]`).forEach((b) => b.setAttribute('aria-label', L(zh, english)));

    const chapters = $('[data-chapters]');
    chapters.innerHTML = [['overview', '总览', 'Overview'], ['connections', '连接', 'Connections'], ['rules', '规则', 'Rules'], ['proxies', '节点', 'Proxies'], ['ports', '端口', 'Ports'], ['engines', '引擎', 'Engines'], ['protection', '防护', 'Protection'], ['tools', '工具', 'Tools'], ['settings', '设置', 'Settings']]
      .map(([id, zh, english]) => `<button type="button" data-act="go" data-id="${id}" data-f="ch${id}" aria-pressed="${S.page === id}">${L(zh, english)}</button>`).join('');
    $('[data-tour-label]').textContent = tour.on ? L('正在自动演示', 'Playing the tour') : L('模拟数据，可直接操作窗口', 'Simulated data, go ahead and click');
    $('.demo-state button').textContent = tour.on ? L('暂停', 'Pause') : L('播放演示', 'Play tour');
    $('[data-fullbtn]').textContent = root.classList.contains('full') ? L('退出全屏 (Esc)', 'Exit (Esc)') : L('全屏预览', 'Full screen');
  }

  let pressing = false;
  let drag = null;

  function render() {
    const active = document.activeElement;
    const key = root.contains(active) ? active.dataset.f : null;
    const top = el.pane.scrollTop;
    const left = el.pane.querySelector('.grid-scroll')?.scrollLeft || 0;
    renderChrome();
    el.pane.innerHTML = VIEW[S.page]();
    el.modal.innerHTML = modal();
    el.pane.scrollTop = top;
    const grid = el.pane.querySelector('.grid-scroll');
    if (grid) grid.scrollLeft = left;
    if (key) root.querySelector(`[data-f="${key}"]`)?.focus({ preventScroll: true });
  }

  // 定时刷新让开正在进行的操作：按住指针、打开下拉、弹窗里输入、拖动排序。
  function busy() {
    const a = document.activeElement;
    return pressing || drag || S.modal || (root.contains(a) && (a.tagName === 'SELECT' || (a.tagName === 'INPUT' && a !== el.search)));
  }

  function go(page) {
    S.page = page;
    S.search = '';
    el.search.value = '';
    S.hidden = false;
    S.confirmDel = null;
    S.modal = null;
    el.pane.scrollTop = 0;
    render();
  }

  /* ───────── 操作 ───────── */

  function move(id, to) {
    const from = rules.findIndex((r) => r.id === id);
    if (from < 0 || to < 0 || to >= rules.length || from === to) return;
    rules.splice(to, 0, rules.splice(from, 1)[0]);
    S.flash = id;
    reconnect();
  }

  function setRunning(on) {
    S.running = on;
    S.tray = false;
    reconnect();
  }

  function setFull(on) {
    root.classList.toggle('full', on);
    document.body.style.overflow = on ? 'hidden' : '';
  }

  const act = {
    go: (id) => go(id),
    run: () => setRunning(!S.running),
    toggle: (id) => {
      const r = rules.find((x) => x.id === id);
      r.enabled = !r.enabled;
      reconnect();
    },
    del: (id) => {
      if (S.confirmDel !== id) {
        S.confirmDel = id;
        return;
      }
      rules.splice(rules.findIndex((r) => r.id === id), 1);
      S.confirmDel = null;
      reconnect();
    },
    edit: (id) => (S.modal = { kind: 'add', id }),
    modal: (id) => (S.modal = { kind: id }),
    close: () => (S.modal = null),
    filter: (id) => (S.filter = id),
    sel: (id) => (S.sel = S.sel === +id || id === '0' ? null : +id),
    view: (id) => (S.view = id),
    pause: () => (S.paused = !S.paused),
    pin: () => {
      const b = root.querySelector('.pin');
      b.setAttribute('aria-pressed', b.getAttribute('aria-pressed') !== 'true');
    },
    minimize: () => (S.hidden = true),
    show: () => {
      S.hidden = !S.hidden;
      S.tray = false;
    },
    tray: () => (S.tray = !S.tray),
    full: () => setFull(!root.classList.contains('full')),
    tour: () => (tour.on ? tour.stop() : tour.start()),
    fail: (id) => {
      net.nodes[id].up = !net.nodes[id].up;
      reconnect();
    },
    speed: () => {
      S.testing = true;
      Object.values(net.nodes).forEach((n) => (n.ms = null));
      Object.values(net.nodes).forEach((n, i) =>
        setTimeout(() => {
          n.ms = n.up ? Math.round([38, 61, 72, 156, 190][i % 5] * (0.85 + Math.random() * 0.3)) : null;
          if (i === Object.keys(net.nodes).length - 1) S.testing = false;
          if (S.page === 'proxies') render();
        }, 450 * (i + 1)),
      );
    },
    port: (id) => {
      const p = S.ports.find((x) => x.id === id);
      p.on = !p.on;
    },
    copy: (text) => window.PFSite?.copy(text),
    os: (id) => {
      S.os = id;
      if (!ENGINES.some((e) => e.id === S.main && e.os.includes(id))) S.main = 'tun';
      if (id !== 'windows') S.wfp = false;
      reconnect();
    },
    engine: (id) => {
      if (id === 'mixed') S.mixed = !S.mixed;
      else if (id === 'wfpfw') S.wfp = !S.wfp;
      else S.main = S.main === id ? null : id;
      S.running = S.mixed || !!S.main;
      reconnect();
    },
    flag: (id) => (S.policy[id] = !S.policy[id]),
    max: (id) => (S.policy.max = +id),
    tool: (id) => {
      S.tool = id;
      S.toolOut = null;
      S.toolInput = undefined;
    },
    theme: (id) => window.PFSite?.setTheme(id),
    nav: (id) => (S.nav = id),
    lang: (id) => window.PFSite?.setLang(id),
    export: () => {
      const rows = [['process', 'target', 'protocol', 'action', 'rule', 'state', 'received'], ...S.conns.map((c) => [c.flow.proc, `${c.flow.host}:${c.flow.port}`, c.flow.proto, actionLabel(c.action), ruleName(c.rule), c.state, Math.round(c.down)])];
      const csv = '\ufeff' + rows.map((r) => r.map((v) => `"${String(v).replace(/^([=+\-@])/, "'$1").replace(/"/g, '""')}"`).join(',')).join('\r\n');
      const a = Object.assign(document.createElement('a'), { href: URL.createObjectURL(new Blob([csv], { type: 'text/csv' })), download: 'connections-demo.csv' });
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    },
  };

  root.addEventListener('click', (ev) => {
    if (ev.target.matches('[data-backdrop]')) {
      S.modal = null;
      render();
      return;
    }
    const b = ev.target.closest('[data-act]');
    if (!b || b.tagName === 'SELECT') return;
    const name = b.dataset.act;
    if (name !== 'tour') tour.stop();
    if (name !== 'del') S.confirmDel = null;
    if (name !== 'tray') S.tray = false;
    act[name]?.(b.dataset.id);
    render();
  });

  root.addEventListener('change', (ev) => {
    const t = ev.target;
    const { act: name, id } = t.dataset;
    if (!name) return;
    tour.stop();
    if (name === 'rule-action') rules.find((r) => r.id === id).action = t.value;
    else if (name === 'def-action') S.def.action = t.value;
    else if (name === 'pick') net.groups[id].selected = t.value;
    else if (name === 'route') S.ports.find((p) => p.id === id).route = t.value;
    else if (name === 'policy') S.policy[id] = t.value;
    else return;
    t.blur();
    reconnect();
    render();
  });

  root.addEventListener('submit', (ev) => {
    ev.preventDefault();
    const form = ev.target;
    const v = Object.fromEntries(new FormData(form));
    const kind = form.dataset.form;
    if (kind === 'test') {
      const conn = { proc: v.proc.trim(), host: v.host.trim(), port: +v.port || 443, proto: v.proto === 'any' ? 'tcp' : v.proto };
      const { rule, index, action, out } = decide(conn);
      S.modal.values = v;
      S.modal.result = `${rule ? `${L('命中', 'Matches')} #${index + 1} <b>${esc(tx(rule.name))}</b>` : `<b>${L('默认规则', 'Default rule')}</b>`}<br>${L('动作', 'Action')}: ${esc(actionLabel(action))}${out.ok || out.reason === 'rule-block' ? '' : `<br>${reason(out.reason)}`}`;
      if (rule) S.flash = rule.id;
    } else if (kind === 'add') {
      const existing = rules.find((r) => r.id === S.modal.id);
      const data = { procs: v.procs, hosts: v.hosts, ports: v.ports, proto: v.proto, action: v.action };
      if (existing) Object.assign(existing, data, v.name && v.name !== tx(existing.name) ? { name: v.name } : {});
      else rules.unshift({ id: `u${Date.now()}`, name: v.name || L('新规则', 'New rule'), enabled: true, hits: 0, ...data });
      S.flash = existing ? existing.id : rules[0].id;
      S.modal = null;
      S.filter = 'all';
      reconnect();
    } else if (kind === 'node') {
      const id = `n${Date.now()}`;
      net.nodes[id] = { name: v.name || L('新节点', 'New node'), proto: v.proto, udp: v.proto === 'SOCKS5' || v.proto === 'Shadowsocks', up: true, addr: v.addr, ms: null };
      S.modal = null;
      document.dispatchEvent(new CustomEvent('pf:config'));
    } else if (kind === 'tool') {
      const q = v.q.trim();
      S.toolInput = q;
      const good = /^[a-z0-9.\-:[\]/]+$/i.test(q);
      S.toolOut = !good
        ? L('请输入域名、域名:端口或网址。', 'Enter a domain, host:port or URL.')
        : S.tool === 'dns'
          ? `IPv4 · 203.0.113.${(q.length * 7) % 250}<br>IPv6 · 2001:db8::${(q.length * 3).toString(16)}<br><span class="faint">${L('模拟结果', 'Simulated')}</span>`
          : `<span class="dot on"></span>${esc(q)} ${L('可以连接', 'is reachable')} · ${18 + (q.length % 30)} ms<br><span class="faint">${L('模拟结果', 'Simulated')}</span>`;
    }
    render();
  });

  el.search.addEventListener('input', () => {
    S.search = el.search.value;
    el.pane.innerHTML = VIEW[S.page]();
  });

  el.pane.addEventListener('pointermove', (ev) => {
    const chart = ev.target.closest('[data-chart]');
    const next = chart ? Math.min(1, Math.max(0, (ev.clientX - chart.getBoundingClientRect().left) / chart.getBoundingClientRect().width)) : null;
    if (next === S.hover || drag) return;
    S.hover = next;
    if (S.page === 'overview') render();
  });

  /* 规则拖动排序：指针事件，鼠标和触摸都能用。 */
  root.addEventListener('pointerdown', (ev) => {
    pressing = true;
    const grip = ev.target.closest('[data-grip]');
    if (!grip || grip.disabled) return;
    ev.preventDefault();
    tour.stop();
    drag = { id: grip.dataset.grip, to: null };
    grip.closest('tr').classList.add('dragging');
  });
  window.addEventListener('pointermove', (ev) => {
    if (!drag) return;
    const row = document.elementFromPoint(ev.clientX, ev.clientY)?.closest('tr[data-row]');
    el.pane.querySelectorAll('.drop-above,.drop-below').forEach((r) => r.classList.remove('drop-above', 'drop-below'));
    drag.to = null;
    if (!row || row.dataset.row === drag.id) return;
    const to = rules.findIndex((r) => r.id === row.dataset.row);
    drag.to = to;
    row.classList.add(to < rules.findIndex((r) => r.id === drag.id) ? 'drop-above' : 'drop-below');
  });
  const release = () => {
    pressing = false;
    if (!drag) return;
    const { id, to } = drag;
    drag = null;
    if (to != null) move(id, to);
    render();
  };
  window.addEventListener('pointerup', release);
  window.addEventListener('pointercancel', release);

  root.addEventListener('keydown', (ev) => {
    const grip = ev.target.closest('[data-grip]');
    if (grip && ev.ctrlKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      const i = rules.findIndex((r) => r.id === grip.dataset.grip);
      move(grip.dataset.grip, i + (ev.key === 'ArrowUp' ? -1 : 1));
      render();
    } else if (ev.key === 'Enter' && ev.target.matches('tr[data-act]')) {
      ev.target.click();
    }
  });
  document.addEventListener('keydown', (ev) => {
    if (ev.key !== 'Escape') return;
    if (S.modal) S.modal = null;
    else if (root.classList.contains('full')) setFull(false);
    else if (S.tray) S.tray = false;
    else return;
    render();
  });

  /* ───────── 自动演示 ───────── */

  const tour = {
    on: false,
    timer: 0,
    undo: [],
    start() {
      this.on = true;
      this.i = 0;
      this.next();
    },
    stop() {
      if (!this.on) return;
      this.on = false;
      clearTimeout(this.timer);
      this.undo.splice(0).forEach((f) => f());
    },
    next() {
      const lan = () => rules.findIndex((r) => r.id === 'lan');
      const web = () => rules.findIndex((r) => r.id === 'web');
      const steps = [
        () => go('overview'),
        () => go('rules'),
        () => {
          const from = lan();
          const to = web();
          if (from < 0 || to < 0 || from > to) return;
          move('lan', to);
          this.undo.push(() => {
            move('lan', from);
          });
          render();
        },
        () => go('connections'),
        () => {
          this.undo.splice(0).forEach((f) => f());
          go('proxies');
        },
        () => {
          const was = net.nodes.hk.up;
          net.nodes.hk.up = false;
          this.undo.push(() => {
            net.nodes.hk.up = was;
            reconnect();
          });
          reconnect();
          render();
        },
        () => go('overview'),
        () => {
          this.undo.splice(0).forEach((f) => f());
          go('engines');
        },
      ];
      steps[this.i % steps.length]();
      this.i++;
      render();
      this.timer = setTimeout(() => this.on && this.next(), 3600);
    },
  };

  /* ───────── 启动 ───────── */

  seed();
  render();
  setInterval(() => {
    if (S.running) {
      // 偶尔换一条连接，让命中次数和连接记录动起来。
      if (Math.random() < 0.3) {
        const list = activeConns();
        const c = list[Math.floor(Math.random() * list.length)];
        if (c) {
          Object.assign(c, { state: 'closed', dr: 0, ur: 0 });
          open(c.flow);
        }
      }
    }
    step(1);
    if (!S.paused && !busy() && !document.hidden) {
      S.flash = null;
      render();
    }
  }, 1000);

  document.addEventListener('pf:lang', () => {
    // 已经生成的结果是上一种语言的，清掉。
    S.toolOut = null;
    if (S.modal) S.modal.result = null;
    render();
  });
  document.addEventListener('pf:theme', render);

  window.PFDemo = {
    go(page, options) {
      tour.stop();
      Object.assign(S, options || {});
      go(page);
      root.scrollIntoView({ behavior: 'smooth', block: 'start' });
    },
    highlight(id) {
      S.flash = id;
      render();
    },
    processes: () => [...new Set(flows.map((f) => f.proc))],
    targets: () => flows.map((f) => ({ proc: f.proc, host: f.host, port: f.port, proto: f.proto })),
    trace(conn) {
      const why = E.explain(rules, conn);
      return rules.map((r, i) => ({ n: i + 1, name: tx(r.name), why: why[i], action: actionLabel(conn.proto === 'udp' && r.udp ? r.udp : r.action) })).concat({
        n: 0,
        name: L('默认规则', 'Default rule'),
        why: why.includes('hit') ? 'after' : 'hit',
        action: actionLabel(S.def.action),
      });
    },
    evaluate(conn) {
      const hit = decide(conn);
      return {
        ok: hit.out.ok,
        rule: hit.rule ? `#${hit.index + 1} ${tx(hit.rule.name)}` : L('默认规则', 'Default rule'),
        action: actionLabel(hit.action),
        reason: hit.out.ok ? '' : reason(hit.out.reason),
        via: hit.out.path.map((n) => tx(net.nodes[n]?.name || net.nics[n]?.name)),
      };
    },
  };
})();
