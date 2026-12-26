// 演示里的细节：规则编辑页、右键菜单、确认框、快捷键、节点／代理组／代理链／端口编辑、列排序和列宽、规则分组。
// 文字尽量直接用应用自己的句子（A('命名空间.键名')），14 种语言都现成。
(window.PFDemoParts = window.PFDemoParts || []).push((ctx) => {
  'use strict';
  const { root, el, S, rules, net, flows, act, VIEW, A, L, tx, esc, icon, appIcon, actionLabel, seg, sw, E } = ctx;
  const q = (s, scope) => (scope || root).querySelector(s);
  const qa = (s, scope) => [...(scope || root).querySelectorAll(s)];

  Object.assign(S, { editor: null, menu: null, hidden_cols: {}, widths: {}, sort: {}, folded: new Set(), tun: { name: 'ProxyFilter-TUN', mtu: 1500, ipv6: true } });

  const list = (s) => E.list(s);
  const join = (a) => a.join('; ');
  const button = (label, attrs, cls) => `<button type="button" class="wb${cls ? ` ${cls}` : ''}" ${attrs}>${esc(label)}</button>`;
  const field = (name, label, value, attrs) => `<label>${esc(label)}<input class="winput" name="${name}" value="${esc(value ?? '')}" data-f="m-${name}" ${attrs || ''}></label>`;
  const check = (name, label, on, extra) => `<label class="line"><input type="checkbox" class="check" name="${name}" ${on ? 'checked' : ''} data-f="m-${name}"> <span>${esc(label)}</span>${extra || ''}</label>`;
  const dialog = (kind, title, body, foot, cls) => `<div class="modal" data-backdrop><form class="${cls || ''}" data-form="${kind}" role="dialog" aria-modal="true" aria-label="${esc(title)}"><h5>${esc(title)}</h5>${body}<div class="actions">${foot}</div></form></div>`;
  const cancel = () => button(A('common.cancel'), 'data-act="close" data-f="m-close"');
  const submit = (label) => `<button class="wb primary" data-f="m-ok">${esc(label)}</button>`;
  const pickOne = (name, label, current, items) => `<label>${esc(label)}<select class="wsel" name="${name}" data-f="m-${name}">${items.map(([v, t]) => `<option value="${esc(v)}"${String(v) === String(current) ? ' selected' : ''}>${esc(t)}</option>`).join('')}</select></label>`;

  /* ───── 确认框 ───── */
  function confirm(title, message, yes, run, danger) {
    S.modal = { kind: 'confirm', title, message, yes, run, danger };
  }
  ctx.modals.confirm = () =>
    dialog('confirm', S.modal.title, `<p class="muted">${esc(S.modal.message)}</p>`, `${cancel()}${button(S.modal.yes, 'data-act="yes" data-f="m-ok"', S.modal.danger ? 'danger' : 'primary')}`);
  act.yes = () => {
    const run = S.modal?.run;
    S.modal = null;
    run?.();
  };

  const stopOrStart = act.run;
  act.run = () => {
    S.tray = false;
    if (!S.running) return stopOrStart();
    confirm(A('rules.bar.stop_listening'), A('engines.stop_warning'), A('engines.confirm_action'), stopOrStart, true);
  };

  act.del = (id) => {
    const r = rules.find((x) => x.id === id);
    confirm(A('rules.actions.delete_title'), A('rules.actions.confirm_delete_rule', { name: tx(r.name) }), A('common.delete'), () => {
      rules.splice(rules.indexOf(r), 1);
      ctx.reconnect();
      ctx.toast(A('nodes.rule_deleted'));
    }, true);
  };
  const bulk = act.bulk;
  act.bulk = (what) => {
    if (what !== 'del') return bulk(what);
    const n = S.checkedRules.size;
    confirm(A('rules.batch_delete_title'), A('rules.batch_delete_confirm', { count: n }), A('common.delete'), () => {
      for (let i = rules.length - 1; i >= 0; i--) if (S.checkedRules.has(rules[i].id)) rules.splice(i, 1);
      S.checkedRules.clear();
      ctx.reconnect();
    }, true);
  };

  /* 被引用的节点、代理组不能删，和应用一样列出引用它的地方。 */
  function references(key) {
    const out = rules.filter((r) => r.action === key || r.udp === key).map((r) => A('nodes.blocked_rule', { name: tx(r.name) }));
    if (S.def.action === key) out.push(A('nodes.blocked_default'));
    const [kind, id] = key.split(':');
    if (kind === 'proxy') {
      for (const g of Object.values(net.groups)) if (g.members.includes(id)) out.push(A('nodes.blocked_group', { name: tx(g.name) }));
      for (const c of Object.values(net.chains)) if (c.hops.includes(id)) out.push(A('nodes.blocked_chain', { name: tx(c.name) }));
    }
    for (const p of S.ports) if (p.route === key) out.push(A('nodes.blocked_port', { name: tx(p.name) }));
    return out;
  }
  function removeItem(kind, id) {
    const store = { proxy: net.nodes, group: net.groups, chain: net.chains }[kind];
    const name = tx(store[id].name);
    const used = references(`${kind}:${id}`);
    if (used.length) {
      S.modal = { kind: 'blocked', used };
      return;
    }
    const title = { proxy: A('nodes.delete_node_title'), group: A('nodes.delete_group_title'), chain: A('chains.delete_title') }[kind];
    confirm(title, A('nodes.confirm_delete_named', { name }), A('common.delete'), () => {
      delete store[id];
      delete S.nodeBytes[id];
      ctx.reconnect();
      ctx.toast(A({ proxy: 'nodes.node_deleted', group: 'nodes.group_deleted', chain: 'chains.deleted' }[kind]));
    }, true);
  }
  ctx.modals.blocked = () => dialog('blocked', A('nodes.blocked_delete_title'), `<p class="muted">${esc(A('nodes.blocked_delete_hint'))}</p><ul class="refs">${S.modal.used.map((u) => `<li>${esc(u)}</li>`).join('')}</ul>`, button(A('common.close'), 'data-act="close" data-f="m-close"'));
  act['del-node'] = (id) => removeItem('proxy', id);
  act['del-group'] = (id) => removeItem('group', id);
  act['del-chain'] = (id) => removeItem('chain', id);
  act['del-port'] = (id) => {
    confirm(A('ports.confirm_delete_title'), A('ports.confirm_delete_msg', { n: 1 }), A('common.delete'), () => {
      S.ports.splice(S.ports.findIndex((p) => p.id === id), 1);
      ctx.toast(A('ports.deleted'));
    }, true);
  };

  /* ───── 规则编辑页 ───── */
  const COMMON_PORTS = ['80', '443', '22', '53', '3389', '3306', '8080', '8000-9000'];
  const kindTag = (h) => (h.includes('/') ? A('common.chip_cidr') : /^[\d.:a-f]+-/i.test(h) ? A('common.chip_range') : /^[\d.]+$|:/.test(h) ? 'IP' : h.startsWith('*.') || h.startsWith('.') ? A('common.chip_suffix') : /[*?]/.test(h) ? A('common.chip_wildcard') : A('common.chip_domain'));
  const groupNames = () => [...new Set(rules.map((r) => (r.group ? tx(r.group) : '')).filter(Boolean))];

  function openEditor(source, id) {
    const r = source || {};
    S.editor = {
      id: id || null,
      place: 'top',
      error: '',
      dirty: !id && !!(r.procs || r.hosts || r.ports),
      draft: {
        name: tx(r.name) || '',
        group: r.group ? tx(r.group) : '',
        tags: r.tags || '',
        enabled: r.enabled !== false,
        procs: r.procs || '',
        hosts: r.hosts || '',
        ports: r.ports || '',
        proto: r.proto || 'any',
        action: r.action || 'proxy:hk',
        udp: r.udp || '',
        missing: r.missing || 'direct',
        priority: r.priority || 0,
      },
    };
    S.page = 'rules';
    S.menu = null;
    el.pane.scrollTop = 0;
  }
  ctx.before.push(() => {
    // 弹窗式的“添加规则”在演示里改成和应用一样的整页编辑。
    if (S.modal?.kind !== 'add') return;
    const existing = rules.find((r) => r.id === S.modal.id);
    openEditor(existing || S.modal.preset, existing?.id);
    S.modal = null;
  });

  function chips(field, items, tag) {
    return `<div class="chips-row">${items.map((v) => `<span class="chip-edit">${tag ? `<i>${esc(tag(v))}</i>` : ''}${esc(v)}<button type="button" data-act="ed-drop" data-id="${field}|${esc(v)}" data-f="x-${field}-${esc(v)}" aria-label="${esc(A('common.remove'))}">${icon('x')}</button></span>`).join('')}</div>`;
  }
  const adder = (name, placeholder) => `<div class="adder"><input class="winput" data-ed-add="${name}" data-f="add-${name}" placeholder="${esc(placeholder)}" aria-label="${esc(placeholder)}">${button(L('添加', 'Add'), `data-act="ed-add" data-id="${name}" data-f="addb-${name}"`)}</div>`;
  const section = (title, hint, body) => `<div class="ed-sec"><div><h6>${esc(title)}</h6><p>${esc(hint)}</p></div><div>${body}</div></div>`;

  function outletList(current, key, udpOnly) {
    const row = (value, name, meta, badge, off) => `<button type="button" class="outlet${current === value ? ' on' : ''}" data-act="ed-set" data-id="${key}|${value}" data-f="o-${key}-${value}" ${off ? 'disabled' : ''}><span class="radio"></span><b>${esc(name)}</b>${badge ? `<span class="badge blue">${esc(badge)}</span>` : ''}<small>${esc(meta)}</small></button>`;
    const ms = (n) => (!n.up ? A('nodes.unavailable') : n.ms == null ? A('nodes.not_probed') : `${n.ms} ms`);
    return `<div class="outlets">
      <p class="faint">${esc(A('nodes.filter_nodes'))}</p>${Object.entries(net.nodes).map(([id, n]) => row(`proxy:${id}`, tx(n.name), udpOnly && !n.udp ? A('rules.editor.udp_disabled') : ms(n), n.proto, udpOnly && !n.udp && !/SOCKS5|Shadowsocks/.test(n.proto))).join('')}
      <p class="faint">${esc(A('nodes.filter_groups'))}</p>${Object.entries(net.groups).map(([id, g]) => row(`group:${id}`, tx(g.name), A('nodes.member_count', { count: g.members.length }), '')).join('')}
      ${udpOnly ? '' : `<p class="faint">${esc(A('chains.filter_chains'))}</p>${Object.entries(net.chains).map(([id, c]) => row(`chain:${id}`, tx(c.name), c.hops.map((h) => tx(net.nodes[h]?.name) || h).join(' → '), '')).join('')}`}</div>`;
  }

  // 同样的程序、主机、端口被更靠前的规则完全包住时给出提示。
  function shadowedBy(d, index) {
    const covers = (a, b) => !list(a).length || (list(b).length > 0 && list(b).every((v) => list(a).includes(v)));
    for (let i = 0; i < index; i++) {
      const r = rules[i];
      if (r.enabled && covers(r.procs, d.procs) && covers(r.hosts, d.hosts) && covers(r.ports, d.ports) && (r.proto === 'any' || r.proto === d.proto)) return i + 1;
    }
    return 0;
  }

  function editorView() {
    const ed = S.editor;
    const d = ed.draft;
    const at = ed.id ? rules.findIndex((r) => r.id === ed.id) : ed.place === 'top' ? 0 : ed.place === 'bottom' ? rules.length : Math.max(0, rules.findIndex((r) => S.checkedRules.has(r.id)) + 1);
    const kind = d.action.split(':')[0];
    const mode = kind === 'direct' || kind === 'block' ? kind : kind === 'nic' ? 'nic' : 'proxy';
    const running = [...new Set(flows.map((f) => f.proc))];
    const picked = list(d.procs);
    const shadow = shadowedBy(d, at);
    const title = ed.id ? A('rule_editor.edit_title_with_name', { name: ` · ${d.name}` }) : A('rule_editor.new_title_with_name', { name: d.name ? ` · ${d.name}` : '' });
    return `<div class="editor">
      <div class="ed-bar"><button type="button" class="icon-btn" data-act="ed-back" data-f="ed-back" title="${esc(A('rule_editor.back_list'))}" aria-label="${esc(A('rule_editor.back_list'))}">‹</button>
        <div class="grow"><b>${esc(title)}</b><small>${esc(A(ed.id ? 'rule_editor.edit_subtitle' : 'rule_editor.new_subtitle'))}</small></div>
        ${button(A('common.cancel'), 'data-act="ed-cancel" data-f="ed-cancel"')}${button(A('rule_editor.save_apply'), 'data-act="ed-save" data-f="ed-save"', 'primary')}</div>
      ${ed.error ? `<div class="ed-error">${esc(ed.error)}</div>` : ''}
      ${shadow ? `<div class="ed-warn">${esc(A('rules.editor.shadow_warning', { pos: shadow }))}</div>` : ''}
      ${section(A('rules.editor.basic'), A('rules.editor.name_hint'), `
        <label class="ed-field">${esc(A('rules.editor.rule_name'))}<input class="winput" data-ed="name" data-f="ed-name" value="${esc(d.name)}" placeholder="${esc(A('rule_editor.name_placeholder'))}"></label>
        <div class="ed-two"><label class="ed-field">${esc(A('rules.editor.group_label'))}<input class="winput" data-ed="group" data-f="ed-group" value="${esc(d.group)}" placeholder="${esc(A('rules.editor.group_placeholder'))}"></label>
          <label class="ed-field">${esc(A('rules.editor.tags_label'))}<input class="winput" data-ed="tags" data-f="ed-tags" value="${esc(d.tags)}" placeholder="${esc(A('rules.editor.tags_placeholder'))}"></label></div>
        <div class="chips-row">${groupNames().map((g) => `<button type="button" class="wb dense" data-act="ed-set" data-id="group|${esc(g)}" data-f="g-${esc(g)}">${esc(g)}</button>`).join('')}</div>
        <div class="opt"><div><span>${esc(A('rules.editor.enabled_switch'))}</span><span class="faint">${esc(A('rules.editor.disabled_hint'))}</span></div>${sw(d.enabled, A('rules.editor.enabled_switch'), 'data-act="ed-enabled" data-f="ed-enabled"')}</div>
        ${ed.id ? `<p class="faint">${esc(A('rules.editor.position_summary', { position: at + 1, total: rules.length }))} · ${esc(A('rules.editor.move_hint'))}</p>` : `<div class="opt-block"><div>${esc(A('rules.editor.insert_position'))}</div>${seg('ed-place', ed.place, [['top', A('rules.editor.top')], ['after', A('rules.editor.after_selected')], ['bottom', A('rules.editor.bottom')]])}</div>`}
        <div class="opt-block"><div>${esc(A('rules.editor.priority_label'))}</div>${seg('ed-priority', d.priority, [[100, A('rules.editor.priority_high')], [0, A('rules.editor.priority_normal')], [-100, A('rules.editor.priority_low')]])}</div>`)}
      ${section(A('rules.editor.applications'), A('rules.editor.app_hint'), `
        ${chips('procs', picked)}${adder('procs', A('rule_editor.processes_placeholder'))}
        <div class="chips-row">${running.map((p) => `<button type="button" class="wb dense${picked.includes(p) ? ' primary' : ''}" data-act="ed-proc" data-id="${p}" data-f="p-${p}">${appIcon(p)}${esc(p)}</button>`).join('')}</div>
        ${picked.length ? '' : `<p class="faint">${esc(A('rules.editor.any_app_hint'))}</p>`}`)}
      ${section(A('rules.editor.target_host'), A('rules.editor.host_hint'), `
        ${chips('hosts', list(d.hosts), kindTag)}${adder('hosts', 'example.com; 10.0.0.0/8')}
        ${list(d.hosts).length ? '' : `<p class="faint">${esc(A('rules.editor.any_host_hint'))}</p>`}`)}
      ${section(A('rules.editor.target_port'), A('rules.editor.port_hint'), `
        ${chips('ports', list(d.ports))}${adder('ports', '443; 8000-9000')}
        <div class="chips-row"><span class="faint">${esc(A('rules.editor.common_ports'))}</span>${COMMON_PORTS.map((p) => `<button type="button" class="wb dense${list(d.ports).includes(p) ? ' primary' : ''}" data-act="ed-port" data-id="${p}" data-f="cp-${p}">${p}</button>`).join('')}</div>
        ${list(d.ports).length ? '' : `<p class="faint">${esc(A('rules.editor.any_port_hint'))}</p>`}`)}
      ${section(A('rules.editor.protocol_and_action'), A('rules.editor.protocol_hint'), `
        <div class="opt-block"><div>${esc(A('rules.editor.protocol'))}</div>${seg('ed-proto', d.proto, [['any', A('common.any_protocol')], ['tcp', A('rules.editor.tcp_only')], ['udp', A('rules.editor.udp_only')]])}</div>
        <div class="opt-block"><div>${esc(A('rules.editor.action'))}</div>${seg('ed-mode', mode, [['direct', A('rules.editor.direct')], ['proxy', A('rules.editor.proxy')], ['nic', A('rules.editor.select_nic')], ['block', A('rules.editor.block')]])}</div>
        ${mode === 'proxy' ? outletList(d.action, 'action') : ''}
        ${mode === 'nic' ? `<div class="outlets">${Object.entries(net.nics).map(([id, n]) => `<button type="button" class="outlet${d.action === `nic:${id}` ? ' on' : ''}" data-act="ed-set" data-id="action|nic:${id}" data-f="nic-${id}"><span class="radio"></span><b>${esc(tx(n.name))}</b><span class="badge ok">${esc(A('rules.editor.online'))}</span><small>${esc(n.ip)}</small></button>`).join('')}</div>
          <div class="opt-block"><div>${esc(A('rules.editor.nic_missing_label'))}</div>${seg('ed-missing', d.missing, [['direct', A('rules.editor.nic_missing_fallback')], ['block', A('rules.editor.nic_missing_block')]])}<div class="sub">${esc(A(d.missing === 'block' ? 'rules.editor.nic_fail_hint' : 'rules.editor.nic_fallback_hint'))}</div></div>` : ''}
        ${d.proto === 'any' && mode !== 'block' ? `<div class="opt"><div><span>${esc(A('rules.editor.udp_separate'))}</span><span class="faint">${esc(A('rules.editor.udp_only_hint'))}</span></div>${sw(!!d.udp, A('rules.editor.udp_separate'), 'data-act="ed-udp" data-f="ed-udp"')}</div>
          ${d.udp ? `<div class="chips-row">${button(A('rules.editor.udp_preset_block_quic'), 'data-act="ed-set" data-id="udp|block" data-f="udp-block"', d.udp === 'block' ? 'primary' : '')}${button(A('rules.editor.udp_preset_direct'), 'data-act="ed-set" data-id="udp|direct" data-f="udp-direct"', d.udp === 'direct' ? 'primary' : '')}</div><p class="faint">${esc(A('rules.editor.udp_node_hint'))}</p>${outletList(d.udp, 'udp', true)}` : ''}` : ''}`)}
      <div class="ed-foot">${button(A('common.cancel'), 'data-act="ed-cancel" data-f="ed-cancel2"')}${button(A('rule_editor.save_apply'), 'data-act="ed-save" data-f="ed-save2"', 'primary')}</div></div>`;
  }
  const table = VIEW.rules;
  VIEW.rules = () => (S.editor ? editorView() : table());

  const touch = () => {
    S.editor.dirty = true;
    S.editor.error = '';
  };
  const addItems = (name, value) => {
    const all = list(S.editor.draft[name]);
    for (const v of list(value)) if (!all.includes(v)) all.push(v);
    S.editor.draft[name] = join(all);
    touch();
  };
  const toggleItem = (name, value) => {
    const all = list(S.editor.draft[name]);
    const i = all.indexOf(value);
    if (i < 0) all.push(value);
    else all.splice(i, 1);
    S.editor.draft[name] = join(all);
    touch();
  };
  act['ed-add'] = (name) => {
    const input = q(`[data-ed-add="${name}"]`);
    if (input?.value.trim()) addItems(name, input.value);
    if (input) input.value = '';
  };
  act['ed-drop'] = (id) => {
    const cut = id.indexOf('|');
    toggleItem(id.slice(0, cut), id.slice(cut + 1));
  };
  act['ed-proc'] = (id) => toggleItem('procs', id);
  act['ed-port'] = (id) => toggleItem('ports', id);
  act['ed-set'] = (id) => {
    const cut = id.indexOf('|');
    S.editor.draft[id.slice(0, cut)] = id.slice(cut + 1);
    touch();
  };
  act['ed-enabled'] = () => {
    S.editor.draft.enabled = !S.editor.draft.enabled;
    touch();
  };
  act['ed-udp'] = () => {
    S.editor.draft.udp = S.editor.draft.udp ? '' : 'direct';
    touch();
  };
  act['ed-place'] = (v) => (S.editor.place = v);
  act['ed-priority'] = (v) => {
    S.editor.draft.priority = +v;
    touch();
  };
  act['ed-proto'] = (v) => {
    S.editor.draft.proto = v;
    if (v !== 'any') S.editor.draft.udp = '';
    touch();
  };
  act['ed-mode'] = (v) => {
    const d = S.editor.draft;
    d.action = v === 'proxy' ? 'proxy:hk' : v === 'nic' ? 'nic:eth' : v;
    if (v === 'block') d.udp = '';
    touch();
  };
  act['ed-missing'] = (v) => {
    S.editor.draft.missing = v;
    touch();
  };
  const leave = () => {
    if (!S.editor.dirty) {
      S.editor = null;
      return;
    }
    confirm(A('rule_editor.discard_title'), A('rule_editor.discard_warning'), A('rule_editor.confirm_discard'), () => {
      S.editor = null;
      ctx.toast(A('rule_editor.discarded'));
    }, true);
  };
  act['ed-back'] = leave;
  act['ed-cancel'] = leave;
  act['ed-save'] = () => {
    const ed = S.editor;
    const d = ed.draft;
    for (const name of ['procs', 'hosts', 'ports']) act['ed-add'](name);
    const existing = rules.find((r) => r.id === ed.id);
    const name = d.name.trim() || list(d.procs)[0] || list(d.hosts)[0] || A('rule_editor.draft_name_seed');
    if (!list(d.procs).length && !list(d.hosts).length && !list(d.ports).length && d.proto === 'any') {
      ed.error = A('rule_editor.conditions_error');
      el.pane.scrollTop = 0;
      return;
    }
    const data = { procs: d.procs, hosts: d.hosts, ports: d.ports, proto: d.proto, action: d.action, udp: d.udp || undefined, group: d.group.trim() || undefined, tags: d.tags.trim(), enabled: d.enabled, priority: d.priority, missing: d.missing };
    // 名字没改过的分组保留原对象，换语言时还能跟着变。
    const same = rules.find((r) => r.group && tx(r.group) === data.group);
    if (same) data.group = same.group;
    let id = ed.id;
    if (existing) {
      Object.assign(existing, data);
      if (name !== tx(existing.name)) existing.name = name;
    } else {
      id = `u${Date.now()}`;
      const rule = { id, name, hits: 0, ...data };
      const after = rules.findIndex((r) => S.checkedRules.has(r.id));
      const at = d.priority > 0 || ed.place === 'top' ? 0 : d.priority < 0 || ed.place === 'bottom' || after < 0 ? rules.length : after + 1;
      rules.splice(at, 0, rule);
    }
    S.editor = null;
    S.filter = 'all';
    S.flash = id;
    ctx.reconnect();
    ctx.toast(A('rule_editor.saved'));
  };
  root.addEventListener('input', (ev) => {
    const name = ev.target.dataset?.ed;
    if (!name || !S.editor) return;
    S.editor.draft[name] = ev.target.value;
    touch();
  });
  root.addEventListener('keydown', (ev) => {
    const name = ev.target.dataset?.edAdd;
    if (!name || ev.key !== 'Enter') return;
    ev.preventDefault();
    act['ed-add'](name);
    ctx.render();
  });

  /* ───── 右键菜单与动作浮层 ───── */
  const scale = () => (el.win.getBoundingClientRect().width || el.win.offsetWidth || 1) / (el.win.offsetWidth || 1);
  function openMenu(clientX, clientY, items, extra) {
    const box = el.win.getBoundingClientRect();
    const k = scale() || 1;
    S.menu = { x: (clientX - box.left) / k, y: (clientY - box.top) / k, items, ...extra };
  }
  const item = (label, name, id, more) => ({ label, name, id, ...more });
  const SEP = { sep: true };
  const layer = document.createElement('div');
  layer.dataset.menu = '';
  el.win.appendChild(layer);
  function drawMenu() {
    const m = S.menu;
    if (!m) {
      layer.innerHTML = '';
      return;
    }
    const rows = m.items.map((i) => (i.sep ? '<hr>' : i.head ? `<p class="faint">${esc(i.head)}</p>` : `<button type="button" role="menuitem" data-act="${i.name}" data-id="${esc(i.id ?? '')}" data-f="mn-${i.name}-${esc(i.id ?? '')}" class="${i.danger ? 'danger' : ''}${i.on ? ' on' : ''}" ${i.disabled ? 'disabled' : ''}>${i.html || esc(i.label)}</button>`));
    layer.innerHTML = `<div class="ctx${m.wide ? ' wide' : ''}" role="menu" style="left:${Math.min(m.x, (el.win.offsetWidth || 1360) - (m.wide ? 300 : 230))}px;top:${Math.min(m.y, Math.max(8, (el.win.offsetHeight || 860) - (m.wide ? 440 : 40 + m.items.length * 30)))}px">${m.title ? `<b>${esc(m.title)}</b>` : ''}${rows.join('')}</div>`;
  }
  ctx.after.push(drawMenu);

  act['open-rule'] = (id) => openEditor(rules.find((r) => r.id === id), id);
  act['clone-rule'] = (id) => {
    const r = rules.find((x) => x.id === id);
    const copy = { ...r, id: `u${Date.now()}`, name: A('rules.clone_suffix', { name: tx(r.name) }), hits: 0 };
    rules.splice(rules.indexOf(r) + 1, 0, copy);
    S.flash = copy.id;
    ctx.reconnect();
  };
  act['move-top'] = (id) => ctx.move(id, 0);
  act['move-bottom'] = (id) => ctx.move(id, rules.length - 1);
  act['copy-text'] = (text) => {
    window.PFSite?.copy(text);
    ctx.toast(L('已复制', 'Copied'));
  };
  act['only-app'] = (proc) => {
    S.search = proc;
    el.search.value = proc;
  };
  act['rule-for'] = (proc) => (S.modal = { kind: 'add', preset: { name: proc, procs: proc, hosts: '', ports: '', proto: 'any', action: 'proxy:hk' } });
  act['show-conn'] = (id) => (S.sel = +id);

  /* 规则表里点动作：和应用一样弹出浮层，选中后确认。 */
  function actionMenu(x, y, id, current) {
    const rule = rules.find((r) => r.id === id);
    const chosen = current ?? (rule ? rule.action : S.def.action);
    const entry = (value) => item(actionLabel(value), 'pop-pick', `${id}|${value}`, { on: value === chosen, html: `<span class="radio"></span>${esc(actionLabel(value))}` });
    openMenu(x, y, [
      entry('direct'),
      entry('block'),
      { head: A('rules.popover_section_groups') },
      ...Object.keys(net.groups).map((k) => entry(`group:${k}`)),
      { head: A('rules.popover_section_chains') },
      ...Object.keys(net.chains).map((k) => entry(`chain:${k}`)),
      { head: A('rules.popover_section_nodes') },
      ...Object.keys(net.nodes).map((k) => entry(`proxy:${k}`)),
      ...Object.keys(net.nics).map((k) => entry(`nic:${k}`)),
      SEP,
      item(A('rules.popover_confirm'), 'pop-ok', `${id}|${chosen}`),
    ], { wide: true, title: A('rules.popover_hint'), rule: id });
  }
  act['pop-open'] = () => {};
  act['pop-pick'] = (id) => {
    const [rule, value] = id.split('|');
    S.menu.items.forEach((i) => {
      if (i.name === 'pop-pick') i.on = i.id === id;
      if (i.name === 'pop-ok') i.id = `${rule}|${value}`;
    });
    S.menu.keep = true;
  };
  act['pop-ok'] = (id) => {
    const [ruleId, value] = id.split('|');
    const rule = rules.find((r) => r.id === ruleId);
    if (rule) rule.action = value;
    else S.def.action = value;
    ctx.reconnect();
    ctx.toast(A('rules.batch_action_updated'));
  };

  const columnItems = (table, index) => {
    const key = `${S.page}:${index}`;
    return [
      item(A('desk.sort_asc'), 'sort', `${index}|1`),
      item(A('desk.sort_desc'), 'sort', `${index}|-1`),
      item(A('desk.sort_none'), 'sort', `${index}|0`),
      SEP,
      item(A('desk.hide_col'), 'hide-col', key),
      item(A('desk.reset_cols'), 'reset-cols', S.page),
    ];
  };
  act.sort = (id) => {
    const [index, dir] = id.split('|').map(Number);
    if (dir) S.sort[S.page] = { index, dir };
    else delete S.sort[S.page];
  };
  act['hide-col'] = (key) => (S.hidden_cols[key] = true);
  act['reset-cols'] = (page) => {
    for (const k of Object.keys(S.hidden_cols)) if (k.startsWith(`${page}:`)) delete S.hidden_cols[k];
    delete S.widths[page];
    delete S.sort[page];
  };

  root.addEventListener('contextmenu', (ev) => {
    const t = ev.target;
    let items = null;
    const th = t.closest?.('.pane table.wt thead th');
    const rule = t.closest?.('tr[data-row]');
    const conn = t.closest?.('tr[data-act="sel"]');
    const node = t.closest?.('[data-node]');
    const port = t.closest?.('[data-port]');
    if (th) items = columnItems(th.closest('table'), th.cellIndex);
    else if (rule) {
      const id = rule.dataset.row;
      const r = rules.find((x) => x.id === id);
      items = [
        item(A('rules.actions.edit'), 'open-rule', id),
        item(A('rules.actions.clone'), 'clone-rule', id),
        item(r.enabled ? A('rules.disabled') : A('rules.list.col_enabled'), 'toggle', id),
        SEP,
        item(A('rules.move_top'), 'move-top', id, { disabled: rules.indexOf(r) === 0 }),
        item(A('rules.move_bottom'), 'move-bottom', id, { disabled: rules.indexOf(r) === rules.length - 1 }),
        SEP,
        item(A('rules.actions.remove'), 'del', id, { danger: true }),
      ];
    } else if (conn) {
      const c = S.conns.find((x) => x.id === +conn.dataset.id);
      if (!c) return;
      const target = `${c.flow.host}:${c.flow.port}`;
      items = [
        item(A('desk.show_details'), 'show-conn', c.id),
        item(A('desk.copy_target'), 'copy-text', target),
        item(A('desk.copy_details'), 'copy-text', `${c.flow.proc} ${c.flow.proto.toUpperCase()} ${target} ${actionLabel(c.action)} ${ctx.ruleName(c.rule)}`),
        item(A('desk.search_same'), 'only-app', c.flow.proc),
        SEP,
        item(A('rules.add_rule'), 'rule-for', c.flow.proc),
      ];
    } else if (node) {
      const id = node.dataset.node;
      items = [item(A('nodes.probe'), 'ping', id), item(A('nodes.refresh_ips'), 'exit', id), item(A('common.edit'), 'edit-node', id), item(A('desk.copy_target'), 'copy-text', net.nodes[id].addr), SEP, item(A('common.delete'), 'del-node', id, { danger: true })];
    } else if (port) {
      const id = port.dataset.port;
      const p = S.ports.find((x) => x.id === id);
      items = [item(A(p.on ? 'ports.stop' : 'ports.start'), 'port', id), item(A('ports.edit'), 'edit-port', id, { disabled: !!p.main }), item(A('ports.copy'), 'copy-text', p.addr), SEP, item(A('ports.delete'), 'del-port', id, { danger: true, disabled: !!p.main })];
    }
    if (!items) return;
    ev.preventDefault();
    ctx.tour.stop();
    openMenu(ev.clientX, ev.clientY, items);
    drawMenu();
  });

  // 菜单外点一下就收起；浮层里选项目时保持打开。
  root.addEventListener(
    'click',
    (ev) => {
      if (!S.menu) return;
      const inside = ev.target.closest('.ctx');
      if (!inside) {
        S.menu = null;
        drawMenu();
      } else if (ev.target.closest('button') && ev.target.closest('button').dataset.act !== 'pop-pick') S.menu = null;
    },
    true,
  );
  root.addEventListener(
    'click',
    (ev) => {
      const pill = ev.target.closest('[data-action-of]');
      if (!pill) return;
      ev.stopPropagation();
      ctx.tour.stop();
      const r = pill.getBoundingClientRect();
      actionMenu(r.left, r.bottom + 4, pill.dataset.actionOf);
      drawMenu();
    },
    true,
  );

  /* ───── 节点、代理组、代理链、端口编辑 ───── */
  const PROTOS = ['SOCKS5', 'SOCKS4a', 'HTTP', 'HTTPS', 'Shadowsocks'];
  act['edit-node'] = (id) => (S.modal = { kind: 'node', id, proto: net.nodes[id].proto });
  ctx.modals.node = () => {
    const n = net.nodes[S.modal.id] || { addr: '198.51.100.50:1080' };
    const v = S.modal.values || {};
    const proto = S.modal.proto || n.proto || 'SOCKS5';
    const [host, port] = String(n.addr).split(/:(?=\d+$)/);
    const udp = proto === 'SOCKS5' || proto === 'Shadowsocks';
    const creds = proto === 'Shadowsocks' ? `${pickOne('cipher', A('upstream_auth.cipher'), n.cipher || 'aes-256-gcm', ['aes-128-gcm', 'aes-256-gcm', 'chacha20-ietf-poly1305'].map((c) => [c, c]))}${field('pass', A('upstream_auth.secret_key'), '', `type="password" placeholder="${esc(A('upstream_auth.secret_key_placeholder'))}" autocomplete="off"`)}` : proto === 'SOCKS4a' ? field('user', A('upstream_auth.userid'), v.user ?? n.user, `placeholder="${esc(A('upstream_auth.userid_placeholder'))}"`) : `${field('user', A('upstream_auth.username'), v.user ?? n.user, `placeholder="${esc(A('upstream_auth.username_placeholder'))}" autocomplete="off"`)}${field('pass', A('upstream_auth.password'), '', `type="password" placeholder="${esc(A('upstream_auth.password_placeholder'))}" autocomplete="off"`)}`;
    return dialog(
      'node',
      S.modal.id ? A('nodes.editor') : A('nodes.add_node'),
      `${S.modal.error ? `<p class="ed-error">${esc(S.modal.error)}</p>` : ''}
      ${field('name', A('nodes.display_name'), v.name ?? tx(n.name), `placeholder="${esc(A('nodes.name_placeholder'))}"`)}
      <label>${esc(A('rules.editor.protocol'))}<select class="wsel" name="proto" data-f="m-proto" data-node-proto>${PROTOS.map((p) => `<option${p === proto ? ' selected' : ''}>${p}</option>`).join('')}</select></label>
      <div class="two">${field('host', A('common.hostname'), v.host ?? host, `placeholder="${esc(A('nodes.host_placeholder'))}"`)}${field('port', A('common.port'), v.port ?? port, 'inputmode="numeric"')}</div>
      <div class="two">${creds}</div>
      ${proto === 'HTTPS' ? `${check('skip', A('upstream_auth.tls_skip_verify'), n.skip)}<p class="faint">${esc(A('upstream_auth.tls_hint'))}</p>` : ''}
      ${udp ? `${check('udp', A('nodes.supports_udp'), n.udp ?? true)}<p class="faint">${esc(A('nodes.udp_hint'))}</p>` : `<p class="faint">${esc(A('nodes.tcp_only_node'))}</p>`}
      ${field('tags', A('nodes.tags_label'), n.tags, `placeholder="${esc(A('nodes.tags_placeholder'))}"`)}
      <details><summary>${esc(A('nodes.advanced'))}</summary>${field('dns', A('nodes.node_dns'), n.dns, `placeholder="${esc(A('nodes.node_dns_placeholder'))}"`)}<p class="faint">${esc(A('nodes.node_dns_hint'))}</p></details>
      <p class="faint">${esc(A('nodes.trust_hint'))}</p>`,
      `${cancel()}${submit(A('nodes.save_node'))}`,
      'wide',
    );
  };
  root.addEventListener('change', (ev) => {
    if (!ev.target.matches('[data-node-proto]')) return;
    const form = ev.target.form;
    S.modal.values = Object.fromEntries(new FormData(form));
    S.modal.proto = ev.target.value;
    ctx.render();
  });
  ctx.submit.node = (v) => {
    const fail = (key) => {
      S.modal.values = v;
      S.modal.proto = v.proto;
      S.modal.error = A(key);
    };
    if (!v.name.trim()) return fail('nodes.name_error');
    if (!v.host.trim() || /[/\s@]/.test(v.host)) return fail('nodes.host_error');
    if (!/^\d+$/.test(v.port) || +v.port < 1 || +v.port > 65535) return fail('common.port_error');
    const id = S.modal.id || `n${Date.now()}`;
    const old = net.nodes[id] || { up: true, ms: null, custom: true };
    const name = S.modal.id && v.name === tx(old.name) ? old.name : v.name.trim();
    net.nodes[id] = { ...old, name, proto: v.proto, udp: !!v.udp, user: v.user || '', tags: v.tags, dns: v.dns, cipher: v.cipher, skip: !!v.skip, addr: `${v.host.trim()}:${v.port}` };
    S.modal = null;
    ctx.reconnect();
    ctx.toast(A('nodes.saved'));
  };

  const STRATEGIES = [['manual', 'strat_manual'], ['fastest', 'strat_auto'], ['failover', 'strat_failover'], ['lb', 'strat_lb'], ['random', 'strat_random']];
  act['edit-group'] = (id) => (S.modal = { kind: 'group', id });
  const ensureGroup = () => {
    const g = net.groups[S.modal.id];
    S.modal.draft = S.modal.draft || { name: g ? tx(g.name) : '', notes: g?.notes || '', mode: g?.mode || 'failover', members: [...(g?.members || [])], fallback: !!g?.fallback, latency: g?.latency || '', tolerance: g?.tolerance ?? 50 };
    return S.modal.draft;
  };
  ctx.modals.group = () => {
    const d = ensureGroup();
    const rest = Object.keys(net.nodes).filter((n) => !d.members.includes(n));
    return dialog(
      'group',
      A(S.modal.id ? 'nodes.group_editor' : 'nodes.add_group'),
      `<p class="faint">${esc(A('nodes.group_hint'))}</p>${S.modal.error ? `<p class="ed-error">${esc(S.modal.error)}</p>` : ''}
      ${field('name', A('nodes.group_name'), d.name, 'data-group="name"')}
      ${field('notes', A('nodes.group_notes'), d.notes, 'data-group="notes"')}
      <label>${esc(A('nodes.strategy'))}<select class="wsel" name="mode" data-f="m-mode" data-group="mode">${STRATEGIES.map(([v, k]) => `<option value="${v}"${v === d.mode ? ' selected' : ''}>${esc(A(`nodes.${k}`))}</option>`).join('')}</select></label>
      <p>${esc(A('nodes.members'))}</p>
      <div class="order">${d.members.map((m, i) => `<div><span class="num-chip">${i + 1}</span><span class="grow">${esc(tx(net.nodes[m]?.name) || m)}</span><button type="button" class="wb dense" data-act="gm-up" data-id="${m}" data-f="gu-${m}" ${i ? '' : 'disabled'} aria-label="↑">↑</button><button type="button" class="wb dense" data-act="gm-drop" data-id="${m}" data-f="gx-${m}" aria-label="${esc(A('common.remove'))}">✕</button></div>`).join('') || `<p class="faint">${esc(A('nodes.selected_members_empty'))}</p>`}</div>
      <p class="faint">${esc(A('nodes.available_members'))}</p>
      <div class="chips-row">${rest.map((m) => `<button type="button" class="wb dense" data-act="gm-add" data-id="${m}" data-f="ga-${m}">+ ${esc(tx(net.nodes[m].name))}</button>`).join('')}</div>
      <label class="line"><input type="checkbox" class="check" name="fallback" data-group="fallback" data-f="m-fallback" ${d.fallback ? 'checked' : ''}> <span>${esc(A('nodes.fallback_direct'))}</span></label><p class="faint">${esc(A('nodes.fallback_hint'))}</p>
      <div class="two">${field('latency', A('nodes.max_latency'), d.latency, 'data-group="latency" inputmode="numeric"')}${field('tolerance', A('nodes.tolerance_ms'), d.tolerance, 'data-group="tolerance" inputmode="numeric"')}</div>`,
      `${S.modal.id ? button(A('common.delete'), `data-act="del-group" data-id="${S.modal.id}" data-f="m-del"`, 'danger') : ''}${cancel()}${submit(A('nodes.save_group'))}`,
      'wide',
    );
  };
  const groupInput = (ev) => {
    const key = ev.target.dataset?.group;
    if (key && S.modal?.draft) S.modal.draft[key] = ev.target.type === 'checkbox' ? ev.target.checked : ev.target.value;
  };
  root.addEventListener('input', groupInput);
  root.addEventListener('change', groupInput);
  act['gm-add'] = (id) => S.modal.draft.members.push(id);
  act['gm-drop'] = (id) => S.modal.draft.members.splice(S.modal.draft.members.indexOf(id), 1);
  act['gm-up'] = (id) => {
    const m = S.modal.draft.members;
    const i = m.indexOf(id);
    m.splice(i - 1, 0, m.splice(i, 1)[0]);
  };
  ctx.submit.group = () => {
    const d = ensureGroup();
    if (!d.name.trim()) return (S.modal.error = A('nodes.name_error'));
    if (!d.members.length) return (S.modal.error = A('nodes.group_empty_err'));
    if (d.latency !== '' && !(+d.latency > 0)) return (S.modal.error = A('nodes.max_latency_error'));
    const id = S.modal.id || `g${Date.now()}`;
    const old = net.groups[id];
    net.groups[id] = { ...old, name: old && d.name === tx(old.name) ? old.name : d.name.trim(), notes: d.notes, mode: d.mode, members: d.members, selected: d.members.includes(old?.selected) ? old.selected : d.members[0], fallback: d.fallback, latency: d.latency, tolerance: d.tolerance };
    S.modal = null;
    S.proxyTab = 'all';
    ctx.reconnect();
    ctx.toast(A('nodes.group_saved'));
  };

  act['edit-chain'] = (id) => (S.modal = { kind: 'chain', id });
  ctx.modals.chain = () => {
    const c = net.chains[S.modal.id];
    const d = (S.modal.draft = S.modal.draft || { name: c ? tx(c.name) : '', notes: c?.notes || '', hops: [...(c?.hops || [])] });
    return dialog(
      'chain',
      A(S.modal.id ? 'chains.editor_title' : 'chains.add_chain'),
      `${S.modal.error ? `<p class="ed-error">${esc(S.modal.error)}</p>` : ''}
      ${field('name', A('chains.name'), d.name, 'data-group="name"')}${field('notes', A('chains.notes'), d.notes, 'data-group="notes"')}
      <p>${esc(A('chains.hops'))}</p>
      <div class="order">${d.hops.map((h, i) => `<div><span class="num-chip">${i + 1}</span><span class="grow">${esc(tx(net.nodes[h]?.name) || h)}</span>${i === 0 ? `<span class="badge">${esc(A('chains.entry'))}</span>` : ''}${i === d.hops.length - 1 && i ? `<span class="badge">${esc(A('chains.exit'))}</span>` : ''}<button type="button" class="wb dense" data-act="ch-up" data-id="${h}" data-f="cu-${h}" ${i ? '' : 'disabled'} aria-label="↑">↑</button><button type="button" class="wb dense" data-act="ch-drop" data-id="${h}" data-f="cx-${h}" aria-label="${esc(A('common.remove'))}">✕</button></div>`).join('') || `<p class="faint">${esc(A('chains.hops_empty'))}</p>`}</div>
      <p class="faint">${esc(A('chains.available'))}</p>
      <div class="chips-row">${Object.keys(net.nodes).filter((n) => !d.hops.includes(n)).map((n) => `<button type="button" class="wb dense" data-act="ch-add" data-id="${n}" data-f="ca-${n}">+ ${esc(tx(net.nodes[n].name))}</button>`).join('')}</div>`,
      `${S.modal.id ? button(A('common.delete'), `data-act="del-chain" data-id="${S.modal.id}" data-f="m-del"`, 'danger') : ''}${cancel()}${submit(A('chains.save'))}`,
      'wide',
    );
  };
  act['ch-add'] = (id) => S.modal.draft.hops.push(id);
  act['ch-drop'] = (id) => S.modal.draft.hops.splice(S.modal.draft.hops.indexOf(id), 1);
  act['ch-up'] = (id) => {
    const h = S.modal.draft.hops;
    const i = h.indexOf(id);
    h.splice(i - 1, 0, h.splice(i, 1)[0]);
  };
  ctx.submit.chain = () => {
    const d = S.modal.draft;
    if (!d.name.trim()) return (S.modal.error = A('nodes.name_error'));
    if (d.hops.length < 2 || d.hops.length > 8) return (S.modal.error = A('chains.length_error'));
    const id = S.modal.id || `c${Date.now()}`;
    const old = net.chains[id];
    net.chains[id] = { name: old && d.name === tx(old.name) ? old.name : d.name.trim(), notes: d.notes, hops: d.hops };
    S.modal = null;
    ctx.reconnect();
    ctx.toast(A('chains.saved'));
  };

  act['edit-port'] = (id) => (S.modal = { kind: 'port', id });
  ctx.modals.port = () => {
    const p = S.ports.find((x) => x.id === S.modal.id);
    const v = S.modal.values || {};
    const routes = [['rules', A('ports.route_follow')], ['direct', A('ports.route_direct')], ...ctx.actions().filter((a) => /^(proxy|group|chain):/.test(a)).map((a) => [a, `${A('ports.route_fixed')} · ${actionLabel(a)}`])];
    return dialog(
      'port',
      A(p ? 'ports.editor_edit' : 'ports.editor_new'),
      `${S.modal.error ? `<p class="ed-error">${esc(S.modal.error)}</p>` : ''}
      ${field('name', A('ports.field_name'), v.name ?? (p ? tx(p.name) : ''), `placeholder="${esc(A('ports.name_placeholder'))}"`)}
      ${field('addr', A('ports.field_listen'), v.addr ?? (p?.addr || `127.0.0.1:${8770 + S.ports.length}`), `placeholder="${esc(A('ports.listen_placeholder'))}"`)}
      ${field('clients', A('ports.field_clients'), v.clients ?? (p?.clients || ''), `placeholder="${esc(A('ports.clients_placeholder'))}"`)}
      <div class="two">${pickOne('route', A('ports.field_route'), v.route ?? (p?.route || 'rules'), routes)}${pickOne('type', A('ports.type_title'), v.type ?? (p?.type || 'mixed'), [['mixed', A('ports.type_mixed')], ['http', A('ports.type_http')], ['socks', A('ports.type_socks')]])}</div>
      <p>${esc(A('ports.field_outbound_address'))}</p>
      <div class="chips-row">${Object.entries(net.nics).map(([id, n]) => check(`nic-${id}`, `${tx(n.name)} · ${n.ip}`, p?.nics?.includes(id))).join('')}</div>
      ${pickOne('spread', A('ports.nic_multi_hint'), p?.spread || 'failover', [['failover', A('ports.nic_stack')], ['lb', A('ports.nic_balance')], ['random', A('ports.nic_random')]])}
      ${check('auth', A('ports.auth_title'), p?.auth)}<p class="faint">${esc(A('ports.auth_note'))}</p>
      <div class="two">${field('user', A('ports.auth_user'), p?.user || '', 'autocomplete="off"')}${field('pass', A('ports.auth_password'), '', 'type="password" autocomplete="off"')}</div>
      ${check('on', A('ports.field_enabled'), p ? p.on : true)}`,
      `${cancel()}${submit(A('ports.save'))}`,
      'wide',
    );
  };
  ctx.submit.port = (v) => {
    const fail = (key) => {
      S.modal.values = v;
      S.modal.error = A(key);
    };
    const m = v.addr.trim().match(/^(\[[0-9a-f:.]+\]|[\d.]+):(\d+)$/i);
    const validHost = m && (m[1].startsWith('[') ? E.isIpv6(m[1]) && !/^\[(?:0*:)*0*\]$/.test(m[1]) : E.isIpv4(m[1]) && m[1] !== '0.0.0.0');
    if (!validHost || +m[2] < 1 || +m[2] > 65535) return fail('ports.err_invalid_addr');
    if (S.ports.some((x) => x.id !== S.modal.id && x.addr === v.addr.trim())) return fail('ports.err_dup_addr');
    const loop = /^127\.|^\[::1\]/.test(m[1]);
    if (loop && v.clients.trim()) return fail('ports.err_loopback_clients');
    if (!loop && !v.clients.trim()) return fail('ports.err_nonloopback_clients');
    const id = S.modal.id || `p${Date.now()}`;
    const old = S.ports.find((x) => x.id === id);
    const data = { name: old && v.name === tx(old.name) ? old.name : v.name.trim() || `${A('common.port')} ${m[2]}`, addr: v.addr.trim(), clients: v.clients, route: v.route, type: v.type, nics: Object.keys(net.nics).filter((n) => v[`nic-${n}`]), spread: v.spread, auth: !!v.auth, user: v.user, on: !!v.on };
    const save = () => {
      if (old) Object.assign(old, data);
      else S.ports.push({ id, custom: true, ...data });
      ctx.toast(A('ports.saved'));
    };
    S.modal = null;
    if (loop) save();
    else confirm(A('ports.confirm_nonloopback_title'), A('ports.confirm_nonloopback_msg'), A('ports.confirm_yes'), save, true);
  };

  /* ───── 快捷键 ───── */
  const KEYS = [
    ['k_global', [['Ctrl 1 … 9', 'k_pages'], ['Ctrl F   /', 'k_search'], ['?   F1', 'k_help'], ['Ctrl', 'k_hold'], ['Esc', 'k_escape']]],
    ['k_lists', [['↑ ↓', 'k_move'], ['Ctrl A', 'k_all'], ['Ctrl C', 'k_copy'], ['Space', 'k_tick'], ['Enter', 'k_open'], ['Ctrl ↑ ↓', 'k_order']]],
  ];
  act.keys = () => (S.modal = { kind: 'keys' });
  ctx.modals.keys = () => dialog('keys', A('desk.shortcuts'), KEYS.map(([title, rows]) => `<p class="faint">${esc(A(`desk.${title}`))}</p>${rows.map(([k, label]) => `<div class="keyrow"><span>${esc(A(`desk.${label}`))}</span><kbd>${k}</kbd></div>`).join('')}`).join(''), button(A('common.close'), 'data-act="close" data-f="m-close"'), 'wide');

  const PAGE_KEYS = ['overview', 'connections', 'rules', 'proxies', 'ports', 'engines', 'protection', 'tools', 'settings'];
  el.win.tabIndex = -1;
  el.win.addEventListener('mousedown', (ev) => {
    if (!ev.target.closest('input, select, textarea, button, [tabindex]:not([data-win])')) {
      ev.preventDefault();
      el.win.focus({ preventScroll: true });
    }
  });
  root.addEventListener('keydown', (ev) => {
    const typing = ev.target.matches('input:not([type="checkbox"]), select, textarea');
    const mod = ev.ctrlKey || ev.metaKey;
    const run = (f) => {
      ev.preventDefault();
      ev.stopPropagation();
      ctx.tour.stop();
      f();
      ctx.render();
    };
    if (ev.key === 'Escape' && S.menu) return run(() => (S.menu = null));
    if (mod && ev.key.toLowerCase() === 'f') {
      ev.preventDefault();
      el.search.focus();
      return;
    }
    if (typing) return;
    if (ev.key === '?' || ev.key === 'F1') return run(act.keys);
    if (ev.key === '/') {
      ev.preventDefault();
      el.search.focus();
      return;
    }
    if (mod && /^[1-9]$/.test(ev.key)) return run(() => ctx.go(PAGE_KEYS[+ev.key - 1]));
    if (S.page === 'connections') {
      const rows = qa('[data-pane] tr[data-act="sel"]').map((r) => +r.dataset.id);
      if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
        return run(() => {
          const i = rows.indexOf(S.sel);
          S.sel = rows[Math.max(0, Math.min(rows.length - 1, i < 0 ? 0 : i + (ev.key === 'ArrowDown' ? 1 : -1)))] ?? null;
        });
      }
      if (ev.key === ' ' && S.sel != null) return run(() => act.check(S.sel));
      if (mod && ev.key.toLowerCase() === 'a') return run(() => rows.forEach((id) => S.checked.add(id)));
      if (mod && ev.key.toLowerCase() === 'c') {
        const picked = S.conns.filter((c) => S.checked.has(c.id) || c.id === S.sel);
        if (picked.length) return run(() => act['copy-text'](picked.map((c) => `${c.flow.proc} ${c.flow.host}:${c.flow.port} ${actionLabel(c.action)}`).join('\n')));
      }
    }
    if (S.page === 'rules' && !S.editor && mod && ev.key.toLowerCase() === 'a') return run(() => qa('[data-rules] tr[data-row]').forEach((r) => S.checkedRules.add(r.dataset.row)));
  });
  // 全局快捷键只在焦点位于演示里时生效，不抢整页的按键。

  /* ───── 表格：分组行、排序、隐藏列、列宽 ───── */
  const num = (s) => {
    const m = s.trim().match(/^(?:<)?(\d+(?:\.\d+)?)(?:\s*(B|KiB|MiB|GiB)(?:\/s)?|\s*(?:ms|s|秒|次|hits))?$/i);
    return m ? +m[1] * ({ KiB: 1024, MiB: 1048576, GiB: 1073741824 }[m[2]] || 1) : null;
  };
  function sortRows(t) {
    const rule = S.sort[S.page];
    const heads = qa('thead th', t);
    heads.forEach((th, i) => th.setAttribute('aria-sort', rule && rule.index === i ? (rule.dir > 0 ? 'ascending' : 'descending') : 'none'));
    if (!rule || S.page === 'rules' || (S.page === 'connections' && S.view !== 'list')) return;
    const body = t.tBodies[0];
    const rows = [...body.rows].filter((r) => r.cells.length === heads.length);
    const value = (r) => r.cells[rule.index]?.textContent || '';
    rows.sort((a, b) => {
      const x = num(value(a));
      const y = num(value(b));
      return (x != null && y != null ? x - y : value(a).localeCompare(value(b))) * rule.dir;
    });
    rows.forEach((r) => body.appendChild(r));
  }
  function columns(t) {
    qa('thead th', t).forEach((th, i) => {
      const width = S.widths[S.page]?.[i];
      if (width) th.style.width = th.style.minWidth = `${width}px`;
      if (th.textContent.trim() && !th.querySelector('.edge')) th.insertAdjacentHTML('beforeend', `<span class="edge" data-col="${i}" title="${esc(A('desk.fit_tip'))}"></span>`);
      if (S.hidden_cols[`${S.page}:${i}`]) {
        for (const row of t.rows) if (row.cells.length > i && !row.matches('.group-row')) row.cells[i].style.display = 'none';
      }
    });
  }
  function groupRows() {
    const body = q('[data-rules]');
    if (!body) return;
    let last = '';
    for (const row of [...body.rows]) {
      const rule = rules.find((r) => r.id === row.dataset.row);
      const name = rule?.group ? tx(rule.group) : '';
      if (name && name !== last) {
        const mine = rules.filter((r) => r.group && tx(r.group) === name);
        const all = mine.every((r) => r.enabled);
        const head = document.createElement('tr');
        head.className = 'group-row';
        head.innerHTML = `<td colspan="${row.cells.length}"><button type="button" class="fold" data-act="fold" data-id="${esc(name)}" data-f="fd-${esc(name)}" aria-expanded="${!S.folded.has(name)}">${S.folded.has(name) ? '▸' : '▾'} ${esc(name)}</button><span class="badge">${mine.length}</span>${sw(all, A('rules.group_toggle_all'), `data-act="group-toggle" data-id="${esc(name)}" data-f="gt-${esc(name)}"`)}</td>`;
        body.insertBefore(head, row);
      }
      last = name;
      if (name && S.folded.has(name)) row.hidden = true;
    }
  }
  act.fold = (name) => (S.folded.has(name) ? S.folded.delete(name) : S.folded.add(name));
  act['group-toggle'] = (name) => {
    const mine = rules.filter((r) => r.group && tx(r.group) === name);
    const on = !mine.every((r) => r.enabled);
    mine.forEach((r) => (r.enabled = on));
    ctx.reconnect();
  };
  ctx.after.push(() => {
    qa('[data-pane] table.wt').forEach((t) => {
      if (!t.tHead) return;
      sortRows(t);
      columns(t);
    });
    if (S.page === 'rules') groupRows();
    if (S.page === 'engines' && !q('[data-tun]')) {
      const box = document.createElement('div');
      box.className = 'box';
      box.dataset.tun = '';
      box.innerHTML = `<h5>${esc(A('engines.tun_name'))}</h5><div class="ed-two"><label class="ed-field">${esc(A('engines.tun_name_label'))}<input class="winput" data-tun-key="name" data-f="tun-name" value="${esc(S.tun.name)}"></label><label class="ed-field">${esc(A('engines.tun_mtu_label'))}<input class="winput" data-tun-key="mtu" data-f="tun-mtu" value="${esc(S.tun.mtu)}" inputmode="numeric"></label></div>
        <div class="opt"><div><span>${esc(A('shell.ipv6_capture'))}</span><span class="faint">${esc(A('shell.ipv6_note'))}</span></div>${sw(S.tun.ipv6, A('shell.ipv6_capture'), 'data-act="tun-v6" data-f="tun-v6"')}</div>`;
      el.pane.appendChild(box);
    }
    if (S.page === 'settings') {
      const look = q('[data-sec="window"]');
      if (look && !q('[data-keys-card]')) look.insertAdjacentHTML('afterend', `<div class="set-card" data-keys-card>${icon('terminal')}<div class="grow"><span>${esc(A('desk.shortcuts'))}</span><span class="sub">${esc(A('desk.shortcuts_hint'))}</span></div>${button(A('desk.view_shortcuts'), 'data-act="keys" data-f="keys"')}</div>`);
    }
  });
  act['tun-v6'] = () => (S.tun.ipv6 = !S.tun.ipv6);
  root.addEventListener('change', (ev) => {
    const key = ev.target.dataset?.tunKey;
    if (!key) return;
    if (key === 'mtu' && !(+ev.target.value >= 576 && +ev.target.value <= 65535)) {
      ctx.toast(A('engines.tun_invalid_mtu'));
      ev.target.value = S.tun.mtu;
      return;
    }
    S.tun[key] = ev.target.value;
    ctx.toast(A('engines.saved'));
  });

  // 表头：单击排序，拖动右边缘改列宽，双击恢复。
  root.addEventListener('click', (ev) => {
    const th = ev.target.closest('.pane table.wt thead th');
    if (!th || ev.target.closest('select, input, button, .edge') || S.page === 'rules') return;
    const i = th.cellIndex;
    const now = S.sort[S.page];
    act.sort(`${i}|${now?.index === i ? (now.dir === -1 ? 1 : 0) : -1}`);
    ctx.render();
  });
  let resizing = null;
  root.addEventListener('pointerdown', (ev) => {
    const edge = ev.target.closest('.edge');
    if (!edge) return;
    ev.preventDefault();
    ev.stopPropagation();
    const th = edge.closest('th');
    resizing = { i: +edge.dataset.col, th, x: ev.clientX, w: th.offsetWidth, k: scale() || 1 };
  });
  window.addEventListener('pointermove', (ev) => {
    if (!resizing) return;
    const w = Math.max(48, resizing.w + (ev.clientX - resizing.x) / resizing.k);
    (S.widths[S.page] = S.widths[S.page] || {})[resizing.i] = w;
    resizing.th.style.width = resizing.th.style.minWidth = `${w}px`;
  });
  window.addEventListener('pointerup', () => (resizing = null));
  root.addEventListener('dblclick', (ev) => {
    const edge = ev.target.closest('.edge');
    if (edge) {
      delete S.widths[S.page]?.[+edge.dataset.col];
      return ctx.render();
    }
    if (ev.target.closest('button, input, select')) return;
    const row = ev.target.closest('tr[data-row]');
    const node = ev.target.closest('[data-node]');
    if (row) openEditor(rules.find((r) => r.id === row.dataset.row), row.dataset.row);
    else if (node) act['edit-node'](node.dataset.node);
    else return;
    ctx.render();
  });

  ctx.busy.push(() => !!(S.menu || resizing || (S.editor && S.page === 'rules')));
  ctx.leave.push(() => {
    S.menu = null;
    // 换页时保留草稿，回到规则页继续编辑。
  });
});
