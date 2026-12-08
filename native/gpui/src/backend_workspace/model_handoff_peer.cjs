// Stdio-only peer. Barriers choose which real wire response Rust receives first.
const assert = require('node:assert/strict');
const fs = require('node:fs');
function read(n) {
  const b = Buffer.alloc(n);
  for (let i = 0; i < n;) {
    const count = fs.readSync(0, b, i, n - i);
    if (!count) process.exit(1);
    i += count;
  }
  return b;
}
function write(value) {
  const b = Buffer.from(JSON.stringify(value));
  const head = Buffer.alloc(4);
  head.writeUInt32BE(b.length);
  fs.writeSync(1, head);
  fs.writeSync(1, b);
}
const ok = (f, value) => write({ kind: 'response', id: f.id, ok: true, value });
const fail = f => write({ kind: 'response', id: f.id, ok: false, error: 'fixture-not-available' });
const models = ['one', 'two', 'three'].map(id => ({ provider: 'p', id, transport: 'api', visible: true }));
let original, bound, renewed, send, apply, renewal;
let calls = 0, barriers = 0;
let selected = models[0];
function request(f) {
  const p = f.params;
  switch (f.method) {
    case 'session.list': return ok(f, []);
    case 'session.state': case 'session.history.page': return fail(f);
    case 'project.trust.get': return ok(f, { cwd: p.cwd, decision: 'trusted', requiresTrust: false, source: 'not-required' });
    case 'permission.policy.get': return ok(f, { cwd: p.cwd, source: 'default', rules:
      Object.fromEntries(['read', 'write', 'shell', 'network', 'external'].map(k => [k, 'ask'])) });
    case 'conversation.select': {
      original ??= p.target;
      const ack = () => ok(f, { phase: 'accepted', target: p.target });
      if (p.target.sessionPath === null) return ack();
      assert.notEqual(ordering, 'switch');
      assert(bound && !apply && !renewed);
      renewed = p.target;
      assert.deepEqual(renewed, { ...bound, selectionRevision: original.selectionRevision + 1 });
      renewal = ack;
      return;
    }
    case 'conversation.send': {
      assert.deepEqual(p.target, original);
      bound = { ...original, sessionPath: `${original.cwd}/sdk.jsonl`, sessionId: 'sdk' };
      send = () => ok(f, { phase: 'accepted', target: bound, info: {
        sessionFile: bound.sessionPath, sessionId: bound.sessionId, isStreaming: true, messageCount: 0,
        liveState: { backendId: 'backend-a', cwd: bound.cwd, sessionPath: bound.sessionPath, revision: 1, events: [] }
      } });
      return;
    }
    case 'business.request': {
      const { args, ...envelope } = p;
      const n = ++calls;
      assert.equal(envelope.domain, 'models');
      assert.equal(envelope.operation, n === 1 ? 'snapshot' : 'setModel');
      assert.deepEqual(envelope.target, n < 3 ? original : renewed);
      assert(n <= 3);
      if (n > 1) {
        assert.deepEqual(args, { backendId: 'backend-a', provider: 'p', id: models[n - 1].id, transport: 'api' });
        selected = models[n - 1];
      }
      const report = () => ok(f, { ...envelope, payload: { availability: 'available', backendId: 'backend-a',
        catalogAvailability: 'unavailable', catalog: null, models, selected, thinking: 'off', thinkingLevels: ['off', 'high'],
        pagination: { snapshotId: `snapshot-${n}`, provider: null, providerOffset: 0, modelOffset: 0,
          modelTotal: 3, runtimeModelTotal: 3, catalogModelTotal: 0, subagentModelTotal: 0, pageSize: 3 } } });
      if (n === 2) { assert(!apply); apply = report; return; }
      return report();
    }
    case 'control.status': {
      const n = ++barriers;
      if (n === 1 && ordering !== 'model-first' || n === 2 && ordering === 'model-first') { send(); send = null; }
      else if (n <= 2) { apply(); apply = null; }
      else { renewal(); renewal = null; }
      return ok(f, null);
    }
    default: throw new Error(`unexpected request: ${f.method}`);
  }
}
for (;;) {
  const f = JSON.parse(read(read(4).readUInt32BE()));
  switch (f.kind) {
    case 'desktop-hello':
      write(f);
      write({ kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] });
      break;
    case 'desktop-accept': write({ kind: 'ready', agentEnabled: true }); break;
    case 'request': request(f); break;
    case 'shutdown':
      assert.equal(calls, ordering === 'switch' ? 2 : 3);
      assert(!send && !apply && !renewal);
      write({ kind: 'stopped' });
      process.exit(0);
    default: throw new Error(`unexpected frame: ${f.kind}`);
  }
}
