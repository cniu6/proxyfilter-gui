// node --test site/test/
const test = require('node:test');
const assert = require('node:assert');
const E = require('../js/engine.js');

const rule = (extra) => ({ procs: '', hosts: '', ports: '', proto: 'any', enabled: true, action: 'block', ...extra });
const conn = (extra) => ({ proc: 'browser', host: 'a.example.com', ip: '203.0.113.5', port: 443, proto: 'tcp', ...extra });
const net = {
  nodes: { a: { up: false, udp: true }, b: { up: true, udp: false } },
  groups: { g: { mode: 'failover', members: ['a', 'b'] } },
  chains: { c: { hops: ['b', 'b'] } },
  nics: { n: { up: false } },
};

test('first enabled matching rule wins, otherwise the default action', () => {
  const rules = [rule({ enabled: false }), rule({ procs: 'browser', action: 'proxy:b' }), rule({ action: 'block' })];
  assert.strictEqual(E.match(rules, 'direct', conn()).action, 'proxy:b');
  assert.strictEqual(E.match([], 'direct', conn()).action, 'direct');
});

test('fields are ANDed, items inside a field are ORed', () => {
  const r = rule({ procs: 'chat; brow*', ports: '80; 400-500' });
  assert.ok(E.ruleMatches(r, conn()));
  assert.ok(!E.ruleMatches(r, conn({ port: 8080 })));
  assert.ok(!E.ruleMatches(r, conn({ proc: 'game' })));
});

test('domain and address forms', () => {
  assert.ok(E.hostMatches('*.example.com', conn({ host: 'example.com' })));
  assert.ok(E.hostMatches('.example.com', conn()));
  assert.ok(!E.hostMatches('*.example.org', conn({ host: 'badexample.org' })));
  assert.ok(E.hostMatches('*ample*', conn()));
  assert.ok(E.hostMatches('192.168.0.0/16', conn({ host: '192.168.1.1', ip: '' })));
  assert.ok(E.hostMatches('10.0.0.1-10.0.0.9', conn({ ip: '10.0.0.5' })));
  assert.ok(E.hostMatches('203.0.*.*', conn()));
});

test('a UDP override only applies to UDP', () => {
  const rules = [rule({ action: 'proxy:b', udp: 'block' })];
  assert.strictEqual(E.match(rules, 'direct', conn()).action, 'proxy:b');
  assert.strictEqual(E.match(rules, 'direct', conn({ proto: 'udp' })).action, 'block');
});

test('a failing outlet never falls back to direct', () => {
  for (const [action, reason] of [['proxy:a', 'node-down'], ['nic:n', 'nic-missing'], ['proxy:zz', 'missing']]) {
    const out = E.resolve(action, net, conn(), {});
    assert.strictEqual(out.ok, false);
    assert.strictEqual(out.reason, reason);
    assert.notStrictEqual(out.kind, 'direct');
  }
});

test('failover, chains and UDP limits', () => {
  assert.deepStrictEqual(E.resolve('group:g', net, conn(), {}).path, ['b']);
  assert.strictEqual(E.resolve('proxy:b', net, conn({ proto: 'udp' }), {}).reason, 'udp-unsupported');
  assert.strictEqual(E.resolve('chain:c', net, conn({ proto: 'udp' }), {}).reason, 'chain-no-udp');
  assert.strictEqual(E.resolve('direct', net, conn({ proto: 'udp' }), { quic: 'drop' }).reason, 'quic-dropped');
  assert.strictEqual(E.resolve('direct', net, conn({ proto: 'udp', port: 53 }), { udp: 'block' }).reason, 'udp-blocked');
});

test('a group picks by its mode', () => {
  const n = { nodes: { a: { up: true, ms: 90 }, b: { up: true, ms: 40 }, c: { up: false, ms: 10 } } };
  const group = { members: ['a', 'b', 'c'], selected: 'c' };
  assert.strictEqual(E.pickMember({ ...group, mode: 'failover' }, n), 'a');
  assert.strictEqual(E.pickMember({ ...group, mode: 'fastest' }, n), 'b');
  assert.strictEqual(E.pickMember({ ...group, mode: 'manual' }, n), 'c');
});

test('explain names the first failing field and stops at the first hit', () => {
  const rules = [rule({ enabled: false }), rule({ procs: 'chat' }), rule({ ports: '80' }), rule({ proto: 'udp' }), rule({ hosts: 'b.example.com' }), rule({}), rule({})];
  assert.deepStrictEqual(E.explain(rules, conn()), ['disabled', 'proc', 'port', 'proto', 'host', 'hit', 'after']);
});
