// Explicit, read-only evidence collector. Import and construction perform no I/O.
const token = (value, name) => {
  if (typeof value !== 'string' || !/^[A-Za-z0-9_.:+/-]{1,160}$/.test(value)) throw new Error(`invalid ${name}`);
  return value;
};
const positive = (v) => Number.isSafeInteger(v) && v > 0;
const unknown = (reason) => ({ state: 'unknown', reason });
const errorState = (error) => ({ state: error?.code === 'ENOENT' || error?.code === 'ESRCH' ? 'missing' : 'unknown', reason: ['ENOENT', 'ESRCH', 'EACCES', 'EPERM'].includes(error?.code) ? error.code : 'readError' });
const observed = (value) => ({ state: 'observed', value });

export function parseProcStat(text) {
  // comm may contain spaces and parentheses, including closing parentheses.
  const match = /^(\d+) \([\s\S]*\) ([A-Za-z]) (.*)\s*$/.exec(text.trim());
  if (!match) throw new Error('invalid stat');
  const fields = match[3].trim().split(/\s+/);
  const integer = (s) => { if (!/^\d+$/.test(s ?? '')) throw new Error('invalid stat integer'); return BigInt(s); };
  const pid = Number(match[1]), ppid = Number(integer(fields[0]));
  if (!positive(pid) || !Number.isSafeInteger(ppid)) throw new Error('invalid pid');
  return { pid, ppid, starttime: integer(fields[18]).toString(), cpuTicks: (integer(fields[10]) + integer(fields[11])).toString() };
}

export function parseSmapsRollup(text) {
  const metric = (key) => {
    const m = new RegExp(`^${key}:\\s+(\\d+) kB\\s*$`, 'm').exec(text);
    if (!m) return { state: 'missing', reason: 'fieldMissing' };
    const n = Number(m[1]);
    return Number.isSafeInteger(n) ? observed(n) : unknown('overflow');
  };
  return { pssKiB: metric('Pss'), rssKiB: metric('Rss') };
}

export function validateMetadata(input) {
  const result = {};
  for (const k of ['sourceSnapshot', 'dataHash', 'fontsHash', 'motion', 'compositor', 'gpu', 'driver', 'hardwareSoftware', 'machineId', 'os', 'cacheCondition', 'clockDomain']) result[k] = token(input?.[k], k);
  if (!['gpui', 'electron'].includes(input?.frontend) || !['prototype', 'component', 'business'].includes(input?.scope)) throw new Error('invalid frontend/scope');
  result.frontend = input.frontend; result.scope = input.scope;
  if (!Array.isArray(input.windowSize) || input.windowSize.length !== 2 || !input.windowSize.every(positive) || !Number.isFinite(input.scale) || input.scale <= 0) throw new Error('invalid geometry');
  result.windowSize = [...input.windowSize]; result.scale = input.scale;
  return result; // Whitelist: never copy argv, environment, content or arbitrary fields.
}

export function compareConditions(a, b) {
  const left = validateMetadata(a.metadata), right = validateMetadata(b.metadata);
  const keys = Object.keys(left).filter(k => !['frontend', 'sourceSnapshot'].includes(k));
  const differences = keys.filter(k => JSON.stringify(left[k]) !== JSON.stringify(right[k]));
  if (a.caseId !== b.caseId) differences.push('caseId');
  return { state: differences.length ? 'notComparable' : 'qualified', differences, limitation: 'observationsOnly; no performance acceptance verdict' };
}

export function summarizeSamples(values, window) {
  if (!window || !Number.isFinite(window.startMs) || !Number.isFinite(window.endMs) || window.endMs <= window.startMs) throw new Error('finite window required');
  if (!Array.isArray(values) || values.some(v => !Number.isFinite(v) || v < 0)) throw new Error('invalid samples');
  const sorted = [...values].sort((a, b) => a - b);
  return { state: sorted.length ? 'observed' : 'pending', count: sorted.length, window: { startMs: window.startMs, endMs: window.endMs }, method: 'nearest-rank', p95: sorted.length ? sorted[Math.ceil(sorted.length * .95) - 1] : null, p99: sorted.length ? sorted[Math.ceil(sorted.length * .99) - 1] : null, samples: [...values], scope: 'supplied finite window only' };
}

const markKinds = ['coldStart', 'warmStart', 'firstVisible', 'firstInteractive', 'handshake', 'backendReady', 'modelRequest', 'modelResponse'];
export function projectMark(mark, caseId, clockDomain) {
  if (!markKinds.includes(mark.kind) || mark.caseId !== caseId || mark.clockDomain !== clockDomain || !Number.isFinite(mark.atMs) || !Number.isFinite(mark.capturedAtMs) || mark.capturedAtMs < mark.atMs) throw new Error('invalid mark');
  const sources = { coldStart: ['launchIntent'], warmStart: ['launchIntent'], firstVisible: ['presentationFeedback'], firstInteractive: ['verifiedInteraction'], handshake: ['protocolReceipt'], backendReady: ['backendReceipt'], modelRequest: ['providerReceipt'], modelResponse: ['providerReceipt'] };
  if (!sources[mark.kind].includes(mark.source)) throw new Error('invalid mark source');
  return { kind: mark.kind, caseId, clockDomain, source: mark.source, receiptId: token(mark.receiptId, 'receiptId'), atMs: mark.atMs, capturedAtMs: mark.capturedAtMs };
}

export function projectReceipt(r, caseId) {
  if (r.caseId !== caseId || !['gpuAllocator', 'rustFrame', 'clipboard', 'profile', 'stdio', 'helperFS'].includes(r.kind) || !['observed', 'unknown', 'missing'].includes(r.state) || !Number.isFinite(r.capturedAtMs)) throw new Error('invalid receipt');
  const units = ['bytes', 'ms', 'count', 'none'];
  if (!units.includes(r.unit) || (r.value !== undefined && (!Number.isFinite(r.value) || r.value < 0))) throw new Error('invalid receipt measurement');
  return { caseId, kind: r.kind, state: r.state, source: token(r.source, 'source'), receiptId: token(r.receiptId, 'receiptId'), capturedAtMs: r.capturedAtMs, unit: r.unit, ...(r.value === undefined ? {} : { value: r.value }) };
}

async function readHeld(handle, limit) {
  const buffer = Buffer.alloc(limit + 1);
  const { bytesRead } = await handle.read(buffer, 0, buffer.length, 0);
  if (bytesRead > limit) throw new Error('read budget exceeded');
  return buffer.toString('utf8', 0, bytesRead);
}
const same = (a, b) => a.pid === b.pid && a.starttime === b.starttime && a.ppid === b.ppid;

export function createPerformanceCollector({ fs, clock, root, caseId, metadata, declaredRoles = [], clkTck }) {
  if (!fs || typeof clock !== 'function' || !positive(root?.pid) || !/^\d+$/.test(root?.starttime ?? '')) throw new Error('explicit identity/fs/clock required');
  const meta = validateMetadata(metadata); token(caseId, 'caseId');
  const rootIdentity = { pid: root.pid, starttime: root.starttime };
  const roles = new Map();
  for (const r of declaredRoles) {
    if (!positive(r.pid) || !/^\d+$/.test(r.starttime) || !['root', 'node', 'sdk', 'worker', 'pty', 'helper'].includes(r.role)) throw new Error('invalid declared role');
    roles.set(`${r.pid}:${r.starttime}`, r.role);
  }
  const ticks = clkTck && positive(clkTck.value) ? { value: clkTck.value, source: token(clkTck.source, 'CLK_TCK source') } : null;
  const held = new Map(), history = [], marks = [], receipts = [];
  let busy = false, retired = false, previous = null, closing;
  const stat = async pid => parseProcStat(await fs.readFile(`/proc/${pid}/stat`, 'utf8'));
  async function sample() {
    if (busy || retired) throw new Error('collector busy/closed');
    busy = true;
    try {
      const startMs = clock(), census = new Map(), issues = [];
      let entries;
      try { entries = await fs.readdir('/proc'); } catch (e) { entries = []; issues.push({ scope: 'census', ...errorState(e) }); }
      for (const name of entries) {
        if (!/^[1-9]\d*$/.test(name)) continue;
        const pid = Number(name);
        try { const s = await stat(pid); if (s.pid !== pid) throw new Error('identity mismatch'); census.set(pid, s); }
        catch (e) { issues.push({ scope: 'census', pid, ...errorState(e) }); }
      }
      const rootStat = census.get(rootIdentity.pid);
      const validRoot = rootStat?.starttime === rootIdentity.starttime;
      const selected = new Set(validRoot ? [rootIdentity.pid] : []);
      if (validRoot) {
        let changed = true;
        while (changed) { changed = false; for (const s of census.values()) if (!selected.has(s.pid) && selected.has(s.ppid)) { selected.add(s.pid); changed = true; } }
      }
      // Keep previously observed descendants, even if reparented or absent.
      for (const pid of held.keys()) selected.add(pid);
      if (!selected.has(rootIdentity.pid)) selected.add(rootIdentity.pid);
      const processes = [];
      for (const pid of selected) {
        const s = census.get(pid), old = held.get(pid);
        let row = { pid, starttime: old?.identity.starttime ?? (pid === rootIdentity.pid ? rootIdentity.starttime : s?.starttime), role: 'undeclared', capturedAtMs: clock() };
        row.role = roles.get(`${pid}:${row.starttime}`) ?? 'undeclared';
        const failure = (reason) => { row.identity = unknown(reason); row.pssKiB = unknown(reason); row.rssKiB = unknown(reason); row.cpu = unknown(reason); };
        if (!s) { failure('notInCensus'); }
        else if (!validRoot || (old && !same(old.identity, s)) || (pid === rootIdentity.pid && s.starttime !== rootIdentity.starttime)) { failure('identityOrSourceChanged'); }
        else {
          let handle = old?.handle;
          try {
            if (!handle) {
              handle = await fs.open(`/proc/${pid}/stat`, 'r');
              held.set(pid, { handle, identity: s });
            }
            if (!same(parseProcStat(await readHeld(handle, 8192)), s)) throw new Error('identity changed');
            let memory;
            try { memory = parseSmapsRollup(await fs.readFile(`/proc/${pid}/smaps_rollup`, 'utf8')); }
            catch (e) { memory = { pssKiB: errorState(e), rssKiB: errorState(e) }; }
            const after = await stat(pid), heldAfter = parseProcStat(await readHeld(handle, 8192));
            // Revalidate every ancestor against this census, including parent starttime.
            let ancestor = s; const seen = new Set();
            while (ancestor.pid !== rootIdentity.pid) {
              if (seen.has(ancestor.pid)) throw new Error('ancestry cycle'); seen.add(ancestor.pid);
              ancestor = census.get(ancestor.ppid);
              if (!ancestor || (held.has(ancestor.pid) && !same(held.get(ancestor.pid).identity, ancestor)) || !same(await stat(ancestor.pid), ancestor)) throw new Error('ancestry changed');
            }
            if (!same(await stat(rootIdentity.pid), rootStat) || !same(after, s) || !same(heldAfter, s)) throw new Error('identity changed');
            row.identity = observed('held-stat-and-ancestry'); Object.assign(row, memory);
            row.cpuTicks = heldAfter.cpuTicks; row.capturedAtMs = clock();
            const prev = previous?.processes.find(p => p.pid === pid && p.starttime === row.starttime && p.identity.state === 'observed');
            const elapsedMs = prev ? row.capturedAtMs - prev.capturedAtMs : null;
            const delta = prev ? BigInt(row.cpuTicks) - BigInt(prev.cpuTicks) : null;
            row.cpu = ticks && delta !== null && delta >= 0n && delta <= BigInt(Number.MAX_SAFE_INTEGER) && elapsedMs > 0 ? { state: 'observed', deltaTicks: delta.toString(), elapsedMs, clkTck: ticks, singleCorePercent: Number(delta) / ticks.value / (elapsedMs / 1000) * 100 } : unknown(ticks ? 'noValidPreviousWindow' : 'CLK_TCKMissing');
          } catch (e) { failure(e?.code ? errorState(e).reason : 'identityOrReadUnknown'); }
        }
        processes.push(row);
      }
      const endMs = clock();
      if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || endMs < startMs) throw new Error('invalid clock');
      const complete = issues.length === 0 && processes.every(p => p.identity.state === 'observed' && p.pssKiB.state === 'observed');
      const sample = { startMs, endMs, rootObservation: validRoot ? 'observedRoot' : rootStat ? 'unknownRootIdentity' : issues.some(i => i.pid === rootIdentity.pid || i.scope === 'census' && !('pid' in i)) ? 'unknownRoot' : 'observedNoRoot', processes, issues, treePssKiB: complete ? { state: 'qualified', value: processes.reduce((sum, p) => sum + p.pssKiB.value, 0), scope: 'observed census only' } : unknown('incompleteTree'), rssAggregation: 'notSummedSharedPages', coverage: 'pollingMayMissShortLivedOrReparentedDescendants', gpuVram: unknown('noDriverProbe') };
      history.push(sample); previous = sample; return sample;
    } finally { busy = false; }
  }
  return {
    sample,
    addMark(m) { const mark = projectMark(m, caseId, meta.clockDomain); marks.push(mark); },
    addReceipt(r) { receipts.push(projectReceipt(r, caseId)); },
    report() { return structuredClone({ schema: 'pion-performance-v1', caseId, metadata: meta, root: rootIdentity, samples: history, marks, markStatus: Object.fromEntries(markKinds.map(k => [k, marks.some(m => m.kind === k) ? 'observed' : 'pending'])), receipts, verdict: 'observationsOnly', releaseState: 'notInferred', gpuRoute: { declared: meta.hardwareSoftware, measured: 'unknown' } }); },
    close() {
      if (closing) return closing;
      if (busy) return Promise.reject(new Error('collector busy'));
      retired = true;
      return closing = (async () => {
        const results = [];
        for (const [pid, entry] of held) {
          entry.closePromise = Promise.resolve().then(() => entry.handle.close());
          try { await entry.closePromise; results.push({ pid, state: 'closedCollectorHandle' }); held.delete(pid); }
          catch { results.push({ pid, state: 'unknown' }); } // Retain original handle/Promise; never close again.
        }
        return results; // Collector handles only; no process/profile/helper release claim.
      })();
    },
  };
}

export async function writeNewReport(fs, output, report, format = 'json') {
  if (typeof output !== 'string' || !output || !['json', 'md'].includes(format)) throw new Error('explicit output/format required');
  const json = JSON.stringify(report, null, 2);
  const body = format === 'md' ? `# Native performance observations\n\nNo acceptance verdict.\n\n\`\`\`json\n${json}\n\`\`\`\n` : `${json}\n`;
  const handle = await fs.open(output, 'wx', 0o600);
  try { await handle.writeFile(body, 'utf8'); } finally { await handle.close(); }
}
