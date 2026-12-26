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

  const isIpv4 = (s) => {
    const p = String(s).split('.');
    return p.length === 4 && p.every((x) => /^\d{1,3}$/.test(x) && +x <= 255);
  };

  const ipv4Number = (s) => s.split('.').reduce((n, x) => n * 256 + +x, 0);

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

  const isAddressTerm = (term) =>
    /^[\d.]+\/\d{1,2}$/.test(term) || /^\d+\.\d+\.\d+\.\d+-\d+\.\d+\.\d+\.\d+$/.test(term) || /^(\d+|\*)(\.(\d+|\*)){3}$/.test(term);

  function addressMatches(term, ip) {
    if (!ip || !isIpv4(ip)) return false;
    const value = ipv4Number(ip);
    if (term.includes('/')) {
      const [base, bits] = term.split('/');
      if (!isIpv4(base) || +bits > 32) return false;
      const size = 2 ** (32 - +bits);
      return Math.floor(value / size) === Math.floor(ipv4Number(base) / size);
    }
    if (term.includes('-')) {
      const [a, b] = term.split('-');
      return isIpv4(a) && isIpv4(b) && value >= ipv4Number(a) && value <= ipv4Number(b);
    }
    return wildcard(term).test(ip);
  }

  function domainMatches(term, host) {
    const h = String(host || '').toLowerCase().replace(/\.$/, '');
    if (!h) return false;
    if (term.startsWith('*.')) term = term.slice(1);
    if (term.startsWith('.')) return h === term.slice(1) || h.endsWith(term);
    if (term.length > 2 && term.startsWith('*') && term.endsWith('*')) return h.includes(term.slice(1, -1));
    return h === term;
  }

  function hostMatches(text, conn) {
    const terms = list(text);
    if (!terms.length) return true;
    const ip = conn.ip || (isIpv4(conn.host) ? conn.host : '');
    return terms.some((t) => (isAddressTerm(t) ? addressMatches(t, ip) : domainMatches(t, conn.host)));
  }

  function portMatches(text, port) {
    const terms = list(text);
    if (!terms.length) return true;
    return terms.some((t) => {
      const [a, b] = t.split('-').map(Number);
      return b === undefined ? +port === a : +port >= a && +port <= b;
    });
  }

  // 返回第一个不满足的字段；全部满足时返回 null。
  function mismatch(rule, conn) {
    const procs = list(rule.procs);
    if (procs.length && !processMatches(procs, conn.proc)) return 'proc';
    if (!hostMatches(rule.hosts, conn)) return 'host';
    if (!portMatches(rule.ports, conn.port)) return 'port';
    return !rule.proto || rule.proto === 'any' || rule.proto === conn.proto ? null : 'proto';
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
    if (rule && conn.proto === 'udp' && rule.udp) action = rule.udp;
    return { rule, index, action };
  }

  // net = { nodes:{id:{up,udp}}, groups:{id:{mode,members,selected}}, chains:{id:{hops}}, nics:{id:{up}} }
  // 代理组选成员：手动用指定的，自动最快挑延迟最低的，故障转移按顺序取第一个可用的。
  function pickMember(group, net, conn) {
    if (group.mode === 'manual') return group.selected;
    const up = group.members.filter((m) => net.nodes[m] && net.nodes[m].up);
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
    const udp = conn && conn.proto === 'udp';

    if (udp && policy) {
      if (policy.udp === 'block') return fail('udp-blocked');
      if (+conn.port === 443 && policy.quic === 'drop') return fail('quic-dropped');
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
      if (!nodeId) return fail('node-down');
    }
    const node = net.nodes[nodeId];
    out.path = [nodeId];
    if (!node) return fail('missing');
    if (!node.up) return fail('node-down');
    if (udp && !node.udp) return fail('udp-unsupported');
    return out;
  }

  return { match, resolve, pickMember, explain, ruleMatches, hostMatches, portMatches, processMatches, list };
});
