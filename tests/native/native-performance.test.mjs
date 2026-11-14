import test from 'node:test';
import assert from 'node:assert/strict';
import { parseProcStat, parseSmapsRollup, createPerformanceCollector, summarizeSamples, compareConditions, projectMark, writeNewReport } from '../../scripts/native-performance.mjs';
import { runPerformanceCli } from '../../scripts/native-performance-cli.mjs';

const metadata = {
  sourceSnapshot: 'sha256:source', dataHash: 'sha256:data', fontsHash: 'sha256:fonts',
  motion: 'enabled', compositor: 'fixture', gpu: 'fixture', driver: 'fixture',
  hardwareSoftware: 'software', machineId: 'fixture-machine', os: 'linux-fixture',
  cacheCondition: 'app-cold-os-cache-unknown', clockDomain: 'fixture-clock',
  frontend: 'gpui', scope: 'business', windowSize: [1280, 820], scale: 1,
};
function stat(pid, ppid, starttime, ticks = 10, comm = 'node (fixture) worker') {
  const fields = Array(22).fill('0');
  fields[0] = String(ppid); fields[10] = String(ticks); fields[11] = '2'; fields[18] = String(starttime);
  return `${pid} (${comm}) S ${fields.join(' ')}\n`;
}
function fixture() {
  const files = new Map([
    ['/proc/10/stat', stat(10, 1, 100)], ['/proc/11/stat', stat(11, 10, 101)],
    ['/proc/10/smaps_rollup', 'Rss: 100 kB\nPss: 60 kB\n'],
    ['/proc/11/smaps_rollup', 'Rss: 100 kB\nPss: 40 kB\n'],
  ]);
  const denied = new Map(), calls = [], outputs = new Map();
  let now = 0;
  const fail = code => Object.assign(new Error('private error text'), { code });
  const read = path => {
    calls.push(['read', path]); if (denied.has(path)) throw fail(denied.get(path));
    if (!files.has(path)) throw fail('ENOENT'); return files.get(path);
  };
  const fs = {
    async readFile(path) { return read(path); },
    async readdir(path) {
      calls.push(['readdir', path]); if (denied.has(path)) throw fail(denied.get(path));
      return [...new Set([...files.keys()].filter(p => /^\/proc\/\d+\/stat$/.test(p)).map(p => p.split('/')[2]))];
    },
    async open(path, mode, permissions) {
      calls.push(['open', path, mode, permissions]);
      if (mode === 'wx') {
        if (outputs.has(path)) throw fail('EEXIST'); outputs.set(path, '');
        return { async writeFile(body) { outputs.set(path, body); }, async close() {} };
      }
      const initial = parseProcStat(read(path));
      return {
        async read(buffer, offset, length, position) {
          assert.equal(position, 0);
          const current = read(path);
          if (parseProcStat(current).starttime !== initial.starttime) throw fail('ESRCH');
          const bytes = Buffer.from(current); bytes.copy(buffer, offset, 0, length);
          return { bytesRead: Math.min(length, bytes.length) };
        },
        async close() { calls.push(['close', path]); },
      };
    },
  };
  const options = { fs, clock: () => now++, root: { pid: 10, starttime: '100' }, caseId: 'idle', metadata, declaredRoles: [{ pid: 10, starttime: '100', role: 'root' }, { pid: 11, starttime: '101', role: 'sdk' }], clkTck: { value: 100, source: 'fixture-fact' } };
  return { fs, files, denied, calls, outputs, options, advance(ms) { now += ms; } };
}

test('stat parser handles spaces and nested/closing parentheses without retaining comm', () => {
  assert.deepEqual(parseProcStat(stat(10, 1, '90071992547409930', 14, 'a ) b (( c)')), { pid: 10, ppid: 1, starttime: '90071992547409930', cpuTicks: '16' });
  assert.throws(() => parseProcStat('invalid'));
  assert.throws(() => parseProcStat('10 (x) S 1'));
});

test('failed collector close retains one original attempt across repeated calls', async () => {
  const f = fixture(), open = f.fs.open;
  let closes = 0;
  f.fs.open = async (...args) => ({ ...await open(...args), async close() { closes++; throw new Error('unknown'); } });
  const c = createPerformanceCollector(f.options); await c.sample();
  const first = c.close(); assert.equal(c.close(), first);
  assert.ok((await first).every(row => row.state === 'unknown'));
  assert.equal(c.close(), first); assert.equal(closes, 2);
});

test('construction and report are inert; metadata whitelist drops payloads', () => {
  const f = fixture();
  const c = createPerformanceCollector({ ...f.options, metadata: { ...metadata, argv: ['secret'], env: { TOKEN: 'secret' }, body: 'secret' } });
  assert.deepEqual(f.calls, []);
  assert.equal(c.report().markStatus.firstVisible, 'pending');
  assert.equal(c.report().metadata.argv, undefined);
  assert.equal(c.report().samples.length, 0);
  assert.throws(() => createPerformanceCollector({ ...f.options, root: { pid: 10 } }));
  assert.throws(() => createPerformanceCollector({ ...f.options, metadata: { ...metadata, sourceSnapshot: undefined } }));
});

test('held tree captures PSS separately from RSS and CPU with finite observed window', async () => {
  const f = fixture(), c = createPerformanceCollector(f.options);
  const a = await c.sample();
  assert.equal(a.treePssKiB.value, 100);
  assert.equal(a.rssAggregation, 'notSummedSharedPages');
  assert.equal(a.processes[1].role, 'sdk');
  assert.equal(a.processes[0].cpu.state, 'unknown');
  f.advance(1000); f.files.set('/proc/10/stat', stat(10, 1, 100, 110));
  const b = await c.sample();
  assert.equal(b.processes[0].cpu.deltaTicks, '100');
  assert.equal(b.processes[0].cpu.clkTck.value, 100);
  assert.ok(b.processes[0].cpu.elapsedMs >= 1000);
  assert.equal(b.gpuVram.state, 'unknown');
  assert.equal(c.report().releaseState, 'notInferred');
  await c.close();
  await assert.rejects(c.sample(), /closed/);
});

test('missing PSS and permission failures retain per-process unknown/missing; no zero substitution', async () => {
  assert.equal(parseSmapsRollup('Rss: 8 kB\n').pssKiB.state, 'missing');
  const f = fixture(), c = createPerformanceCollector(f.options);
  f.files.set('/proc/10/smaps_rollup', 'Rss: 8 kB\n');
  f.denied.set('/proc/11/smaps_rollup', 'EACCES');
  const s = await c.sample();
  assert.equal(s.treePssKiB.state, 'unknown');
  assert.deepEqual(s.processes[0].pssKiB, { state: 'missing', reason: 'fieldMissing' });
  assert.deepEqual(s.processes[1].pssKiB, { state: 'unknown', reason: 'EACCES' });
  assert.ok(!JSON.stringify(s).includes('private error text'));
  await c.close();
});

test('PID reuse and descendant parent changes never adopt the replacement source', async () => {
  const f = fixture(), c = createPerformanceCollector(f.options);
  await c.sample(); f.files.set('/proc/11/stat', stat(11, 10, 999));
  let s = await c.sample();
  assert.equal(s.processes.find(p => p.pid === 11).starttime, '101');
  assert.equal(s.processes.find(p => p.pid === 11).identity.state, 'unknown');
  f.files.set('/proc/11/stat', stat(11, 1, 101));
  s = await c.sample();
  assert.equal(s.processes.find(p => p.pid === 11).identity.state, 'unknown');
  f.files.set('/proc/10/stat', stat(10, 1, 999));
  s = await c.sample(); assert.equal(s.rootObservation, 'unknownRootIdentity');
  assert.equal(s.treePssKiB.state, 'unknown');
  await c.close();
});

test('root disappearance is an observation only; prior descendants stay unknown', async () => {
  const f = fixture(), c = createPerformanceCollector(f.options);
  await c.sample(); f.files.delete('/proc/10/stat');
  const s = await c.sample();
  assert.equal(s.rootObservation, 'observedNoRoot');
  assert.equal(s.treePssKiB.state, 'unknown');
  assert.equal(s.processes.find(p => p.pid === 11).identity.state, 'unknown');
  assert.equal(c.report().releaseState, 'notInferred');
  await c.close();
});

test('census permission and generic read errors never imply no root', async () => {
  const f = fixture(), c = createPerformanceCollector(f.options);
  f.denied.set('/proc/10/stat', 'EACCES');
  let s = await c.sample(); assert.equal(s.rootObservation, 'unknownRoot');
  f.denied.clear(); f.denied.set('/proc', 'EIO');
  s = await c.sample(); assert.equal(s.rootObservation, 'unknownRoot');
  assert.equal(s.issues[0].reason, 'readError');
  await c.close();
});

test('CPU remains unknown without explicit CLK_TCK fact', async () => {
  const f = fixture(), c = createPerformanceCollector({ ...f.options, clkTck: undefined });
  await c.sample(); f.advance(1000);
  const s = await c.sample(); assert.equal(s.processes[0].cpu.reason, 'CLK_TCKMissing');
  await c.close();
});

test('percentiles retain actual samples and window; empty is pending', () => {
  const window = { startMs: 0, endMs: 100 };
  assert.equal(summarizeSamples([], window).p95, null);
  assert.equal(summarizeSamples([], window).state, 'pending');
  const s = summarizeSamples(Array.from({ length: 100 }, (_, i) => i + 1), window);
  assert.equal(s.p95, 95); assert.equal(s.p99, 99); assert.equal(s.count, 100);
  assert.throws(() => summarizeSamples([NaN], window));
  assert.throws(() => summarizeSamples([1], { startMs: 0, endMs: Infinity }));
});

test('same-case comparison qualifies equivalent scope and reports route/geometry differences', () => {
  const a = { caseId: 'idle', metadata };
  const b = { caseId: 'idle', metadata: { ...metadata, frontend: 'electron', sourceSnapshot: 'sha256:baseline' } };
  assert.equal(compareConditions(a, b).state, 'qualified');
  for (const change of [{ fontsHash: 'other' }, { windowSize: [800, 600] }, { hardwareSoftware: 'hardware' }, { scope: 'prototype' }]) {
    assert.equal(compareConditions(a, { ...b, metadata: { ...b.metadata, ...change } }).state, 'notComparable');
  }
  assert.equal(compareConditions(a, { ...b, caseId: 'other' }).state, 'notComparable');
});

test('presentation/interaction marks have separate typed sources; receipts are metadata only', () => {
  const f = fixture(), c = createPerformanceCollector(f.options);
  const m = { kind: 'firstVisible', source: 'presentationFeedback', caseId: 'idle', clockDomain: 'fixture-clock', atMs: 10, capturedAtMs: 11, receiptId: 'frame-1' };
  c.addMark(m);
  assert.equal(c.report().markStatus.firstInteractive, 'pending');
  assert.throws(() => projectMark({ ...m, source: 'processSpawn' }, 'idle', 'fixture-clock'));
  assert.throws(() => c.addMark({ ...m, kind: 'firstInteractive', source: 'protocolReceipt' }));
  assert.throws(() => c.addMark({ ...m, clockDomain: 'other' }));
  c.addReceipt({ kind: 'gpuAllocator', caseId: 'idle', capturedAtMs: 12, state: 'observed', source: 'allocator', receiptId: 'receipt-1', unit: 'bytes', value: 42, body: 'private' });
  assert.equal(c.report().receipts[0].value, 42);
  assert.equal(c.report().receipts[0].body, undefined);
});

test('new report uses wx and restrictive mode, preserving an existing output', async () => {
  const f = fixture();
  await writeNewReport(f.fs, 'new.json', { schema: 'fixture' });
  const original = f.outputs.get('new.json');
  await assert.rejects(writeNewReport(f.fs, 'new.json', { schema: 'replacement' }), { code: 'EEXIST' });
  assert.equal(f.outputs.get('new.json'), original);
  assert.ok(f.calls.some(c => c[0] === 'open' && c[2] === 'wx' && c[3] === 0o600));
});

test('CLI injected fixtures require explicit PID/case/config and do not inspect argv/env', async () => {
  const f = fixture();
  f.files.set('config.json', JSON.stringify({ caseId: 'idle', root: f.options.root, metadata, declaredRoles: f.options.declaredRoles }));
  const report = await runPerformanceCli(['--pid', '10', '--case', 'idle', '--config', 'config.json', '--output', 'report.json', '--samples', '1', '--interval-ms', '1'], { fs: f.fs, clock: f.options.clock, sleep: async () => {} });
  assert.equal(report.samples.length, 1);
  assert.ok(f.outputs.has('report.json'));
  assert.ok(f.calls.every(call => !String(call[1]).includes('cmdline') && !String(call[1]).includes('environ')));
  await assert.rejects(runPerformanceCli([], { fs: f.fs }), /explicit/);
});
