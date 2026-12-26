// 网页演示用的分流判定。语义对照 crates/proxyfilter-core/src/rules：
// 自上而下第一条启用且条件全部满足的规则胜出；字段之间是“且”，字段内多项是“或”；
// 指定节点、代理组、代理链或网卡失败时直接失败，绝不退回直连。
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.PFEngine = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  const list = (text) =>
    String(text || '')
      .split(/[;,\n]/)
      .map((s) => s.trim().toLowerCase())
      .filter(Boolean);

  const stripBrackets = (s) => String(s || '').trim().replace(/^\[([\da-f:.]+)\]$/i, '$1');

  function parseIpv4(s) {
    const p = stripBrackets(s).split('.');
    if (p.length !== 4 || !p.every((x) => /^\d{1,3}$/.test(x) && +x <= 255)) return null;
    return p.reduce((n, x) => n * 256 + +x, 0);
  }

  const isIpv4 = (s) => parseIpv4(s) !== null;

  function parseIpv6(raw) {
    let s = stripBrackets(raw).toLowerCase();
    if (!s.includes(':')) return null;
    const lastColon = s.lastIndexOf(':');
    if (s.slice(lastColon + 1).includes('.')) {
      const v4 = parseIpv4(s.slice(lastColon + 1));
      if (v4 == null) return null;
      s = `${s.slice(0, lastColon + 1)}${((v4 >>> 16) & 0xffff).toString(16)}:${(v4 & 0xffff).toString(16)}`;
    }
    const halves = s.split('::');
    if (halves.length > 2) return null;
    const head = halves[0] ? halves[0].split(':') : [];
    const tail = halves.length === 2 && halves[1] ? halves[1].split(':') : [];
    const ok = (g) => /^[0-9a-f]{1,4}$/.test(g);
    if (!head.every(ok) || !tail.every(ok)) return null;
    const missing = 8 - head.length - tail.length;
    if (halves.length === 2 ? missing < 1 : missing !== 0) return null;
    const groups = [...head, ...Array(missing).fill('0'), ...tail];
    return groups.reduce((acc, g) => (acc << 16n) | BigInt(parseInt(g, 16)), 0n);
  }

  const isIpv6 = (s) => parseIpv6(s) !== null;
  const isIpLiteral = (s) => isIpv4(s) || isIpv6(s);

  const wildcard = (pattern) =>
    new RegExp('^' + pattern.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.') + '$');

  function processMatches(patterns, proc) {
    const name = String(proc || '').toLowerCase().replace(/\\/g, '/');
    if (!name) return false;
    return patterns.some((p) => {
      const pattern = p.replace(/^"|"$/g, '').replace(/\\/g, '/');
      const target = pattern.includes('/') ? name : name.split('/').pop();
      return wildcard(pattern).test(target);
    });
  }

  function isAddressTerm(term) {
    if (term.includes('/')) {
      const [base, bits] = term.split('/');
      return (isIpv4(base) && /^\d{1,2}$/.test(bits) && +bits <= 32) || (isIpv6(base) && /^\d{1,3}$/.test(bits) && +bits <= 128);
    }
    if (term.includes('-')) {
      const cut = term.indexOf('-');
      const a = term.slice(0, cut).trim();
      const b = term.slice(cut + 1).trim();
      return (isIpv4(a) && isIpv4(b)) || (isIpv6(a) && isIpv6(b));
    }
    return isIpLiteral(term) || /^(\d+|\*)(\.(\d+|\*)){3}$/.test(term);
  }

  function addressMatches(term, rawIp) {
    if (!rawIp) return false;
    let v4 = parseIpv4(rawIp);
    const v6 = v4 == null ? parseIpv6(rawIp) : null;
    if (v4 == null && v6 == null) return false;
    if (v4 == null && v6 >> 32n === 0xffffn) v4 = Number(v6 & 0xffffffffn);

    if (term.includes('/')) {
      const [base, bitsRaw] = term.split('/');
      const bits = +bitsRaw;
      const b4 = parseIpv4(base);
      if (b4 != null) {
        if (v4 == null || !/^\d{1,2}$/.test(bitsRaw) || bits > 32) return false;
        const size = 2 ** (32 - bits);
        return Math.floor(v4 / size) === Math.floor(b4 / size);
      }
      const b6 = parseIpv6(base);
      if (b6 == null || v6 == null || !/^\d{1,3}$/.test(bitsRaw) || bits > 128) return false;
      if (bits === 0) return true;
      const shift = BigInt(128 - bits);
      return (v6 >> shift) === (b6 >> shift);
    }
    if (term.includes('-')) {
      const cut = term.indexOf('-');
      const a = term.slice(0, cut).trim();
      const b = term.slice(cut + 1).trim();
      const a4 = parseIpv4(a);
      const b4 = parseIpv4(b);
      if (a4 != null && b4 != null) return v4 != null && a4 <= b4 && v4 >= a4 && v4 <= b4;
      const a6 = parseIpv6(a);
      const b6 = parseIpv6(b);
      return a6 != null && b6 != null && v6 != null && a6 <= b6 && v6 >= a6 && v6 <= b6;
    }
    const t4 = parseIpv4(term);
    if (t4 != null) return v4 === t4;
    const t6 = parseIpv6(term);
    if (t6 != null) return v6 === t6;
    if (v4 == null) return false;
    const dotted = `${(v4 >>> 24) & 255}.${(v4 >>> 16) & 255}.${(v4 >>> 8) & 255}.${v4 & 255}`;
    return wildcard(term).test(dotted);
  }

  function domainMatches(rawTerm, host) {
    const h = stripBrackets(host).toLowerCase().replace(/\.$/, '');
    if (!h || isIpLiteral(h)) return false;
    let term = String(rawTerm || '').toLowerCase().replace(/\.$/, '');
    if (!term) return false;
    if (term.startsWith('*.')) term = term.slice(1);
    if (term.startsWith('.')) return h === term.slice(1) || h.endsWith(term);
    if (/[*?]/.test(term)) return wildcard(term).test(h);
    return h === term;
  }

  function portMatches(text, port) {
    const terms = list(text);
    if (!terms.length) return true;
    const p = Number(port);
    if (!Number.isInteger(p) || p < 1 || p > 65535) return false;
    return terms.some((t) => {
      if (/^\d+$/.test(t)) {
        const n = +t;
        return n >= 1 && n <= 65535 && p === n;
      }
      const m = t.match(/^(\d+)-(\d+)$/);
      if (!m) return false;
      const a = +m[1];
      const b = +m[2];
      return a >= 1 && b <= 65535 && a <= b && p >= a && p <= b;
    });
  }

  const isUdpProto = (proto) => proto === 'udp' || proto === 'quic';

  // 返回第一个不满足的字段；全部满足时返回 null。
  function mismatch(rule, conn) {
    const procs = list(rule.procs);
    if (procs.length && !processMatches(procs, conn.proc)) return 'proc';
    if (!hostMatches(rule.hosts, conn)) return 'host';
    if (!portMatches(rule.ports, conn.port)) return 'port';
    const okProto = !rule.proto || rule.proto === 'any' || rule.proto === conn.proto || (rule.proto === 'udp' && conn.proto === 'quic');
    return okProto ? null : 'proto';
  }

  function hostMatches(text, conn) {
    const terms = list(text);
    if (!terms.length) return true;
    const hostIp = isIpLiteral(conn.host) ? stripBrackets(conn.host) : '';
    const ip = conn.ip || hostIp;
    return terms.some((t) => (isAddressTerm(t) ? addressMatches(t, ip) : domainMatches(t, conn.host)));
  }

  const ruleMatches = (rule, conn) => mismatch(rule, conn) === null;

  // 逐条记录匹配过程：'hit' 命中、'disabled' 停用、'after' 前面已命中不再检查，其余是没满足的字段。
  function explain(rules, conn) {
    let done = false;
    return rules.map((rule) => {
      if (done) return 'after';
      if (!rule.enabled) return 'disabled';
      const why = mismatch(rule, conn);
      if (why) return why;
      done = true;
      return 'hit';
    });
  }

  function match(rules, defaultAction, conn) {
    const index = rules.findIndex((r) => r.enabled && ruleMatches(r, conn));
    const rule = index >= 0 ? rules[index] : null;
    let action = rule ? rule.action : defaultAction;
    if (rule && isUdpProto(conn.proto) && rule.udp) action = rule.udp;
    return { rule, index, action };
  }

  // net = { nodes:{id:{up,udp}}, groups:{id:{mode,members,selected}}, chains:{id:{hops}}, nics:{id:{up}} }
  // 代理组选成员：手动用指定的，自动最快挑延迟最低的，故障转移按顺序取第一个可用的。
  function pickMember(group, net, conn) {
    if (group.mode === 'manual') return group.selected ?? group.members[0];
    let up = group.members.filter((m) => net.nodes[m] && net.nodes[m].up);
    if (conn && isUdpProto(conn.proto)) {
      const udpUp = up.filter((m) => net.nodes[m].udp !== false);
      if (udpUp.length) up = udpUp;
    }
    if (group.latency && +group.latency > 0) {
      const within = up.filter((m) => net.nodes[m].ms == null || net.nodes[m].ms <= +group.latency);
      if (within.length) up = within;
    }
    // 负载均衡和随机：按目标把连接分到各个可用成员上，演示里结果固定。
    if (group.mode === 'lb' || group.mode === 'random') {
      let h = group.mode === 'random' ? 7 : 0;
      for (const c of conn ? `${conn.host}:${conn.port}` : '') h = (h * 31 + c.charCodeAt(0)) >>> 0;
      return up[h % (up.length || 1)];
    }
    if (group.mode !== 'fastest') return up[0];
    const ms = (m) => (net.nodes[m].ms == null ? Infinity : net.nodes[m].ms);
    return up.slice().sort((a, b) => ms(a) - ms(b))[0];
  }

  function resolve(action, net, conn, policy) {
    const [kind, id] = String(action).split(':');
    const out = { kind, id, path: [], ok: true, reason: '' };
    const fail = (reason) => Object.assign(out, { ok: false, reason });
    const udp = conn && isUdpProto(conn.proto);

    if (udp && policy) {
      if (policy.udp === 'block') return fail('udp-blocked');
      if ((+conn.port === 443 || conn.proto === 'quic') && policy.quic === 'drop') return fail('quic-dropped');
    }
    if (kind === 'block') return fail('rule-block');
    if (kind === 'direct') return out;
    if (kind === 'nic') {
      out.path = [id];
      return net.nics[id] && net.nics[id].up ? out : fail('nic-missing');
    }
    if (kind === 'chain') {
      const chain = net.chains[id];
      if (!chain) return fail('missing');
      out.path = chain.hops.slice();
      if (udp) return fail('chain-no-udp');
      return chain.hops.every((h) => net.nodes[h] && net.nodes[h].up) ? out : fail('node-down');
    }
    let nodeId = id;
    if (kind === 'group') {
      const group = net.groups[id];
      if (!group) return fail('missing');
      nodeId = pickMember(group, net, conn);
      if (!nodeId) {
        if (group.mode !== 'manual' && group.fallback) {
          out.kind = 'direct';
          out.id = '';
          return out;
        }
        return fail('node-down');
      }
    }
    const node = net.nodes[nodeId];
    out.path = [nodeId];
    if (!node) return fail('missing');
    if (!node.up) return fail('node-down');
    if (udp && !node.udp) return fail('udp-unsupported');
    return out;
  }

  return { match, resolve, pickMember, explain, ruleMatches, hostMatches, portMatches, processMatches, list, isIpv4, isIpv6 };
});
