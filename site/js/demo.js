// 可直接操作的界面演示。全部是浏览器里的模拟数据：不发任何网络请求，刷新页面即复原。
(function () {
  'use strict';
  const E = window.PFEngine;
  const root = document.getElementById('demo');
  if (!root || !E) return;

  const I18N = window.PFI18N;
  const L = I18N.t;
  const A = I18N.a;
  const tx = (v) => (v && typeof v === 'object' ? L(v.zh, v.en) : v);
  // demo-detail.js 从这里接进来。
  const ctx = { modals: {}, submit: {}, before: [], after: [], busy: [], leave: [] };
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
    { id: 'ads', group: { zh: '安全与内网', en: 'Safety and LAN' }, name: { zh: '广告与跟踪', en: 'Ads and trackers' }, procs: '', hosts: '*.ads.test; *.track.example', ports: '', proto: 'any', action: 'block', enabled: true, hits: 0 },
    { id: 'lan', group: { zh: '安全与内网', en: 'Safety and LAN' }, name: { zh: '局域网直连', en: 'LAN stays direct' }, procs: '', hosts: '192.168.0.0/16; 10.0.0.0/8', ports: '', proto: 'any', action: 'direct', enabled: true, hits: 0 },
    { id: 'db', group: { zh: '安全与内网', en: 'Safety and LAN' }, name: { zh: '数据库禁止外连', en: 'No external database' }, procs: '', hosts: '', ports: '3306', proto: 'tcp', action: 'block', enabled: true, hits: 0 },
    { id: 'web', group: { zh: '日常应用', en: 'Everyday apps' }, name: { zh: '浏览器走香港', en: 'Browser via Hong Kong' }, procs: 'browser', hosts: '', ports: '', proto: 'any', action: 'proxy:hk', enabled: true, hits: 0 },
    { id: 'music', group: { zh: '日常应用', en: 'Everyday apps' }, name: { zh: '音乐走东京', en: 'Music via Tokyo' }, procs: 'musicbox', hosts: '', ports: '', proto: 'any', action: 'proxy:tk', enabled: true, hits: 0 },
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
    opts: {
      autostart: false, memory: true, toTray: true, encrypt: false, strict: false, strictArmed: false, fakeip: false, wifi: false, portAuto: true,
      tcpRepeat: true, dnsRepeat: true, dnsOnlyA: true, directDetail: true, window: 5, limit: 40, idle: 180, poll: 30,
      anim: true, frame: false, holdSort: true, scale: 100, refresh: 1, band: 'auto',
    },
    wifiNets: [{ id: 'Office-5G', signal: 86 }, { id: 'Home', signal: 64 }, { id: 'Phone-hotspot', signal: 41 }],
    ipShown: false,
    scripts: [{ id: 's1', name: { zh: '挂载内网盘', en: 'Mount the intranet drive' }, delay: 10, on: true, result: null }],
    format: 'toml',
    connProto: 'all',
    connState: 'all',
    checked: new Set(),
    checkedRules: new Set(),
    protoFilter: 'all',
    outFilter: 'all',
    profile: 'current',
    proxyTab: 'all',
    exit: {},
    testUrl: 'https://www.bing.com',
    portTest: false,
    sysProxy: '',
    portQuery: '',
    setQuery: '',
    section: 'look',
    setFlash: null,
    log: [],
    tick: 0,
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
    S.log.push(`${new Date().toLocaleTimeString([], { hour12: false })} ${flow.proc} -> ${flow.host}:${flow.port} ${action} [${state}]`);
    if (S.log.length > 100) S.log.shift();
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
      <div><div class="lbl"><span><i style="background:${color}"></i>${label}</span><small>${extra}</small></div>
      <div class="num">${value}<small>${unit}</small></div><div class="sub">${sub}</div>${spark(series, color)}</div>`;
    const [dv, du] = bytes(last.down).split(' ');
    const [uv, uu] = bytes(last.up).split(' ');
    const max = (k) => Math.max(0, ...S.hist.map((h) => h[k]));
    const act = activeConns();
    const all = S.total.direct + S.total.proxy + S.total.nic;
    return `<div class="band">
      ${col(L('实时下行', 'Download'), 'var(--w-down)', dv, `${du}/s`, `${L('累计下行', 'Total')} ${bytes(S.total.down)}`, S.hist.map((h) => h.down), `${L('峰值', 'Peak')} ${rate(max('down'))}`)}
      ${col(L('实时上行', 'Upload'), 'var(--w-up)', uv, `${uu}/s`, `${L('累计上行', 'Total')} ${bytes(S.total.up)}`, S.hist.map((h) => h.up), `${L('峰值', 'Peak')} ${rate(max('up'))}`)}
      ${col(L('活跃连接', 'Connections'), 'var(--w-active)', last.active, '', `TCP ${act.filter((c) => c.flow.proto === 'tcp').length} · UDP ${act.filter((c) => c.flow.proto === 'udp').length} · ${L('本次累计', 'total')} ${S.opened}`, S.hist.map((h) => h.active), `${L('峰值', 'Peak')} ${max('active')}`)}
      ${col(L('规则耗时', 'Match time'), 'var(--w-eval)', last.eval.toFixed(2), 'µs', `${L('已拦截', 'Blocked')} ${S.blocked}`, S.hist.map((h) => h.eval), `${L('代理', 'Proxy')} ${all ? Math.round((S.total.proxy / all) * 100) : 0}%`)}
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
    const at = (f) => time(h[Math.round(f * (h.length - 1))]);
    return `<div><div class="between"><div><h5>${L('分流速率', 'Routed traffic')}</h5><div class="sub">${L('最近 60 秒 · 上下行合计', 'Last 60 s · both directions')}</div></div>
      <div class="legend"><span><i style="background:var(--w-up)"></i>${L('直连', 'Direct')}</span><span><i style="background:var(--w-down)"></i>${L('代理', 'Proxy')}</span></div></div>
      <div class="chart-wrap"><div class="yaxis">${[1, 0.75, 0.5, 0.25, 0].map((f) => `<span>${rate(max * f)}</span>`).join('')}</div>
      <div class="plot" data-chart><svg class="chart" viewBox="0 0 600 150" preserveAspectRatio="none" role="img" aria-label="${L('分流速率曲线', 'Routed traffic chart')}">
      ${[0.01, 0.25, 0.5, 0.75].map((f) => `<line x1="0" x2="600" y1="${150 * f}" y2="${150 * f}" stroke="var(--w-line)" vector-effect="non-scaling-stroke"/>`).join('')}
      ${area(h.map((x) => x.proxy), 600, 150, 'var(--w-down)', max)}${area(h.map((x) => x.direct), 600, 150, 'var(--w-up)', max)}${cursor}</svg>${readout}</div>
      <div class="xaxis"><span>${time(h[0])}</span><span>${at(0.33)}</span><span>${at(0.66)}</span><span>${time(h[h.length - 1])}</span></div></div></div>`;
  }

  function ranking(title, entries, nameOf) {
    const top = Object.entries(entries).sort((a, b) => b[1] - a[1]).slice(0, 5);
    const max = top[0]?.[1] || 1;
    return `<div><h5>${title}</h5><div class="sub">${L('按上下行合计取前 5 项 · 条长相对首项', 'Top 5 by total bytes, bars relative to the first')}</div>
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
    const box = (x, y, label, v, cls) => `<rect class="${cls || ''}" x="${x}" y="${y}" width="180" height="28" rx="6"/><text x="${x + 10}" y="${y + 18}">${esc(label)}</text><text class="v" x="${x + 170}" y="${y + 18}" text-anchor="end">${rate(v)}</text>`;
    let svg = '';
    for (const [key, v] of links) {
      const [a, o] = key.split('>');
      svg += curve(190, ya(apps.indexOf(a)) + 14, 430, yo(outs.indexOf(o)) + 14, width(v), color(o));
    }
    outs.forEach((o, i) => {
      if (o !== 'block') svg += curve(610, yo(i) + 14, 780, H / 2 + 4, width(outSet.get(o).w), color(o));
    });
    apps.forEach((a, i) => (svg += box(10, ya(i), a, appSet.get(a))));
    outs.forEach((o, i) => (svg += box(430, yo(i), outSet.get(o).name, outSet.get(o).w, o === 'block' ? '' : 'node')));
    svg += box(780, H / 2 - 10, L('互联网', 'Internet'), total);
    return `<div class="box"><h5>${L('可视化分流拓扑', 'Routing topology')}</h5><div class="sub">${L('应用 → 出口 → 互联网，改规则后连线马上跟着变', 'App → outlet → internet. Edit a rule and the lines move.')}</div>
      <div style="overflow-x:auto"><svg class="sankey" viewBox="0 0 970 ${H}" role="img" aria-label="${L('分流拓扑图', 'Routing topology')}">${links.size ? svg : `<text x="10" y="24">${L('引擎已停止，没有连接', 'Engine stopped, no connections')}</text>`}</svg></div></div>`;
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

  /* 常用小部件 */
  const sw = (checked, label, attrs) => `<button class="switch" role="switch" aria-checked="${!!checked}" aria-label="${esc(label)}" ${attrs}></button>`;
  const seg = (act, current, items, key) => `<div class="wseg">${items.map(([v, t]) => `<button type="button" data-act="${act}" data-id="${v}" data-f="${key || act}-${v}" aria-pressed="${String(current) === String(v)}">${t}</button>`).join('')}</div>`;
  const select = (attrs, current, items, dense) => `<select class="wsel${dense ? ' dense' : ''}" ${attrs}>${items.map(([v, t]) => `<option value="${esc(v)}"${String(v) === String(current) ? ' selected' : ''}>${esc(t)}</option>`).join('')}</select>`;
  const ibtn = (ico, label, attrs, cls) => `<button type="button" class="icon-btn${cls ? ` ${cls}` : ''}" aria-label="${esc(label)}" title="${esc(label)}" ${attrs || ''}>${icon(ico)}</button>`;
  // 演示里做不了的动作（导入文件、装依赖等）点了给一句说明。
  const na = (label, ico, cls) => `<button type="button" class="wb${cls ? ` ${cls}` : ''}" data-act="na" data-id="${esc(label)}">${ico ? icon(ico) : ''}${esc(label)}</button>`;

  const engineButton = () =>
    `<button class="wb${S.running ? '' : ' primary'}" data-act="run" data-f="run">${icon(S.running ? 'stop' : 'play')}${S.running ? L('停止监听', 'Stop') : L('启动', 'Start')}</button>`;
  const engineSelect = () =>
    select(`data-act="engine-pick" data-f="ep" aria-label="${L('接管方式', 'Capture mode')}"`, S.main || 'mixed', ENGINES.filter((e) => e.os.includes(S.os) && e.id !== 'wfpfw').map((e) => [e.id, e.id === 'mixed' ? 'Mixed' : L(...e.name)]));

  const PROFILES = [
    ['current', ['未存档的配置', 'Unsaved configuration']],
    ['work', ['办公室', 'Office']],
    ['home', ['家里', 'Home']],
  ];
  // 档案只改哪些规则启用，够演示“切换后走向跟着变”。
  const PROFILE_OFF = { current: ['media'], work: ['music', 'game', 'media'], home: ['db'] };

  const kindOf = (a) => {
    const k = a.split(':')[0];
    return k === 'group' || k === 'chain' || k === 'proxy' ? 'proxy' : k;
  };

  const VIEW = {
    overview() {
      const t = S.total;
      const part = (label, color, sum) => `<div class="split"><div class="between mid"><span><i style="background:${color}"></i>${label}</span><span>${bytes(sum)}</span></div>
        <div class="sub">${L('下行', 'Received')} ${bytes(sum * 0.8)} · ${L('上行', 'Sent')} ${bytes(sum * 0.2)}</div></div>`;
      return `${band()}
        <div class="box chart-card">${rateChart()}<div><h5>${L('累计流量', 'Total traffic')}</h5><div class="sub">${L('按实际转发路径统计', 'Counted by the path actually taken')}</div>
          ${part(L('直连', 'Direct'), 'var(--w-up)', t.direct)}${part(L('代理', 'Proxy'), 'var(--w-down)', t.proxy)}${t.nic ? part(L('指定网卡', 'Adapter'), 'var(--w-active)', t.nic) : ''}</div></div>
        <div class="box two-col">${ranking(L('应用累计', 'By app'), S.apps, (k) => appIcon(k) + esc(k))}${ranking(L('节点累计', 'By node'), S.nodeBytes, (k) => esc(tx(net.nodes[k]?.name) || k))}</div>
        ${sankey()}`;
    },

    connections() {
      const terms = S.search.toLowerCase().split('|').map((s) => s.trim()).filter(Boolean);
      const rows = S.conns.filter(
        (c) =>
          (!terms.length || terms.some((t) => `${c.flow.proc} ${c.flow.host}:${c.flow.port} ${ruleName(c.rule)} ${actionLabel(c.action)}`.toLowerCase().includes(t))) &&
          (S.connProto === 'all' || c.flow.proto === S.connProto) &&
          (S.connState === 'all' || c.state === S.connState),
      );
      const status = (c) =>
        ({ active: `<span class="dot on"></span>${L('活跃', 'Active')}`, closed: `<span class="dot"></span>${L('已关闭', 'Closed')}`, blocked: `<span class="dot bad"></span>${L('已阻断', 'Blocked')}`, failed: `<span class="dot bad"></span>${L('失败', 'Failed')}` })[c.state];
      const route = (c) => (c.out.kind === 'direct' ? L('直连 (默认网卡)', 'Direct (default NIC)') : c.out.kind === 'block' ? L('阻断', 'Block') : `${L('代理', 'Proxy')} -> ${c.out.path.map((n) => tx(net.nodes[n]?.name || net.nics[n]?.name)).join(' -> ') || actionLabel(c.action)}`);
      const heat = (v) => (v > 512 ? ` style="background:color-mix(in srgb, var(--w-eval) ${Math.min(22, Math.max(4, Math.log10(v / 500) * 8)).toFixed(0)}%, transparent)"` : '');
      const rowOf = (c, child) => `<tr class="${S.sel === c.id ? 'sel' : ''}${c.state === 'closed' ? ' off' : ''}" data-act="sel" data-id="${c.id}" data-f="c${c.id}" tabindex="0">
          <td><input type="checkbox" class="check" data-act="check" data-id="${c.id}" data-f="k${c.id}" ${S.checked.has(c.id) ? 'checked' : ''} aria-label="${L('选中', 'Select')} ${esc(c.flow.proc)}">&nbsp;&nbsp;${child ? '' : appIcon(c.flow.proc) + esc(c.flow.proc)}</td>
          <td>${esc(c.flow.host)}:${c.flow.port}</td><td class="muted">${c.flow.proto.toUpperCase()}</td>
          <td class="clip">${esc(route(c))} <span class="faint">· ${esc(ruleName(c.rule))}</span></td><td>${status(c)}</td>
          <td class="r"${heat(c.dr)}>${rate(c.dr)}</td><td class="r"${heat(c.ur * 4)}>${rate(c.ur)}</td><td class="r">${bytes(c.down)}</td><td class="r">${bytes(c.up)}</td><td class="r muted">${c.age} ${L('秒', 's')}</td></tr>`;
      const count = (st) => S.conns.filter((c) => c.state === st).length;
      const sum = (k) => rows.reduce((a, c) => a + c[k], 0);
      let body;
      if (S.view === 'log') {
        body = `<div class="grid-card"><pre class="log">${rows.slice(-40).map((c) => esc(`${c.state.padEnd(7)} ${c.flow.proto.toUpperCase()} ${c.flow.proc} -> ${c.flow.host}:${c.flow.port}  ${actionLabel(c.action)}  [${ruleName(c.rule)}]${c.out.ok ? '' : '  ' + reason(c.out.reason)}`)).join('\n')}</pre></div>`;
      } else {
        let list = rows.map((c) => rowOf(c));
        if (S.view === 'apps') {
          list = [...new Set(rows.map((c) => c.flow.proc))].sort().flatMap((p) => {
            const mine = rows.filter((c) => c.flow.proc === p);
            const total = (k) => mine.reduce((a, c) => a + c[k], 0);
            return [`<tr><td colspan="5"><b>${appIcon(p)}${esc(p)}</b> <span class="faint">${mine.length} ${L('条', 'connections')}</span></td><td class="r">${rate(total('dr'))}</td><td class="r">${rate(total('ur'))}</td><td class="r">${bytes(total('down'))}</td><td class="r">${bytes(total('up'))}</td><td></td></tr>`, ...mine.map((c) => rowOf(c, true))];
          });
        }
        const bar = S.checked.size
          ? `<div class="foot-line"><span>${L('已选', 'Selected')} ${S.checked.size}</span><span><button type="button" class="wb dense" data-act="close-conns" data-f="cc">${L('关闭连接', 'Close connections')}</button> <button type="button" class="wb dense" data-act="rule-from" data-f="rf">${L('按此建规则', 'New rule from this')}</button></span></div>`
          : '';
        body = `<div class="grid-card fill-card"><table class="wt"><thead><tr><th><b>${rows.length}</b>${L('应用', 'App')}</th><th>${L('目标', 'Target')}</th>
          <th>${select(`data-act="conn-proto" data-f="cp" aria-label="${L('协议', 'Protocol')}"`, S.connProto, [['all', L('协议', 'Protocol')], ['tcp', 'TCP'], ['udp', 'UDP']], true)}</th><th>${L('动作 / 规则', 'Action / rule')}</th>
          <th>${select(`data-act="conn-state" data-f="cs" aria-label="${L('状态', 'State')}"`, S.connState, [['all', L('状态', 'State')], ['active', L('活跃', 'Active')], ['closed', L('已关闭', 'Closed')], ['blocked', L('已阻断', 'Blocked')], ['failed', L('失败', 'Failed')]], true)}</th>
          <th class="r"><b>${rate(sum('dr'))}</b>${L('下行速度', 'Down')}</th><th class="r"><b>${rate(sum('ur'))}</b>${L('上行速度', 'Up')}</th><th class="r"><b>${bytes(sum('down'))}</b>${L('下行', 'Received')}</th><th class="r"><b>${bytes(sum('up'))}</b>${L('上行', 'Sent')}</th><th class="r">${L('时长', 'Age')}</th></tr></thead>
          <tbody>${list.join('') || `<tr><td colspan="10" class="faint">${S.running ? L('没有匹配的连接', 'No matching connections') : L('引擎已停止', 'Engine stopped')}</td></tr>`}</tbody></table>
          ${bar}<div class="foot-line"><span>${L('活跃', 'Active')} ${count('active')} · ${L('已关闭', 'Closed')} ${count('closed')} · ${L('已阻断', 'Blocked')} ${count('blocked')} · ${L('失败', 'Failed')} ${count('failed')}</span><span>${L('当前快照', 'Snapshot')} ${rows.length} / ${S.conns.length}</span></div></div>`;
      }
      const c = S.conns.find((x) => x.id === S.sel);
      const detail = c
        ? `<aside class="box detail"><div class="between mid"><h5>${appIcon(c.flow.proc)}${esc(c.flow.proc)}</h5>${ibtn('x', L('关闭详情', 'Close details'), 'data-act="sel" data-id="0" data-f="close-detail"')}</div>
          <dl><dt>${L('目标', 'Target')}</dt><dd>${esc(c.flow.host)}:${c.flow.port}</dd><dt>IP</dt><dd>${c.flow.ip}</dd><dt>${L('协议', 'Protocol')}</dt><dd>${c.flow.proto.toUpperCase()}</dd>
          <dt>${L('规则', 'Rule')}</dt><dd>${esc(ruleName(c.rule))}</dd><dt>${L('动作', 'Action')}</dt><dd>${esc(actionLabel(c.action))}</dd>
          <dt>${L('经过', 'Via')}</dt><dd>${c.out.path.map((n) => esc(tx(net.nodes[n]?.name || net.nics[n]?.name))).join(' → ') || '—'}</dd>
          ${c.out.ok ? '' : `<dt>${L('原因', 'Reason')}</dt><dd>${reason(c.out.reason)}</dd>`}
          <dt>${L('下行', 'Received')}</dt><dd>${bytes(c.down)}</dd><dt>${L('上行', 'Sent')}</dt><dd>${bytes(c.up)}</dd><dt>${L('时长', 'Age')}</dt><dd>${c.age} s</dd></dl></aside>`
        : '';
      return `${S.opts.band === 'off' ? '' : band()}<div class="with-detail${c ? ' open' : ''}">${body}${detail}</div>`;
    },

    rules() {
      const terms = S.search.toLowerCase().split('|').map((s) => s.trim()).filter(Boolean);
      const passes = (r) =>
        (S.filter === 'all' || (S.filter === 'on' ? r.enabled : S.filter === 'off' ? !r.enabled : kindOf(r.action) === S.filter)) &&
        (S.protoFilter === 'all' || r.proto === 'any' || r.proto === S.protoFilter) &&
        (S.outFilter === 'all' || r.action === S.outFilter) &&
        (!terms.length || terms.some((t) => `${tx(r.name)} ${r.procs} ${r.hosts} ${actionLabel(r.action)}`.toLowerCase().includes(t)));
      const visible = rules.filter(passes);
      const filtered = visible.length !== rules.length;
      const any = `<span>${L('任意', 'Any')}</span>`;
      const hostKind = (h) => (h.includes('/') ? L('段', 'CIDR') : h.includes('-') && /^\d/.test(h) ? L('范围', 'Range') : /^\d/.test(h) ? 'IP' : h.startsWith('*.') || h.startsWith('.') ? L('缀', 'Suffix') : h.includes('*') ? L('含', 'Has') : L('域', 'Host'));
      const hosts = (h) => {
        const l = E.list(h);
        return l.length ? `<span class="pill" title="${esc(h)}"><i>${hostKind(l[0])}</i>${esc(l[0])}</span>${l.length > 1 ? ` <span class="pill" title="${esc(h)}">… +${l.length - 1}</span>` : ''}` : any;
      };
      const maxHits = Math.max(1, ...rules.map((r) => r.hits));
      const hitCell = (n) => `<td class="r" title="${n}">${n ? `<span class="hits"><i style="width:${(n / maxHits) * 100}%"></i></span>` : ''}${n} ${L('次', 'hits')}</td>`;
      const rows = visible.map((r) => {
        const i = rules.indexOf(r);
        return `<tr data-row="${r.id}" class="${r.enabled ? '' : 'off'}${S.flash === r.id ? ' hit' : ''}">
          <td><button class="grip" data-grip="${r.id}" data-f="g${r.id}" ${filtered ? 'disabled' : ''} aria-label="${L('拖动调整顺序，或按 Ctrl 加上下键', 'Drag to reorder, or Ctrl + arrow keys')}">⠿</button></td>
          <td><input type="checkbox" class="check" data-act="check-rule" data-id="${r.id}" data-f="kr${r.id}" ${S.checkedRules.has(r.id) ? 'checked' : ''} aria-label="${L('选中', 'Select')} ${esc(tx(r.name))}"></td>
          <td><span class="num-chip">${i + 1}</span></td><td>${esc(tx(r.name))}</td>
          <td>${r.procs ? E.list(r.procs).map((p) => `<span class="pill">${appIcon(p)}${esc(p)}</span>`).join(' ') : any}</td>
          <td>${hosts(r.hosts)}</td><td>${r.ports ? esc(r.ports) : any}</td>
          <td><span class="badge">${r.proto === 'any' ? L('任意', 'Any') : r.proto.toUpperCase()}</span></td>
          <td class="clip"><button type="button" class="act ${r.action.split(':')[0]}" data-action-of="${r.id}" data-f="a${r.id}" title="${esc(A('rules.list.click_change_action'))}">${esc(actionLabel(r.action))} ▾</button>${r.udp ? ` <span class="faint">UDP: ${esc(actionLabel(r.udp))}</span>` : ''}</td>
          ${hitCell(r.hits)}
          <td class="r">${ibtn('edit', L('编辑', 'Edit'), `data-act="edit" data-id="${r.id}" data-f="e${r.id}"`)}${ibtn('trash', A('common.delete'), `data-act="del" data-id="${r.id}" data-f="d${r.id}"`)}</td>
          <td class="r">${sw(r.enabled, `${L('启用', 'Enabled')} ${tx(r.name)}`, `data-act="toggle" data-id="${r.id}" data-f="t${r.id}"`)}</td></tr>`;
      });
      rows.push(`<tr><td></td><td></td><td><span class="num-chip">${rules.length + 1}</span></td><td><span class="badge">${L('默认', 'Default')}</span> ${L('默认规则', 'Default rule')}</td><td>${any}</td><td>${any}</td><td>${any}</td><td><span class="badge">${L('任意', 'Any')}</span></td>
        <td><button type="button" class="act ${S.def.action.split(':')[0]}" data-action-of="default" data-f="def">${esc(actionLabel(S.def.action))} ▾</button></td>${hitCell(S.def.hits)}<td></td><td></td></tr>`);
      const picked = S.checkedRules.size;
      return `<div class="row-tools">${select(`data-act="profile" data-f="pf" aria-label="${L('配置档案', 'Profile')}"`, S.profile, PROFILES.map(([id, n]) => [id, L(...n)]))}
          <button class="wb" data-act="modal" data-id="export" data-f="exp">${icon('file')}${L('配置与文件', 'Files')}</button><span class="sep"></span>
          ${engineSelect()}<span class="badge ${S.running ? 'ok' : ''}">${S.running ? L('运行中', 'Running') : L('已停止', 'Stopped')}</span>${engineButton()}<span class="grow"></span>
          <button class="wb" data-act="modal" data-id="test" data-f="test">${L('规则试算', 'Test a rule')}</button>
          ${select(`data-act="template" data-f="tpl" aria-label="${L('模板', 'Templates')}"`, '', [['', L('模板', 'Templates')], ...TEMPLATES.map((t, i) => [i, L(...t.name)])])}
          <button class="wb" data-act="modal" data-id="pick" data-f="pick">${icon('monitor')}${L('选择程序…', 'Pick program…')}</button>
          <button class="wb primary" data-act="modal" data-id="add" data-f="add">${icon('plus')}${L('添加', 'Add')}</button></div>
        <div class="row-tools">${seg('filter', S.filter, [['all', L('全部', 'All')], ['direct', L('直连', 'Direct')], ['proxy', L('代理', 'Proxy')], ['nic', L('网卡', 'NIC')], ['block', L('阻断', 'Block')], ['on', L('已启用', 'Enabled')], ['off', L('已停用', 'Disabled')]])}
          ${seg('proto-filter', S.protoFilter, [['all', L('全部协议', 'All protocols')], ['tcp', 'TCP'], ['udp', 'UDP']])}
          ${select(`data-act="out-filter" data-f="of" aria-label="${L('出口', 'Outlet')}"`, S.outFilter, [['all', L('全部出口', 'All outlets')], ...[...new Set(rules.map((r) => r.action))].map((a) => [a, actionLabel(a)])])}
          <button class="wb" data-act="check-all" data-f="ca">${picked ? L('取消选择', 'Clear selection') : L('全选当前筛选', 'Select all shown')}</button>
          ${picked ? `<button class="wb dense" data-act="bulk" data-id="on" data-f="bon">${L('启用', 'Enable')} ${picked}</button><button class="wb dense" data-act="bulk" data-id="off" data-f="boff">${L('停用', 'Disable')}</button><button class="wb dense" data-act="bulk" data-id="del" data-f="bdel">${esc(A('common.delete'))}</button>` : ''}</div>
        <div class="grid-card fill-card"><table class="wt"><thead><tr><th></th><th></th><th>#</th><th>${L('名称', 'Name')}</th><th>${L('应用程序', 'Process')}</th><th>${L('目标主机', 'Host')}</th><th>${L('端口', 'Port')}</th><th>${L('协议', 'Protocol')}</th><th>${L('动作', 'Action')}</th><th class="r">${L('命中', 'Hits')}</th><th></th><th class="r">${L('启用', 'On')}</th></tr></thead><tbody data-rules>${rows.join('')}</tbody></table>
        <div class="foot-line"><span>${L('已启用 {on} / 共 {all} 项', '{on} of {all} rules enabled', { on: rules.filter((r) => r.enabled).length, all: rules.length })}</span><span>${filtered ? L('清除筛选和搜索后可调序', 'Clear filters to reorder') : L('按住左侧 ⠿ 拖动即可调整顺序，越靠上优先级越高', 'Drag ⠿ to reorder. Higher rows win.')}</span></div></div>`;
    },

    proxies() {
      const q = S.search.toLowerCase().trim();
      const status = (n) => (!n.up ? `<span class="dot bad"></span>${L('连不上', 'Unreachable')}` : n.ms == null ? `<span class="dot"></span>${L('尚未探测', 'Not tested')}` : `<span class="dot on"></span>${n.ms < 1 ? '<1' : n.ms} ms`);
      const nodeRow = (id, member) => {
        const n = net.nodes[id];
        const ip = n.addr.split(':')[0];
        return `<div class="prow" data-node="${id}"><span class="faint">⠿</span><span></span>
          <span class="name${member ? ' member' : ''}">${icon('server')}${esc(tx(n.name))}</span>
          <span><span class="badge blue">${n.proto}${n.udp ? ' + UDP' : ''}</span></span><span class="muted">${esc(n.addr)}</span>
          <span>${n.ms == null ? L('尚未连接', 'Not connected') : esc(ip)}</span><span class="muted">${S.exit[id] ? esc(S.exit[id]) : L('尚未查询', 'Not queried')}</span>
          <span>${status(n)}</span><span class="r muted">${bytes(S.nodeBytes[id] || 0)}</span>
          <span class="acts">${ibtn('activity', L('测速', 'Test'), `data-act="ping" data-id="${id}" data-f="pg${id}"`)}${ibtn('globe', L('查出口 IP', 'Exit IP'), `data-act="exit" data-id="${id}" data-f="ex${id}"`)}
          ${ibtn(n.up ? 'x' : 'play', n.up ? L('模拟故障', 'Simulate outage') : L('恢复', 'Restore'), `data-act="fail" data-id="${id}" data-f="x${id}" aria-pressed="${!n.up}"`)}
          ${ibtn('edit', A('common.edit'), `data-act="edit-node" data-id="${id}" data-f="ed${id}"`)}${ibtn('trash', A('common.delete'), `data-act="del-node" data-id="${id}" data-f="z${id}"`)}</span></div>`;
      };
      const match = (id) => !q || `${tx(net.nodes[id].name)} ${net.nodes[id].addr}`.toLowerCase().includes(q);
      const grouped = new Set();
      const groups = Object.entries(net.groups)
        .map(([gid, g]) => {
          const now = E.pickMember(g, net);
          g.members.forEach((m) => grouped.add(m));
          const members = g.members.filter((m) => net.nodes[m] && (match(m) || tx(g.name).toLowerCase().includes(q)));
          if (!members.length) return '';
          return `<div class="gbox"><div class="prow group"><span class="faint">⠿</span><span></span>
            <span class="name">${icon('layers').replace('class="ico"', 'class="ico hl"')}${esc(tx(g.name))} <span class="badge">${g.members.length}</span></span>
            <span>${select(`data-act="mode" data-id="${gid}" data-f="o${gid}" aria-label="${L('选择方式', 'How to pick')}"`, g.mode, [['failover', L('故障转移', 'Failover')], ['fastest', L('自动最快', 'Fastest')], ['manual', L('手动选择', 'Manual')], ['lb', A('nodes.strat_lb')], ['random', A('nodes.strat_random')]], true)}</span>
            <span>${g.mode === 'manual' ? select(`data-act="pick" data-id="${gid}" data-f="m${gid}" aria-label="${L('当前成员', 'Active member')}"`, g.selected, g.members.map((m) => [m, tx(net.nodes[m].name)]), true) : now ? esc(tx(net.nodes[now].name)) : L('无可用成员', 'none available')}</span>
            <span></span><span></span><span>${now ? status(net.nodes[now]) : ''}</span><span class="r">${bytes(g.members.reduce((a, m) => a + (S.nodeBytes[m] || 0), 0))}</span>
            <span class="acts">${ibtn('activity', L('测速本组', 'Test this group'), 'data-act="speed"')}${ibtn('edit', A('common.edit'), `data-act="edit-group" data-id="${gid}" data-f="eg${gid}"`)}</span></div>${members.map((m) => nodeRow(m, true)).join('')}</div>`;
        })
        .join('');
      const chains = Object.entries(net.chains)
        .map(([id, c]) => `<div class="prow"><span class="faint">⠿</span><span></span><span class="name">${icon('link').replace('class="ico"', 'class="ico hl"')}${esc(tx(c.name))}</span>
          <span><span class="badge blue">${esc(A('chains.type_label', { hops: c.hops.length }))}</span></span><span class="muted">${c.hops.map((h) => esc(tx(net.nodes[h].name))).join(' → ')}</span><span class="muted">${L('只走 TCP', 'TCP only')}</span><span></span>
          <span>${c.hops.every((h) => net.nodes[h].up) ? status(net.nodes[c.hops[0]]) : `<span class="dot bad"></span>${L('连不上', 'Unreachable')}`}</span><span></span><span class="acts">${ibtn('edit', A('common.edit'), `data-act="edit-chain" data-id="${id}" data-f="ec${id}"`)}</span></div>`)
        .join('');
      const rest = Object.keys(net.nodes).filter((id) => !grouped.has(id) && match(id)).map((id) => nodeRow(id)).join('');
      const tab = S.proxyTab;
      const up = Object.values(net.nodes).filter((n) => n.up && n.ms != null).length;
      return `<div class="row-tools">${seg('proxy-tab', tab, [['all', L('全部', 'All')], ['groups', L('代理组', 'Groups')], ['chains', L('代理链', 'Chains')], ['nodes', L('单节点', 'Nodes')]])}<span class="grow"></span>
          ${na(L('导入', 'Import'), 'download')}<button class="wb" data-act="modal" data-id="export" data-f="pexp">${icon('file')}${L('导出', 'Export')}</button>
          <button class="wb" data-act="speed" data-f="speed" ${S.testing ? 'disabled' : ''}>${icon('activity')}${S.testing ? L('测速中…', 'Testing…') : L('全部测速', 'Test all')}</button>
          <button class="wb" data-act="modal" data-id="url" data-f="url">${icon('globe')}${L('测速地址', 'Test URL')}</button>
          <button class="wb" data-act="modal" data-id="group" data-f="addgroup">${icon('layers')}${L('添加代理组', 'Add group')}</button>
          <button class="wb" data-act="modal" data-id="chain" data-f="addchain">${icon('link')}${esc(A('chains.add_chain'))}</button>
          <button class="wb primary" data-act="modal" data-id="node" data-f="addnode">${icon('plus')}${L('添加节点', 'Add node')}</button></div>
        <div class="grid-card fill-card"><div class="ptable">
          <div class="prow phead"><span></span><span></span><span>${L('名称', 'Name')}</span><span>${L('类型', 'Type')}</span><span>${L('目标', 'Target')}</span><span>${L('服务器 IP', 'Server IP')}</span><span>${L('出口 IP', 'Exit IP')}</span><span>${L('状态', 'Status')}</span><span class="r">${L('本次流量', 'This session')}</span><span></span></div>
          ${tab === 'all' || tab === 'groups' ? groups : ''}
          ${(tab === 'all' || tab === 'chains') && chains ? `<div class="gbox chain"><div class="prow group"><span></span><span></span><span class="name">${icon('link')}${L('代理链', 'Chains')} <span class="badge">${Object.keys(net.chains).length}</span></span></div>${chains}</div>` : ''}
          ${tab === 'all' ? rest : tab === 'nodes' ? Object.keys(net.nodes).filter(match).map((id) => nodeRow(id)).join('') : ''}</div>
          <div class="foot-line"><span>${L('代理组', 'Groups')} ${Object.keys(net.groups).length} · ${L('代理链', 'Chains')} ${Object.keys(net.chains).length} · ${L('节点', 'Nodes')} ${Object.keys(net.nodes).length}（${L('在线', 'online')} ${up}） · ${L('本次流量', 'This session')} ${bytes(S.total.proxy)}</span><span>${L('点 ✕ 模拟故障，看故障转移和“不退回直连”', 'Use ✕ to fail a node and watch failover; nothing falls back to direct')}</span></div></div>`;
    },

    ports() {
      const routes = ['rules', 'direct', ...Object.keys(net.nodes).map((k) => `proxy:${k}`), 'group:auto'];
      const routeSel = (p) => select(`data-act="route" data-id="${p.id}" data-f="r${p.id}" aria-label="${L('路由方式', 'Route')}"`, p.route, routes.map((r) => [r, r === 'rules' ? L('跟随规则', 'Follow rules') : `${L('固定', 'Fixed')} · ${actionLabel(r)}`]), true);
      const main = S.ports[0];
      const live = (p) => (p.on && S.running ? activeConns().filter((c) => p.route === 'rules' ? true : c.action === p.route).length : 0);
      const traffic = (p) => (p.on && p.main ? `${L('上行', 'Sent')} ${rate(S.hist[S.hist.length - 1]?.up || 0)} · ${L('共', 'total')} ${bytes(S.total.up)}　${L('下行', 'Received')} ${rate(S.hist[S.hist.length - 1]?.down || 0)} · ${L('共', 'total')} ${bytes(S.total.down)}` : `${L('上行', 'Sent')} 0 B/s · ${L('共', 'total')} 0 B　${L('下行', 'Received')} 0 B/s · ${L('共', 'total')} 0 B`);
      return `<div class="box between mid"><div><h5>${L('代理端口', 'Proxy ports')}</h5><div class="sub">${L('独立监听端口，各自配置路由、网卡与客户端限制。', 'Independent listeners, each with its own route, adapter and client limits.')}</div></div>
          <div class="row-tools"><button class="wb" data-act="na" data-id="${L('刷新网卡', 'Refresh adapters')}">${icon('activity')}${L('刷新网卡', 'Refresh adapters')}</button><button class="wb primary" data-act="modal" data-id="port" data-f="addport" ${S.ports.length >= 32 ? 'disabled' : ''}>${icon('plus')}${L('添加端口', 'Add port')}</button></div></div>
        <div class="box stack"><div class="port-row" data-port="${main.id}">${icon('port')}<div class="grow"><b>${esc(tx(main.name))}</b> <span class="badge ${main.on ? 'ok' : ''}">${main.on ? L('运行中', 'Running') : L('已停止', 'Stopped')}</span><div class="sub">${main.addr}　${L('跟随规则', 'Follows rules')}</div></div>
            <span class="acts">${ibtn(main.on ? 'stop' : 'play', main.on ? L('停止', 'Stop') : L('启动', 'Start'), `data-act="port" data-id="${main.id}" data-f="q${main.id}"`, main.on ? 'on' : '')}${ibtn('link', L('复制地址', 'Copy address'), `data-act="copy" data-id="${main.addr}" data-f="y${main.id}"`)}</span></div>
          <div class="local-port"><b>${L('本地代理端口', 'Local proxy port')}</b> <span class="badge ${main.on ? 'ok' : ''}">${main.on ? L('运行中', 'Running') : L('已停止', 'Stopped')}</span> <span class="muted">${L('支持应用手动配置 HTTP CONNECT / SOCKS5，也可下方一键应用到系统代理。', 'Point programs at it with HTTP CONNECT or SOCKS5, or set it as the system proxy below.')}</span>
            <div class="row-tools"><input class="winput" value="${main.addr}" readonly aria-label="${L('监听地址', 'Listen address')}"><button class="wb" data-act="port-test" data-f="pt">${icon('globe')}${L('测试', 'Test')}</button></div>
            <div class="auto"><span>${S.portTest ? L('经本机端口出去的 IP：', 'Exit address through this port: ') + '203.0.113.7' : L('点「测试」获取经本机端口出去的 IP', 'Press Test to see the exit address through this port')}</span><span class="row-tools">${L('打开软件时自动启动', 'Start with the app')} ${sw(S.opts.portAuto, L('打开软件时自动启动', 'Start with the app'), 'data-act="opt" data-id="portAuto" data-f="oportAuto"')}</span></div></div>
          ${S.ports.slice(1).map((p) => `<div class="port-row" data-port="${p.id}"><span class="faint">⠿</span><input type="checkbox" class="check" aria-label="${L('选中', 'Select')} ${esc(tx(p.name))}" data-f="kp${p.id}"><div class="grow"><b>${esc(tx(p.name))}</b> <span class="badge ${p.on ? 'ok' : ''}">${p.on ? L('运行中', 'Running') : L('已保存但未运行', 'Saved, not running')}</span>
              <div class="sub">${p.addr}　${routeSel(p)}${p.auth ? `　${L('账号', 'User')} demo` : ''}</div><div class="sub">${traffic(p)}　${live(p)} ${L('个活动连接', 'active connections')}</div></div>
              <span class="acts">${ibtn(p.on ? 'stop' : 'play', p.on ? L('停止', 'Stop') : L('启动', 'Start'), `data-act="port" data-id="${p.id}" data-f="q${p.id}"`)}
              ${ibtn('lock', p.auth ? L('去掉密码', 'Remove password') : L('要求账号密码', 'Require a password'), `data-act="port-auth" data-id="${p.id}" data-f="au${p.id}"`, p.auth ? 'on' : '')}
              ${ibtn('link', L('复制地址', 'Copy address'), `data-act="copy" data-id="${p.addr}" data-f="y${p.id}"`)}
              ${ibtn('edit', A('ports.edit'), `data-act="edit-port" data-id="${p.id}" data-f="ed${p.id}"`)}${ibtn('trash', L('删除', 'Delete'), `data-act="del-port" data-id="${p.id}" data-f="z${p.id}"`)}</span></div>`).join('')}
          <div class="sub">${L('停止系统接管不影响独立端口；固定目标不可用时直接失败，不回退直连。', 'Stopping system capture leaves these ports up. A fixed target that is down fails; it never falls back to direct.')}</div></div>
        <div class="box"><div class="between mid"><h5>${L('系统代理（直连本机端口 · 停止或退出自动还原）', 'System proxy (points at a local port, restored on stop or exit)')}</h5>
          ${select(`data-act="sysproxy" data-f="sp" aria-label="${L('系统代理', 'System proxy')}"`, S.sysProxy, [['', L('选择运行中的回环端口', 'Choose a running loopback port')], ...S.ports.filter((p) => p.on).map((p) => [p.addr, `${tx(p.name)} · ${p.addr}`])])}</div>
          <p class="sub">${S.sysProxy ? L('系统代理已指向 {addr}。停用该端口或退出时还原。', 'The system proxy points at {addr}; it is restored when that port stops or the app exits.', { addr: esc(S.sysProxy) }) : L('仅可选择正在运行的回环端口。停用该端口或退出应用时还原系统设置。', 'Only running loopback ports are listed. Stopping the port or quitting restores the system setting.')}</p></div>`;
    },

    engines() {
      const table = ENGINES.filter((e) => e.os.includes(S.os));
      const on = (e) => (e.id === 'mixed' ? S.mixed : e.id === 'wfpfw' ? S.wfp : S.main === e.id);
      const osName = { windows: 'Windows', linux: 'Linux', macos: 'macOS' }[S.os];
      return `<div class="box between mid"><div><h5>${L('运行环境与依赖检查', 'Environment and dependencies')}</h5><div class="row-tools" style="margin-top:4px">${seg('os', S.os, [['windows', 'Windows'], ['linux', 'Linux'], ['macos', 'macOS']])}<span class="badge ok">${L('管理员权限', 'Administrator')}</span></div></div>
          <div class="row-tools">${engineButton()}<button class="wb" data-act="na" data-id="${L('重新检测', 'Check again')}">${icon('activity')}${L('重新检测', 'Check again')}</button></div></div>
        <div class="grid-card"><div class="mode-head">${L('本系统可用的模式（能叠加的会一起运行）', 'Modes on this system (those that stack run together)')}</div>
        ${table.map((e, i) => `<div class="mode-row"><span class="step-pill${e.rec ? ' rec' : ''}">${i + 1}</span><span>${L(...e.name)}</span>${e.rec ? `<span class="badge ok">${L('推荐', 'Recommended')}</span>` : ''}${e.exp ? `<span class="badge warn">${L('实验', 'Experimental')}</span>` : `<span class="badge ok">${L('本机已就绪', 'Ready')}</span>`}<span class="grow"></span>
            ${sw(on(e), L(...e.name), `data-act="engine" data-id="${e.id}" data-f="n${e.id}"`)}</div>`).join('')}</div>
        <div class="box explain"><h5>${L('在 {os} 上该选哪个模式？', 'Which mode on {os}?', { os: osName })}</h5><div class="sub">${L('从上到下由浅到深，编号越大越靠近系统底层。以下模式都不会往其他应用里注入代码。', 'Listed from the lightest to the deepest. None of them injects code into other programs.')}</div>
          ${table.map((e, i) => `<div class="explain-step${e.rec ? ' rec' : ''}"><span class="step-pill${e.rec ? ' rec' : ''}">${i + 1}</span><div><div class="between"><b>${L(...e.name)}</b><span>${e.rec ? `<span class="badge ok">${L('推荐', 'Recommended')}</span> ` : ''}<span class="badge warn">${L(...e.need)}</span></span></div><p>${L(...e.desc)}</p><p class="use">${L(...e.use)}</p></div></div>`).join('')}</div>`;
    },

    protection() {
      const row = (label, help, control) => `<div class="opt"><div><span>${label}</span><span class="faint">${help}</span></div>${control}</div>`;
      const opt = (key, label, help) => row(label, help, sw(S.opts[key], label, `data-act="opt" data-id="${key}" data-f="o${key}"`));
      const flag = (key, label, help) => row(label, help, sw(S.policy[key], label, `data-act="flag" data-id="${key}" data-f="h${key}"`));
      const block = (label, value, items, key, help) => `<div class="opt-block"><div>${label} · ${value}</div>${seg(key, value, items)}${help ? `<div class="sub">${help}</div>` : ''}</div>`;
      const sel = (key, label, opts) => row(label, '', select(`data-act="policy" data-id="${key}" data-f="p${key}" aria-label="${label}"`, S.policy[key], opts));
      const counters = [[L('自身回环', 'Loops'), 0], [L('TCP 频次超限', 'TCP rate'), 0], [L('连接数达上限', 'Flow limit'), 0], [L('DNS 重复超限', 'DNS rate'), 0], [L('UDP 拦截', 'UDP blocked'), S.conns.filter((c) => c.out.reason === 'udp-blocked' || c.out.reason === 'quic-dropped').length], [L('DNS 格式错误', 'Bad DNS'), 0]];
      return `<div class="box between mid"><div><h5>${L('严格模式：开机即断网', 'Strict mode: offline from boot')}</h5><div class="sub">${S.os !== 'windows' ? L('目前只有 Windows 支持严格模式。', 'Only Windows has strict mode so far.') : S.opts.strictArmed ? L('开机起阻断一切未经分流的对外连接。再点一次确认打开。', 'Blocks every unrouted outbound connection from boot. Click again to confirm.') : L('没分流的流量一律出不去，重启后依然有效。默认关闭。', 'Nothing leaves unrouted, even after a reboot. Off by default.')}</div></div>
          ${sw(S.opts.strict, L('严格模式', 'Strict mode'), `data-act="opt" data-id="strict" data-f="ostrict"${S.os !== 'windows' ? ' disabled' : ''}`)}</div>
        <div class="box"><h5>${L('防护 · 本次运行拦截次数', 'Protection counters for this run')}</h5><div class="sub">${L('统计所有转发流量的引擎。', 'Counted across every engine that forwards traffic.')}</div><div class="row-tools" style="margin-top:8px">${counters.map(([k, v]) => `<span class="counter">${k}<b>${v}</b></span>`).join('')}</div></div>
        <div class="cols"><div class="box"><h5>${L('连接与 DNS 循环检测', 'Connection and DNS loop detection')}</h5><div class="sub">${L('即使关闭频次检测，仍会阻止连接回到自身监听端口或所选上游。', 'Even with rate checks off, connections back into the app or its upstream are refused.')}</div>
            ${opt('tcpRepeat', L('限制重复 TCP 连接', 'Limit repeated TCP connections'), L('只统计指向本机的连接，按主机和端口计数。', 'Counts only connections aimed at this computer, per host and port.'))}
            ${opt('dnsRepeat', L('限制重复 DNS 查询', 'Limit repeated DNS queries'), L('按域名、查询类型和类别计数。', 'Per name, type and class.'))}
            ${block(L('时间窗', 'Window'), S.opts.window, [[2, '2 s'], [5, '5 s'], [10, '10 s']], 'window')}
            ${block(L('上限', 'Limit'), S.opts.limit, [[20, '20'], [40, '40'], [80, '80']], 'limit')}
            ${opt('dnsOnlyA', L('代理 DNS 仅允许 A 和 AAAA 查询', 'Proxy DNS: A and AAAA only'), L('仅限制经上游代理的查询。', 'Only for queries sent through an upstream proxy.'))}
            ${flag('exempt', L('自动绕过本机代理内核', 'Bypass local proxy cores'), L('直连放行 Clash、v2rayN、Xray、sing-box 等，防止代理套娃回环。', 'Lets Clash, v2rayN, Xray, sing-box and friends through to avoid proxy loops.'))}
            ${flag('loop', L('连接与解析循环检测', 'Loop detection'), L('拒绝指回本程序的请求。', 'Rejects requests that point back at the app.'))}</div>
          <div class="box"><h5>${L('UDP 与连接策略', 'UDP and connection policy')}</h5><div class="sub">${L('默认按分流规则处理 UDP（直连和 SOCKS5 UDP 代理），仅排障时按需调整。', 'UDP follows the rules by default (direct or SOCKS5 UDP); change it only when troubleshooting.')}</div>
            ${sel('udp', L('UDP 默认方式', 'UDP default'), [['follow', L('跟随分流规则（推荐）', 'Follow rules (recommended)')], ['block', L('拦截全部 UDP', 'Block all UDP')]])}
            ${sel('quic', L('QUIC（UDP 443）策略', 'QUIC (UDP 443)'), [['follow', L('跟随规则（允许 QUIC）', 'Follow rules (allow QUIC)')], ['drop', L('丢弃 UDP 443', 'Drop UDP 443')]])}
            ${block(L('空闲超时（秒）', 'Idle timeout (s)'), S.opts.idle, [[60, '60'], [180, '180'], [300, '300']], 'idle')}
            ${flag('ipv6', L('阻止通过 IPv4 代理访问 IPv6 地址', 'No IPv6 targets behind an IPv4 proxy'), L('只检查明确指定的 IPv6 目标，不改变系统双栈设置。', 'Checks explicit IPv6 targets only; system dual stack is untouched.'))}
            <div class="opt-block"><div>${L('并发连接上限', 'Max concurrent flows')} · ${S.policy.max}</div>${seg('max', S.policy.max, [[2048, '2048'], [8192, '8192'], [32768, '32768']])}<div class="sub">${L('达到上限后新连接会被拒绝并计入上方次数。', 'Past the limit, new connections are refused and counted above.')}</div></div>
            ${opt('directDetail', L('记录直连明细', 'Keep direct details'), L('关闭后，新的直连仍计入总量，但不保留连接和应用明细。', 'When off, direct traffic is still totalled but not listed.'))}</div></div>
        <div class="box">${opt('fakeip', L('内置 DNS · FakeIP', 'Built-in DNS · FakeIP'), L('给域名分配占位地址（198.18.0.0/15），透明接管下域名规则更可靠。默认关闭，不会改系统 DNS。', 'Gives names placeholder addresses (198.18.0.0/15) so domain rules work under transparent capture. Off by default and never changes system DNS.'))}</div>`;
    },

    tools() {
      const tabs = [['ports', L('端口占用', 'Port usage')], ['wifi', L('无线网络', 'Wi-Fi')], ['ip', L('IP 信息', 'IP info')], ['dns', L('域名解析', 'DNS lookup')], ['check', L('端口检测', 'Port check')], ['scripts', L('自启动脚本', 'Startup scripts')]];
      let body;
      if (S.tool === 'ports') {
        const all = [['proxyfilter', '127.0.0.1:8765', 'TCP', 'LISTEN', 4120], ['proxyfilter', '127.0.0.1:8761', 'TCP', 'LISTEN', 4120], ['devtool', '127.0.0.1:5173', 'TCP', 'LISTEN', 9312], ['musicbox', '192.168.1.23:52114', 'TCP', 'ESTABLISHED', 7741], ['game', '0.0.0.0:27015', 'UDP', '—', 6650]];
        const q = (S.portQuery || '').trim().toLowerCase();
        const shown = all.filter((r) => !q || `${r[0]} ${r[1]} ${r[4]}`.toLowerCase().includes(q));
        body = `<div class="row-tools"><input class="winput tool-form" data-port-q data-f="pq" value="${esc(S.portQuery || '')}" placeholder="${L('端口号、进程名或 PID', 'Port, process or PID')}" aria-label="${L('查找端口', 'Find a port')}"></div>
          <table class="wt"><thead><tr><th>${L('进程', 'Process')}</th><th>PID</th><th>${L('本地地址', 'Local')}</th><th>${L('协议', 'Protocol')}</th><th>${L('状态', 'State')}</th></tr></thead><tbody>
          ${shown.map((r) => `<tr><td>${appIcon(r[0])}${r[0]}</td><td class="muted">${r[4]}</td><td>${r[1]}</td><td>${r[2]}</td><td class="muted">${r[3]}</td></tr>`).join('') || `<tr><td colspan="5" class="faint">${L('没有匹配的端口', 'No matching port')}</td></tr>`}</tbody></table>`;
      } else if (S.tool === 'wifi') {
        body = `<div class="between"><div><h5>Wi-Fi</h5><div class="sub">${L('自动重连本机已保存的网络，靠前的优先。', 'Reconnects saved networks; higher ones come first.')}</div></div>
          <span class="row-tools">${L('开启自动重连', 'Auto reconnect')} ${sw(S.opts.wifi, L('开启自动重连', 'Auto reconnect'), 'data-act="opt" data-id="wifi" data-f="owifi"')}</span></div>
          <div class="opt-block"><div>${L('检查间隔（秒）', 'Check every (s)')} · ${S.opts.poll}</div>${seg('poll', S.opts.poll, [[15, '15'], [30, '30'], [60, '60'], [120, '120']])}</div>
          ${S.wifiNets.map((n, i) => `<div class="opt"><div><span class="num-chip">${i + 1}</span> ${esc(n.id)}<span class="faint">${L('信号', 'Signal')} ${n.signal}%${i === 0 ? ` · ${L('已连接', 'Connected')}` : ''}</span></div><button class="wb dense" data-act="wifi-up" data-id="${n.id}" data-f="w${i}" ${i === 0 ? 'disabled' : ''} aria-label="${L('提高优先级', 'Raise priority')}">↑</button></div>`).join('')}`;
      } else if (S.tool === 'ip') {
        const rows = [[L('本机公网地址', 'Public address of this computer'), '203.0.113.7', L('直连', 'Direct')], ...Object.entries(net.nodes).map(([id, n]) => [`${tx(n.name)} · ${L('出口地址', 'exit address')}`, n.up ? `198.51.100.${(id.charCodeAt(0) * 7) % 250}` : L('连不上', 'Unreachable'), n.proto])];
        body = `<div class="between"><div><h5>${L('IP 信息', 'IP info')}</h5><div class="sub">${L('只在点击时查询。这里的地址是文档保留地址。', 'Queried only when you click. These are documentation addresses.')}</div></div><button class="wb primary" data-act="ip" data-f="ip">${L('检查', 'Check')}</button></div>
          <table class="wt"><tbody>${rows.map((r) => `<tr><td>${esc(r[0])}</td><td>${S.ipShown ? esc(r[1]) : '—'}</td><td class="muted">${esc(r[2])}</td></tr>`).join('')}</tbody></table>`;
      } else if (S.tool === 'scripts') {
        body = `<h5>${L('自启动脚本', 'Startup scripts')}</h5><div class="sub">${L('随系统启动时运行你保存的脚本，可设延迟，也可随时测试。', 'Runs your saved scripts at system start, with an optional delay; test any time.')}</div>
          ${S.scripts.map((s) => `<div class="opt"><div>${esc(tx(s.name))}<span class="faint">${L('延迟', 'Delay')} ${s.delay} s${s.result ? ` · ${L('测试通过，退出码 0', 'Test passed, exit code 0')}` : ''}</span></div><span class="row-tools"><button class="wb dense" data-act="script-test" data-id="${s.id}" data-f="st${s.id}">${L('测试运行', 'Test run')}</button>${sw(s.on, tx(s.name), `data-act="script" data-id="${s.id}" data-f="sc${s.id}"`)}</span></div>`).join('')}`;
      } else {
        const dns = S.tool === 'dns';
        body = `<div class="tool-form"><h5>${dns ? L('域名解析', 'DNS lookup') : L('端口检测', 'Port check')}</h5><p class="muted">${dns ? L('用系统 DNS 查询域名。这里给出的是模拟结果。', 'Resolves with the system DNS. Results here are simulated.') : L('从本机直接连一次 TCP 再关闭，不经过代理节点。这里是模拟结果。', 'Opens one direct TCP connection and closes it. Simulated here.')}</p>
          <form class="row-tools" data-form="tool"><input class="winput" style="flex:1" name="q" data-f="q" value="${esc(S.toolInput ?? (dns ? 'example.com' : 'example.com:443'))}" aria-label="${L('目标', 'Target')}"><button class="wb primary" data-f="go">${L('查询', 'Run')}</button></form>
          ${S.toolOut ? `<div class="result">${S.toolOut}</div>` : ''}</div>`;
      }
      return `<div class="row-tools">${seg('tool', S.tool, tabs, 'tool')}</div><div class="box">${body}</div>`;
    },

    settings() {
      const theme = window.PFSite?.theme() || 'system';
      const set = (ico, label, help, control, id) => `<div class="set-card${S.setFlash === id ? ' flash' : ''}">${icon(ico)}<div class="grow"><span>${label}</span><span class="sub">${help}</span></div>${control}</div>`;
      const opt = (key, ico, label, help) => set(ico, label, help, sw(S.opts[key], label, `data-act="opt" data-id="${key}" data-f="o${key}"`), key);
      const SECTIONS = [['look', 'sun', L('语言与外观', 'Language and look')], ['window', 'monitor', L('窗口与操作', 'Window and controls')], ['startup', 'play', L('启动与后台', 'Startup and background')], ['crypto', 'lock', L('配置加密', 'Encryption')], ['backup', 'file', L('备份与迁移', 'Backup and migration')], ['diag', 'shield', L('诊断', 'Diagnostics')], ['log', 'list', L('实时内存日志', 'Live log')], ['about', 'github', L('关于', 'About')]];
      const blocks = {
        look: () =>
          set('globe', L('语言', 'Language'), L('应用内置 14 种语言。', 'The app ships 14 languages.'), select(`data-act="lang-pick" data-f="lg" aria-label="${L('语言', 'Language')}"`, I18N.lang(), I18N.LANGS)) +
          set('sun', L('主题', 'Theme'), L('“跟随系统”会随系统的浅色或深色模式自动切换。', 'Follow system switches with the system light or dark mode.'), seg('theme', theme, [['system', L('跟随系统', 'System')], ['light', L('浅色主题', 'Light')], ['dark', L('深色主题', 'Dark')]])) +
          set('list', L('界面缩放', 'Interface scale'), L('按显示器尺寸调整界面文字与控件显示比例。', 'Scales text and controls to suit the screen.'), seg('scale', S.opts.scale, [[85, '85%'], [100, '100%'], [115, '115%'], [125, '125%']])) +
          opt('anim', 'activity', L('页面与控件动画', 'Page and control animations'), L('切换页面和导航指示条时播放过渡动画。', 'Animates page and navigation changes.')) +
          opt('frame', 'max', L('使用系统窗口外框', 'Use the system window frame'), L('打开后由窗口管理器绘制标题栏；重启后生效。', 'Lets the window manager draw the title bar; applies after restart.')),
        window: () =>
          set('gauge', L('导航栏位置', 'Navigation'), L('侧边带分组和流量小图，顶部是一排标签。', 'The sidebar has groups and a traffic sparkline; the top is a row of tabs.'), seg('nav', S.nav, [['side', L('侧边', 'Side')], ['top', L('顶部', 'Top')]])) +
          set('activity', L('数据刷新', 'Refresh rate'), L('界面多久更新一次，不影响分流。', 'How often the interface updates; routing is not affected.'), seg('refresh', S.opts.refresh, [[1, L('1 秒', '1 s')], [2, L('2 秒', '2 s')], [5, L('5 秒', '5 s')]])) +
          opt('holdSort', 'pin', L('指针停在表格上时暂停排序', 'Hold sorting under the pointer'), L('行位置不变，读数照常刷新。', 'Rows stay put while readings keep updating.')) +
          set('layers', L('概况带', 'Summary strip'), L('连接记录上方的速度、连接数和代理占比。', 'Speeds and connection counts above the list.'), seg('band', S.opts.band, [['auto', L('自动', 'Auto')], ['on', L('始终显示', 'Always')], ['off', L('隐藏', 'Hidden')]])),
        startup: () =>
          opt('autostart', 'play', L('开机自动启动', 'Start at login'), L('登录桌面后自动以最小化方式启动。', 'Starts minimised after you sign in.')) +
          opt('memory', 'min', L('后台时释放内存', 'Free memory in background'), L('缩到托盘时释放界面占用的内存。', 'Releases the interface memory when hidden to the tray.')) +
          opt('toTray', 'x', L('关闭按钮收进托盘', 'Close button hides to tray'), L('分流继续运行，点托盘图标叫回来。', 'Routing keeps running; click the tray icon to return.')),
        crypto: () => opt('encrypt', 'lock', L('配置静态加密', 'Encrypt the configuration'), L('节点密码所在的配置文件用口令加密保存（Argon2id + XChaCha20-Poly1305）。', 'Stores the file holding node passwords encrypted with a passphrase (Argon2id + XChaCha20-Poly1305).')),
        backup: () =>
          set('file', L('导出规则', 'Export rules'), L('TOML、JSON 或 Clash YAML。', 'TOML, JSON or Clash YAML.'), `<button class="wb" data-act="modal" data-id="export" data-f="sexp">${L('导出', 'Export')}</button>`) +
          set('download', L('导入配置', 'Import'), L('支持 Proxifier PPX、Clash YAML、TOML 和 JSON。', 'Reads Proxifier PPX, Clash YAML, TOML and JSON.'), na(L('导入', 'Import'))),
        diag: () => set('shield', L('诊断日志', 'Diagnostic log'), L('不会记录凭据、路径、流量内容。单文件最多 1 MiB。', 'No credentials, paths or traffic content. Up to 1 MiB per file.'), na(L('清除诊断日志', 'Clear logs'))),
        log: () => `<div class="grid-card"><pre class="log">${esc(S.log.slice(-6).join('\n') || L('还没有日志', 'No entries yet'))}</pre></div>`,
        about: () => set('github', 'ProxyFilterGUI 0.01', L('Rust 原生 · MIT 开源', 'Native Rust · MIT licensed'), `<a class="wb" href="https://github.com/cniu6/proxyfilter-gui" target="_blank" rel="noopener">GitHub</a>`),
      };
      const q = S.setQuery.trim().toLowerCase();
      const content = SECTIONS.map(([id, , label]) => {
        const html = blocks[id]();
        if (q && !html.toLowerCase().includes(q) && !label.toLowerCase().includes(q)) return '';
        return `<h5 data-sec="${id}">${label}</h5>${html}`;
      }).join('');
      return `<div class="settings"><nav><h5>${L('设置', 'Settings')}</h5><input class="winput" data-set-q data-f="sq" value="${esc(S.setQuery)}" placeholder="${L('搜索设置', 'Search settings')}" aria-label="${L('搜索设置', 'Search settings')}" style="margin-bottom:8px">
          ${SECTIONS.map(([id, ico, label]) => `<button type="button" class="navi" data-act="sec" data-id="${id}" data-f="sec${id}" ${S.section === id ? 'aria-current="page"' : ''}>${icon(ico)}<span>${label}</span></button>`).join('')}</nav>
        <section>${content || `<p class="faint">${L('没有匹配的设置', 'No matching setting')}</p>`}</section></div>`;
    },
  };

  const ENGINES = [
    { id: 'mixed', os: ['windows', 'linux', 'macos'], name: ['本地代理端口', 'Local proxy port'], desc: ['只接主动连它的程序，HTTP CONNECT 和 SOCKS5 都行。停止时不改任何系统设置。', 'Serves programs that point at it, HTTP CONNECT or SOCKS5. Changes nothing on the system.'], use: ['适合能自己填代理的程序。无需提权。', 'For programs that can be given a proxy. No elevation.'], need: ['无需提权', 'No elevation'] },
    { id: 'directnic', os: ['windows', 'linux', 'macos'], name: ['指定网卡出站', 'Direct NIC'], desc: ['按 IP 网段指定的网卡规则直接写入临时系统路由，停止或退出时自动清理。', 'Writes temporary routes for adapter rules by IP range and removes them on stop or exit.'], use: ['适合有多条网络（有线、Wi-Fi、热点）的场景。', 'For computers with several networks: wired, Wi-Fi, hotspot.'], need: ['需管理员', 'Admin'] },
    { id: 'tun', rec: true, os: ['windows', 'linux', 'macos'], name: ['TUN 虚拟网卡', 'TUN adapter'], desc: ['创建虚拟网卡并把默认路由指向它，所有应用的 TCP 和 UDP 都经过分流，应用里不用设置。', 'Creates a virtual adapter and routes through it, so every program’s TCP and UDP is split with nothing to configure.'], use: ['大多数人选它。Windows 需要 wintun.dll。', 'The usual choice. Windows needs wintun.dll.'], need: ['需管理员', 'Admin'] },
    { id: 'windivert', os: ['windows'], name: ['WinDivert 拦截', 'WinDivert'], desc: ['用户态改包，不建虚拟网卡。', 'Rewrites packets in user space, no virtual adapter.'], use: ['不想建虚拟网卡时用。需要 WinDivert 驱动。', 'When you do not want a virtual adapter. Needs the WinDivert driver.'], need: ['需管理员', 'Admin'] },
    { id: 'nft', os: ['linux'], name: ['nftables 按程序重定向', 'nftables redirect'], desc: ['用系统防火墙把连接交给本程序，规则只在自己的表里，停止时整张表删除。', 'Hands connections over with the system firewall; its own table is removed on stop.'], use: ['按程序分流又不想建虚拟网卡时用。TCP 和 UDP 都管。', 'Per-program routing without a virtual adapter. TCP and UDP.'], need: ['需 root', 'root'] },
    { id: 'ebpf', os: ['linux'], name: ['eBPF 连接重定向', 'eBPF redirect'], desc: ['在 cgroup 连接钩子上改写目标地址，退出时内核自动卸下。', 'Rewrites destinations at cgroup connect hooks; the kernel detaches it on exit.'], use: ['需要 cgroup v2 和内核 5.14+。', 'Needs cgroup v2 and kernel 5.14+.'], need: ['需 root', 'root'] },
    { id: 'pf', exp: true, os: ['macos'], name: ['pf 重定向', 'pf redirect'], desc: ['系统自带包过滤，仅 TCP。', 'The built-in packet filter, TCP only.'], use: ['实验功能，还没在真机上跑过。', 'Experimental, not yet run on real hardware.'], need: ['需 root', 'root'] },
    { id: 'ne', exp: true, os: ['macos'], name: ['Network Extension', 'Network Extension'], desc: ['系统扩展按程序接管 TCP 和 UDP。', 'A system extension captures per program.'], use: ['需要自己用 Apple 开发者账号签名打包。', 'You sign and package it with your own Apple developer account.'], need: ['自己签名', 'Own signing'] },
    { id: 'wfpfw', os: ['windows'], name: ['Windows 防火墙规则', 'Windows firewall rules'], desc: ['只能拦截或放行，不能转发，可叠加。', 'Blocks or allows only, cannot forward. Stacks.'], use: ['只需要拦某些程序时用。', 'When you only need to block some programs.'], need: ['需管理员', 'Admin'] },
    { id: 'wfp', exp: true, os: ['windows'], name: ['WFP 内核重定向', 'WFP kernel redirect'], desc: ['按程序重定向 TCP，项目不附带驱动。', 'Per-program TCP redirect; the driver is not shipped.'], use: ['需要微软签名的驱动。', 'Needs a Microsoft-signed driver.'], need: ['签名驱动', 'Signed driver'] },
  ];
  const engineName = () => {
    const e = ENGINES.find((x) => x.id === S.main);
    return e ? L(...e.name) : S.mixed ? 'Mixed' : L('无', 'none');
  };

  const TEMPLATES = [
    { name: ['代理核心防环直连', 'Proxy cores go direct'], rule: { procs: 'mihomo; xray; sing-box', hosts: '', ports: '', proto: 'any', action: 'direct' } },
    { name: ['本机与局域网直连', 'This computer and LAN direct'], rule: { procs: '', hosts: 'localhost; 127.0.0.0/8; ::1; 10.0.0.0/8; 172.16.0.0/12; 192.168.0.0/16', ports: '', proto: 'any', action: 'direct' } },
    { name: ['阻断 QUIC · UDP 443', 'Block QUIC · UDP 443'], rule: { procs: '', hosts: '', ports: '443', proto: 'udp', action: 'block' } },
    { name: ['DNS 直连 · 端口 53', 'DNS direct · port 53'], rule: { procs: '', hosts: '', ports: '53', proto: 'any', action: 'direct' } },
  ];

  // 导出预览只为演示格式，字段名做了简化。
  function exportText() {
    const data = rules.map((r, i) => ({ name: tx(r.name), enabled: r.enabled, priority: (rules.length - i) * 10, processes: E.list(r.procs), hosts: E.list(r.hosts), ports: E.list(r.ports), protocol: r.proto, action: r.action, ...(r.udp ? { udp_action: r.udp } : {}) }));
    if (S.format === 'json') return JSON.stringify({ rules: data, default_action: S.def.action }, null, 2);
    if (S.format === 'clash') {
      const to = (a) => (a === 'direct' ? 'DIRECT' : a === 'block' ? 'REJECT' : tx(net.nodes[a.split(':')[1]]?.name) || 'PROXY');
      return `rules:\n${rules.filter((r) => r.enabled).flatMap((r) => [...E.list(r.procs).map((p) => `  - PROCESS-NAME,${p},${to(r.action)}`), ...E.list(r.hosts).map((h) => `  - ${h.includes('/') ? 'IP-CIDR' : 'DOMAIN-SUFFIX'},${h.replace(/^\*?\./, '')},${to(r.action)}`)]).join('\n')}\n  - MATCH,${to(S.def.action)}`;
    }
    const q = (v) => (Array.isArray(v) ? `[${v.map((x) => JSON.stringify(x)).join(', ')}]` : typeof v === 'string' ? JSON.stringify(v) : String(v));
    return `default_action = ${q(S.def.action)}\n\n${data.map((r) => `[[rules]]\n${Object.entries(r).map(([k, v]) => `${k} = ${q(v)}`).join('\n')}`).join('\n\n')}`;
  }

  /* ───────── 弹窗 ───────── */

  function modal() {
    if (!S.modal) return '';
    if (ctx.modals[S.modal.kind]) return ctx.modals[S.modal.kind]();
    const field = (name, label, value, hint) => `<label>${label}<input class="winput" name="${name}" value="${esc(value || '')}" placeholder="${esc(hint || '')}" data-f="m-${name}"></label>`;
    const pickSel = (name, label, current, items) => `<label>${label}${select(`name="${name}" data-f="m-${name}"`, current, items)}</label>`;
    const protoSel = (value) => pickSel('proto', L('协议', 'Protocol'), value, [['any', L('任意', 'Any')], ['tcp', 'TCP'], ['udp', 'UDP']]);
    const actionsRow = (submit) => `<div class="actions"><button type="button" class="wb" data-act="close" data-f="m-close">${L('关闭', 'Close')}</button>${submit ? `<button class="wb primary" data-f="m-ok">${submit}</button>` : ''}</div>`;
    let html;
    let wide = false;
    const kind = S.modal.kind;
    if (kind === 'export') {
      wide = true;
      const lost = S.format === 'clash' && (rules.some((r) => /^(nic|group|chain)/.test(r.action) || r.udp) || /^(nic|group|chain)/.test(S.def.action));
      html = `<h5>${L('导出规则', 'Export rules')}</h5>${seg('format', S.format, [['toml', 'TOML'], ['json', 'JSON'], ['clash', 'Clash YAML']])}
        ${lost ? `<p class="faint">${L('Clash YAML 表达不了代理组、网卡和 UDP 单独动作，应用会拒绝导出。改用 TOML 或 JSON。', 'Clash YAML cannot express groups, adapters or a separate UDP action, so the app refuses to export. Use TOML or JSON.')}</p>` : `<pre class="log" data-export>${esc(exportText())}</pre>`}
        <div class="actions"><button type="button" class="wb" data-act="close" data-f="m-close">${L('关闭', 'Close')}</button>${lost ? '' : `<button type="button" class="wb primary" data-act="copy-export" data-f="m-copy">${L('复制', 'Copy')}</button>`}</div>`;
    } else if (kind === 'pick') {
      html = `<h5>${L('选择程序', 'Pick a program')}</h5><p class="sub">${L('正在运行的程序，点一个按它建规则。', 'Running programs; click one to make a rule for it.')}</p>
        ${[...new Set(flows.map((f) => f.proc))].map((p) => `<button type="button" class="pick" data-act="pick-proc" data-id="${p}" data-f="pp${p}">${appIcon(p)}${esc(p)}</button>`).join('')}${actionsRow('')}`;
    } else if (kind === 'url') {
      html = `<h5>${L('测速地址', 'Test URL')}</h5>${field('url', L('经节点访问的地址，留空只测 TCP', 'Address fetched through each node; empty tests TCP only'), S.testUrl)}${actionsRow(L('保存', 'Save'))}`;
    } else if (kind === 'test') {
      const v = S.modal.values || { proc: 'browser', host: '192.168.1.1', port: '80', proto: 'tcp' };
      html = `<h5>${L('规则试算', 'Test a rule')}</h5>${field('proc', L('应用程序', 'Process'), v.proc)}${field('host', L('域名或 IP', 'Domain or IP'), v.host)}${field('port', L('端口', 'Port'), v.port)}${protoSel(v.proto)}
        ${S.modal.result ? `<div class="result">${S.modal.result}</div>` : ''}${actionsRow(L('试算', 'Run'))}`;
    }
    return `<div class="modal" data-backdrop><form${wide ? ' class="wide"' : ''} data-form="${kind}" role="dialog" aria-modal="true">${html}</form></div>`;
  }

  /* ───────── 外框与渲染 ───────── */

  root.innerHTML = `
    <div class="desktop" data-desktop>
      <div class="desk" data-desk>
        <div class="wallpaper" aria-hidden="true"><i class="petal p1"></i><i class="petal p2"></i><i class="petal p3"></i><i class="petal p4"></i></div>
        <div class="screen" data-screen><div class="win" data-win>
          <div class="tbar"><div class="app"><img src="assets/logo.png" alt=""><span>ProxyFilterGUI</span></div><label class="tsearch">${icon('search')}<input data-search><kbd>Ctrl+F</kbd></label>
            <div class="wbtns"><button class="pin" data-act="pin" aria-pressed="false">${icon('pin')}</button><button data-act="minimize">${icon('min')}</button><button class="max" data-act="full">${icon('max')}</button><button class="close" data-act="minimize">${icon('x')}</button></div></div>
          <div class="wbody" data-body><nav class="side" data-side></nav><div class="wmain"><div class="pbar" data-pbar></div><div class="pane" data-pane></div></div></div>
          <div class="sbar" data-sbar></div>
          <div data-modal></div><div data-toast></div>
        </div></div>
        <div class="taskbar">
          <span class="hint" data-hint></span>
          <span class="tb-apps" aria-hidden="true"><span class="tb"><i class="tb-start"></i></span><span class="tb is-running"><i class="tb-folder"></i></span><span class="tb"><i class="tb-browser"></i></span><span class="tb"><i class="tb-terminal"></i></span><span class="tb is-running is-front"><img src="assets/logo.png" alt=""></span></span>
          <span class="tb-tray"><button class="tb-small tray" data-act="tray"><img src="assets/logo.png" alt=""><i></i></button><span class="tb-clock" data-clock></span></span>
          <div data-traymenu></div>
        </div>
      </div>
    </div>
    <div class="tour-bar"><div class="tour-chip" data-chip><i class="tour-dot"></i><span class="tour-text" data-tour-label></span><button type="button" data-act="tour"></button></div><div class="tour-chapters" data-chapters></div><button type="button" class="tour-full" data-act="full" data-fullbtn></button></div>`;

  const $ = (s) => root.querySelector(s);
  const el = { desktop: $('[data-desktop]'), desk: $('[data-desk]'), screen: $('[data-screen]'), win: $('[data-win]'), body: $('[data-body]'), side: $('[data-side]'), pbar: $('[data-pbar]'), pane: $('[data-pane]'), sbar: $('[data-sbar]'), modal: $('[data-modal]'), toast: $('[data-toast]'), search: $('[data-search]'), menu: $('[data-traymenu]') };

  // 宽屏画一张 1600×960 的桌面，窗口按实拍尺寸 1360×860 放在中间，整体缩放；太窄时只留窗口并自适应。
  function fit() {
    const room = el.desktop.clientWidth;
    if (!room) return;
    const full = root.classList.contains('full');
    const narrow = room < 820;
    root.classList.toggle('narrow', narrow);
    if (narrow) {
      el.desk.style.transform = '';
      el.desktop.style.height = '';
      return;
    }
    let k = room / 1600;
    if (full) k = Math.min(k, (window.innerHeight - 90) / 960);
    el.desk.style.transform = `translateX(${Math.max(0, (room - 1600 * k) / 2)}px) scale(${k})`;
    el.desktop.style.height = `${960 * k}px`;
  }
  if (window.ResizeObserver) new ResizeObserver(fit).observe(el.desktop);
  window.addEventListener('resize', fit);

  const SEARCHABLE = {
    connections: ['程序、目标、端口、规则，用 | 分隔多个', 'Process, target, port, rule. Split with |'],
    rules: ['规则名、程序、域名、节点', 'Rule, process, domain, node'],
    proxies: ['节点、代理组、代理链、地址', 'Node, group, chain, address'],
  };
  const MEMORY = () => (248 + Math.sin(S.opened / 7) * 12 + activeConns().length * 0.4).toFixed(1);

  function renderChrome() {
    const nav = (id, ico) => `<button class="navi" data-act="go" data-id="${id}" data-f="nav${id}" ${S.page === id ? 'aria-current="page"' : ''} title="${pageTitle(id)}">${icon(ico)}<span>${pageTitle(id)}</span></button>`;
    const top = S.nav === 'top';
    el.body.classList.toggle('tabs', top);
    el.side.hidden = top;
    const last = S.hist[S.hist.length - 1] || { down: 0, up: 0 };
    const theme = window.PFSite?.theme() || 'system';
    const side = (cls, mark, value) => {
      const [v, u] = value.split(' ');
      return `<div class="side-rate ${cls}"><span>${mark}</span><b>${v}</b><small>${u}</small></div>`;
    };
    el.side.innerHTML = [L('监控', 'Monitor'), L('分流', 'Routing'), L('系统', 'System')].map((g, i) => `<h4>${g}</h4>${PAGES.filter((p) => p[4] === i).map((p) => nav(p[0], p[1])).join('')}`).join('') +
      `<div class="side-foot"><svg class="spark" viewBox="0 0 150 40" preserveAspectRatio="none" aria-hidden="true">${area(S.hist.map((h) => h.down), 150, 40, 'var(--w-down)')}${area(S.hist.map((h) => h.up), 150, 40, 'var(--w-out)', Math.max(...S.hist.map((h) => h.down), 1) * 1.15)}</svg>
        ${side('up', '↑', rate(last.up))}${side('down', '↓', rate(last.down))}${side('', icon('globe'), bytes(S.total.down + S.total.up))}
        <div class="side-btm"><div class="themes">${[['system', 'monitor'], ['light', 'sun'], ['dark', 'moon']].map(([v, i]) => `<button data-act="theme" data-id="${v}" data-f="th${v}" aria-pressed="${theme === v}" aria-label="${v}">${icon(i)}</button>`).join('')}</div>
        <button class="gearb" data-act="go" data-id="settings" data-f="navsettings" ${S.page === 'settings' ? 'aria-current="page"' : ''} title="${pageTitle('settings')}" aria-label="${pageTitle('settings')}">${icon('gear')}</button></div></div>`;

    const tools = [];
    if (S.page === 'connections') tools.push(`<div class="wseg">${[['list', 'list', L('列表', 'List')], ['apps', 'layers', L('按程序', 'By app')], ['log', 'file', L('文本日志', 'Log')]].map(([v, i, t]) => `<button data-act="view" data-id="${v}" data-f="v${v}" aria-pressed="${S.view === v}" title="${t}" aria-label="${t}">${icon(i)}</button>`).join('')}</div><button class="wb sq" data-act="export" data-f="export" title="${L('导出 CSV', 'Export CSV')}" aria-label="${L('导出 CSV', 'Export CSV')}">${icon('download')}</button>`);
    if (S.page === 'overview' || S.page === 'connections') tools.push(`<button class="wb sq" data-act="pause" data-f="pause" aria-pressed="${S.paused}" title="${L('暂停刷新（分流照常）', 'Pause refresh (routing continues)')}" aria-label="${L('暂停刷新', 'Pause refresh')}">${icon(S.paused ? 'play' : 'pause')}</button>`);
    tools.push(`<button class="wb sq" data-act="modal" data-id="pick" data-f="locate" title="${L('选择程序建规则', 'Pick a program')}" aria-label="${L('选择程序建规则', 'Pick a program')}">${icon('search')}</button>`);
    el.pbar.innerHTML = `${top ? `<div class="ptabs">${PAGES.map((p) => `<button data-act="go" data-id="${p[0]}" data-f="nav${p[0]}" ${S.page === p[0] ? 'aria-current="page"' : ''} title="${pageTitle(p[0])}">${icon(p[1])}<span>${pageTitle(p[0])}</span></button>`).join('')}</div>` : `<h3>${pageTitle(S.page)}</h3>`}<div class="ptools">${tools.join('')}</div>`;

    const main = S.ports[0];
    const ports = S.ports.filter((p) => p.on).length;
    el.sbar.innerHTML = `<span class="cap opt-hide">v0.01</span><button class="cap" data-act="go" data-id="engines" data-f="sb"><span class="dot ${S.running ? 'on' : ''}"></span><b>${esc(engineName())}</b> ${S.running ? L('运行中', 'running') : L('已停止', 'stopped')}${S.running ? ` <span class="opt-hide">${L('运行端口', 'ports')} · ${ports}</span>` : ''}${main.on && S.running ? ` <span class="opt-hide">${main.addr}</span>` : ''}</button>
      <span>${L('活跃', 'Active')} <b>${activeConns().length}</b></span><span class="opt-hide">${L('内存', 'Memory')} <b>${MEMORY()} MiB</b></span><span class="opt-hide">${L('匹配', 'Match')} <b>${(last.eval || 0).toFixed(2)} µs</b></span><span class="opt-hide">${L('累计', 'Total')} <b>${bytes(S.total.down + S.total.up)}</b></span>
      <span class="end opt-hide"><span>${I18N.LANGS.find((l) => l[0] === I18N.lang())[1]}</span><button class="cap" data-act="pause" data-f="sbpause"><span class="dot ${S.paused ? '' : 'on'}"></span>${S.paused ? L('已暂停', 'Paused') : L('每 {n} 秒刷新', 'Every {n} s', { n: S.opts.refresh })} ${icon(S.paused ? 'play' : 'pause')}</button></span>`;

    $('[data-hint]').textContent = S.hidden ? L('窗口已收进托盘，点右边图标叫回来。分流照常运行。', 'Hidden to the tray. Click the icon to bring it back; routing keeps running.') : '';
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
    $('[data-tour-label]').textContent = tour.on ? L('正在自动演示', 'Playing the tour') : L('模拟数据', 'Simulated data');
    $('[data-chip] button').textContent = tour.on ? L('暂停', 'Pause') : L('播放演示', 'Play tour');
    $('[data-chip]').classList.toggle('is-playing', tour.on);
    $('[data-fullbtn]').textContent = root.classList.contains('full') ? L('退出全屏 (Esc)', 'Exit (Esc)') : L('全屏预览', 'Full screen');
  }

  let pressing = false;
  let drag = null;

  function render() {
    const active = document.activeElement;
    const key = root.contains(active) ? active.dataset.f : null;
    const caret = key && active.tagName === 'INPUT' && active.type !== 'checkbox' ? active.selectionStart : null;
    const top = el.pane.scrollTop;
    ctx.before.forEach((f) => f());
    renderChrome();
    el.pane.innerHTML = VIEW[S.page]();
    el.modal.innerHTML = modal();
    ctx.after.forEach((f) => f());
    el.pane.scrollTop = top;
    if (key) {
      const again = root.querySelector(`[data-f="${key.replace(/["\\]/g, '\\$&')}"]`);
      again?.focus({ preventScroll: true });
      if (again && caret != null) again.setSelectionRange?.(caret, caret);
    }
  }

  let toastTimer = 0;
  function toast(text) {
    el.toast.innerHTML = `<div class="toast" role="status">${esc(text)}</div>`;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (el.toast.innerHTML = ''), 2600);
  }

  // 定时刷新让开正在进行的操作：按住指针、打开下拉、弹窗里输入、拖动排序。
  function busy() {
    const a = document.activeElement;
    return pressing || drag || S.modal || ctx.busy.some((f) => f()) || (root.contains(a) && (a.tagName === 'SELECT' || (a.tagName === 'INPUT' && a !== el.search && a.type !== 'checkbox')));
  }

  function go(page) {
    S.page = page;
    S.search = '';
    el.search.value = '';
    S.hidden = false;
    S.confirmDel = null;
    S.modal = null;
    S.checked.clear();
    S.checkedRules.clear();
    ctx.leave.forEach((f) => f());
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
    requestAnimationFrame(fit);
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
    na: (label) => toast(L('网页演示里做不了「{what}」，应用里可以。', '“{what}” needs the app; the web demo cannot do it.', { what: label })),
    check: (id) => (S.checked.has(+id) ? S.checked.delete(+id) : S.checked.add(+id)),
    'close-conns': () => {
      for (const c of S.conns) if (S.checked.has(c.id) && c.state === 'active') Object.assign(c, { state: 'closed', dr: 0, ur: 0 });
      S.checked.clear();
    },
    'rule-from': () => {
      const c = S.conns.find((x) => S.checked.has(x.id));
      if (!c) return;
      S.checked.clear();
      S.modal = { kind: 'add', preset: { name: `${c.flow.proc} → ${c.flow.host}`, procs: c.flow.proc, hosts: c.flow.host, ports: '', proto: 'any', action: 'proxy:hk' } };
    },
    'check-rule': (id) => (S.checkedRules.has(id) ? S.checkedRules.delete(id) : S.checkedRules.add(id)),
    'check-all': () => {
      if (S.checkedRules.size) S.checkedRules.clear();
      else el.pane.querySelectorAll('[data-rules] tr[data-row]').forEach((r) => S.checkedRules.add(r.dataset.row));
    },
    bulk: (what) => {
      if (what === 'del') {
        if (S.confirmDel !== 'bulk') {
          S.confirmDel = 'bulk';
          return;
        }
        for (let i = rules.length - 1; i >= 0; i--) if (S.checkedRules.has(rules[i].id)) rules.splice(i, 1);
        S.confirmDel = null;
      } else rules.forEach((r) => S.checkedRules.has(r.id) && (r.enabled = what === 'on'));
      S.checkedRules.clear();
      reconnect();
    },
    'proto-filter': (id) => (S.protoFilter = id),
    'proxy-tab': (id) => (S.proxyTab = id),
    'pick-proc': (id) => (S.modal = { kind: 'add', preset: { name: id, procs: id, hosts: '', ports: '', proto: 'any', action: 'proxy:hk' } }),
    ping: (id) => {
      net.nodes[id].ms = null;
      setTimeout(() => {
        const n = net.nodes[id];
        if (!n) return;
        n.ms = n.up ? Math.round(30 + Math.random() * 140) : null;
        if (S.page === 'proxies' && !busy()) render();
      }, 500);
    },
    exit: (id) => (S.exit[id] = net.nodes[id].up ? `198.51.100.${(id.charCodeAt(0) * 7) % 250}` : L('查询失败', 'Failed')),
    'port-auth': (id) => {
      const p = S.ports.find((x) => x.id === id);
      p.auth = !p.auth;
    },
    'port-test': () => (S.portTest = true),
    sec: (id) => {
      S.section = id;
      S.setQuery = '';
      requestAnimationFrame(() => {
        const head = el.pane.querySelector(`[data-sec="${id}"]`);
        if (head) el.pane.scrollTop += (head.getBoundingClientRect().top - el.pane.getBoundingClientRect().top) / (el.pane.getBoundingClientRect().height / el.pane.offsetHeight || 1);
      });
    },
    window: (id) => (S.opts.window = +id),
    limit: (id) => (S.opts.limit = +id),
    idle: (id) => (S.opts.idle = +id),
    poll: (id) => (S.opts.poll = +id),
    refresh: (id) => (S.opts.refresh = +id),
    band: (id) => (S.opts.band = id),
    scale: (id) => {
      S.opts.scale = +id;
      el.win.style.fontSize = `${(13 * S.opts.scale) / 100}px`;
    },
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
    full: () => {
      setFull(!root.classList.contains('full'));
      fit();
    },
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
    opt: (id) => {
      // 严格模式和应用里一样要确认两次。
      if (id === 'strict' && !S.opts.strict && !S.opts.strictArmed) {
        S.opts.strictArmed = true;
        return;
      }
      S.opts[id] = !S.opts[id];
      S.opts.strictArmed = false;
    },
    'del-node': (id) => {
      delete net.nodes[id];
      for (const r of rules) if (r.action === `proxy:${id}`) r.action = 'direct';
      for (const p of S.ports) if (p.route === `proxy:${id}`) p.route = 'rules';
      delete S.nodeBytes[id];
      reconnect();
    },
    'del-port': (id) => S.ports.splice(S.ports.findIndex((p) => p.id === id), 1),
    'wifi-up': (id) => {
      const i = S.wifiNets.findIndex((n) => n.id === id);
      if (i > 0) S.wifiNets.splice(i - 1, 0, S.wifiNets.splice(i, 1)[0]);
    },
    ip: () => (S.ipShown = true),
    script: (id) => {
      const s = S.scripts.find((x) => x.id === id);
      s.on = !s.on;
    },
    'script-test': (id) => (S.scripts.find((x) => x.id === id).result = true),
    format: (id) => (S.format = id),
    'copy-export': () => window.PFSite?.copy(exportText()),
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
    else if (name === 'mode') {
      const g = net.groups[id];
      if (t.value === 'manual') g.selected = E.pickMember(g, net) || g.members[0];
      g.mode = t.value;
    } else if (name === 'template') {
      const tpl = TEMPLATES[+t.value];
      if (!tpl) return;
      S.modal = { kind: 'add', preset: { name: L(...tpl.name), ...tpl.rule } };
      t.blur();
      render();
      return;
    }
    else if (name === 'route') S.ports.find((p) => p.id === id).route = t.value;
    else if (name === 'policy') S.policy[id] = t.value;
    else if (name === 'conn-proto' || name === 'conn-state' || name === 'out-filter' || name === 'sysproxy') {
      S[{ 'conn-proto': 'connProto', 'conn-state': 'connState', 'out-filter': 'outFilter', sysproxy: 'sysProxy' }[name]] = t.value;
      t.blur();
      render();
      return;
    } else if (name === 'lang-pick') {
      t.blur();
      window.PFSite?.setLang(t.value);
      return;
    } else if (name === 'engine-pick') {
      if (t.value === 'mixed') Object.assign(S, { main: null, mixed: true });
      else S.main = t.value;
      S.running = true;
    } else if (name === 'profile') {
      S.profile = t.value;
      rules.forEach((r) => (r.enabled = !PROFILE_OFF[S.profile].includes(r.id)));
    }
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
    if (ctx.submit[kind]) {
      ctx.submit[kind](v, form);
      render();
      return;
    }
    if (kind === 'test') {
      const rawPort = Math.trunc(+v.port);
      const port = rawPort >= 1 && rawPort <= 65535 ? rawPort : 443;
      const conn = { proc: v.proc.trim(), host: v.host.trim(), port, proto: v.proto === 'any' ? 'tcp' : v.proto };
      const { rule, index, action, out } = decide(conn);
      S.modal.values = v;
      S.modal.result = `${rule ? `${L('命中', 'Matches')} #${index + 1} <b>${esc(tx(rule.name))}</b>` : `<b>${L('默认规则', 'Default rule')}</b>`}<br>${L('动作', 'Action')}: ${esc(actionLabel(action))}${out.ok || out.reason === 'rule-block' ? '' : `<br>${reason(out.reason)}`}`;
      if (rule) S.flash = rule.id;
    } else if (kind === 'url') {
      S.testUrl = v.url.trim();
      S.modal = null;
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

  el.pane.addEventListener('input', (ev) => {
    const t = ev.target;
    if (t.matches('[data-set-q]')) S.setQuery = t.value;
    else if (t.matches('[data-port-q]')) S.portQuery = t.value;
    else return;
    render();
  });

  el.search.addEventListener('input', () => {
    S.search = el.search.value;
    render();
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
    else if (root.classList.contains('full')) {
      setFull(false);
      fit();
    }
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

  Object.assign(ctx, { root, el, S, rules, flows, net, act, VIEW, E, L, A, tx, esc, icon, appIcon, bytes, rate, seg, sw, actionLabel, actions, ruleName, reconnect, toast, go, move, tour, render });
  (window.PFDemoParts || []).forEach((part) => part(ctx));
  seed();
  render();
  fit();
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
    if (++S.tick % S.opts.refresh === 0 && !S.paused && !busy() && !document.hidden) {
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
