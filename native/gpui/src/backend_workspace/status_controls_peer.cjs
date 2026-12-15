// Stdio-only fixture for status_controls_tests.rs. It owns no runtime or files.
const assert = require('node:assert/strict');
const fs = require('node:fs');

function read(n) {
  const buf = Buffer.alloc(n);
  for (let i = 0; i < n;) {
    const count = fs.readSync(0, buf, i, n - i);
    if (!count) process.exit(1);
    i += count;
  }
  return buf;
}
function write(value) {
  const body = Buffer.from(JSON.stringify(value));
  const head = Buffer.alloc(4);
  head.writeUInt32BE(body.length);
  fs.writeSync(1, head);
  fs.writeSync(1, body);
}
function reply({ id }, value) {
  write({ kind: 'response', id, ok: true, value });
}

const models = ['one', 'two'].map(id => ({ provider: 'p', id, transport: 'api', visible: true }));
const operations = ['snapshot', 'setModel', 'snapshot', 'snapshot'];
let selected = models[0];
let scope;
let held;
let count = 0;
let started = false;
function request(frame) {
  const { method, params } = frame;
  switch (method) {
    case 'session.list': return reply(frame, []);
    case 'conversation.select': return reply(frame, { phase: 'accepted', target: params.target });
    case 'project.trust.get': return reply(frame, { cwd: params.cwd, decision: 'trusted', requiresTrust: false, source: 'not-required' });
    case 'permission.policy.get': {
      const rules = Object.fromEntries(['read', 'write', 'shell', 'network', 'external'].map(key => [key, 'ask']));
      return reply(frame, { cwd: params.cwd, source: 'default', rules });
    }
    case 'conversation.start': {
      assert(!started);
      started = true;
      scope = params.target;
      const sessionFile = `${scope.cwd}/fixture.jsonl`;
      return reply(frame, { phase: 'accepted', target: scope,
        info: { sessionFile, sessionId: 'fixture', messageCount: 0, pendingMessageCount: 0,
          isStreaming: false, isCompacting: false, liveState: { cwd: scope.cwd, sessionPath: sessionFile, backendId: 'backend-a', revision: 0 } } });
    }
    case 'business.request': {
      assert(!held);
      const { args, ...envelope } = params;
      assert.equal(envelope.domain, 'models');
      assert.equal(envelope.operation, operations[count++]);
      assert.deepEqual(envelope.target, scope);
      if (envelope.operation === 'setModel') {
        assert.deepEqual(args, { backendId: 'backend-a', provider: 'p', id: 'two', transport: 'api' });
        selected = models[1];
      }
      const payload = { availability: 'available', backendId: 'backend-a',
        catalogAvailability: 'unavailable', catalog: null, models, selected, thinking: 'off', thinkingLevels: ['off', 'high'],
        pagination: { snapshotId: `snapshot-${count}`, provider: null, providerOffset: 0, modelOffset: 0,
          modelTotal: 2, runtimeModelTotal: 2, catalogModelTotal: 0, subagentModelTotal: 0, pageSize: 2 } };
      held = count === 3
        ? () => write({ kind: 'response', id: frame.id, ok: false, error: 'fixture snapshot failed' })
        : () => reply(frame, { ...envelope, payload });
      return;
    }
    case 'control.status': {
      assert(held);
      held();
      held = undefined;
      return reply(frame, null);
    }
    default: throw new Error(`unexpected request: ${method}`);
  }
}

for (;;) {
  const frame = JSON.parse(read(read(4).readUInt32BE()));
  switch (frame.kind) {
    case 'desktop-hello':
      write(frame);
      write({ kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] });
      break;
    case 'desktop-accept': write({ kind: 'ready', agentEnabled: true }); break;
    case 'request': request(frame); break;
    case 'shutdown':
      assert.equal(count, operations.length);
      assert(!held);
      write({ kind: 'stopped' });
      process.exit(0);
    default: throw new Error(`unexpected frame: ${frame.kind}`);
  }
}
