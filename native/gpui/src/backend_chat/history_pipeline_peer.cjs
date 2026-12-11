// Synthetic stdio peer only: no production service, SDK, auth or profile.
const fs = require('node:fs');
const assert = require('node:assert/strict');
const path = require('node:path');
const root = __dirname;
const scenario = fs.readFileSync(path.join(root, 'case'), 'utf8');
const began = performance.now();
const stats = { pages: 0, indices: 0, frames: 0, bytes: 0, timeline: [] };
const stamp = what => stats.timeline.push([what, performance.now() - began]);
const total = 36000, pageSize = 256;
const snapshotId = 'history-11111111-1111-4111-8111-111111111111';
const large = scenario === 'pipeline-large';
const payload = large ? ' mixed history payload '.repeat(373) : '';
const preview = 'tool output line\\\"\n'.repeat((large ? 1024 : 128) * 1024);
const rows = Array.from({length: total}, (_, i) => {
  const turn = Math.floor(i / 3), call = 'call-' + turn;
  const message = i % 3 === 0 ? {role: 'user', content: 'user turn ' + turn + payload} :
    i % 3 === 1 ? {role: 'assistant', content: [{type: 'text', text: 'assistant ' + turn + payload},
      {type: 'toolCall', id: call, name: 'read', arguments: {path: '/fixture/source'}}]} :
      {role: 'toolResult', toolCallId: call, toolName: 'read', isError: false, content: [],
        _pionToolOutput: {version: 1, text: i === total - 1 ? preview : 'small output ' + turn, omitted: false}};
  return {type: 'message', id: 'sdk-' + i, message};
});
stamp('rows-created');
function physical(frame) {
  const body = Buffer.from(JSON.stringify(frame)), header = Buffer.alloc(4);
  assert(body.length <= 1024 * 1024);
  header.writeUInt32BE(body.length);
  const bytes = Buffer.concat([header, body]);
  let offset = 0;
  while (offset < bytes.length) offset += fs.writeSync(1, bytes, offset);
  stats.frames++; stats.bytes += bytes.length;
}
function send(frame) {
  const text = JSON.stringify(frame);
  if (Buffer.byteLength(text) <= 900000) return physical(frame);
  for (let offset = 0, sequence = 0; offset < text.length; sequence++) {
    const end = Math.min(text.length, offset + 180000);
    physical({kind: 'response-chunk', id: frame.id, sequence, done: end === text.length, data: text.slice(offset, end)});
    offset = end;
  }
}
function reply(request, value) { send({kind: 'response', id: request.id, ok: true, value}); }
let buffer = Buffer.alloc(0), stopped = false;
function receive(request) {
  if (request.kind === 'desktop-hello') {
    send(request); send({kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control']}); return;
  }
  if (request.kind === 'desktop-accept') { send({kind: 'ready', agentEnabled: false, readOnly: true}); return; }
  if (request.kind === 'shutdown') {
    stamp('shutdown'); fs.writeFileSync(path.join(root, 'stats.json'), JSON.stringify(stats));
    stopped = true; send({kind: 'stopped'}); return;
  }
  assert.equal(request.kind, 'request');
  const p = request.params;
  if (request.method === 'session.history.index') {
    stats.indices++;
    if (scenario === 'pipeline-index-error') {
      stamp('index-error'); send({kind: 'response', id: request.id, ok: false, error: 'fixture-index-error'}); return;
    }
    const landmarks = rows.filter((_, i) => i % 3 === 0);
    const start = p.cursor, end = Math.min(landmarks.length, start + p.limit);
    reply(request, {target: p.target, sourceRevision: 'pipeline-frozen',
      index: {sessionPath: p.target.sessionPath, totalEntries: total, leafId: rows.at(-1).id,
        landmarks: landmarks.slice(start, end).map((row, i) => ({entryId: row.id, entryIndex: (start + i) * 3,
          ordinal: start + i + 1, snippet: row.message.content.slice(0, 120)}))}, indexPage: {start, end, total: landmarks.length}});
    stamp('index-written-' + end); return;
  }
  assert.equal(request.method, 'session.history.page');
  stats.pages++;
  const context = p.context === true;
  const offset = context ? 0 : p.transfer.offset;
  const next = context ? 0 : Math.min(total, offset + pageSize);
  const entries = context ? rows.slice(-3) : rows.slice(offset, next);
  stamp(context ? 'context-request' : 'body-request-' + offset);
  reply(request, {target: p.target, sourceRevision: 'pipeline-frozen', ...(context ? {context: true} : {}),
    transfer: {snapshotId, baseRevision: null, prefix: 0, offset, next, total, done: next === total},
    page: {entries, toolResults: [], start: offset, end: context ? entries.length : next,
      total: context ? entries.length : total, leafId: rows.at(-1).id, mode: 'build'}});
  stamp(context ? 'context-written' : 'body-written-' + next);
  // Real final write has returned before reporting this timestamp.
  fs.writeFileSync(path.join(root, 'progress.json'), JSON.stringify(stats));
}
process.stdin.on('data', data => {
  buffer = Buffer.concat([buffer, data]);
  while (buffer.length >= 4) {
    const end = 4 + buffer.readUInt32BE(0);
    if (buffer.length < end) break;
    const request = JSON.parse(buffer.subarray(4, end)); buffer = buffer.subarray(end);
    assert(!stopped); receive(request);
  }
  if (stopped) { assert.equal(buffer.length, 0); process.stdout.end(); process.stdin.destroy(); }
});
process.stdin.on('end', () => assert(stopped, 'EOF before shutdown'));
