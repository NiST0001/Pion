import { pathToFileURL } from 'node:url';
import { createPerformanceCollector, writeNewReport } from './native-performance.mjs';

// No filesystem or OS inspection until explicitly called. The CLI never launches a target.
export async function runPerformanceCli(args, injected = {}) {
  const flags = new Map();
  for (let i = 0; i < args.length; i += 2) {
    if (!['--pid', '--case', '--config', '--output', '--samples', '--interval-ms', '--format'].includes(args[i]) || !args[i + 1] || flags.has(args[i])) throw new Error('invalid CLI flags');
    flags.set(args[i], args[i + 1]);
  }
  for (const k of ['--pid', '--case', '--config', '--output', '--samples', '--interval-ms']) if (!flags.has(k)) throw new Error('explicit PID/case/config/new output/window required');
  const pid = Number(flags.get('--pid')), count = Number(flags.get('--samples')), interval = Number(flags.get('--interval-ms'));
  if (!/^[1-9]\d*$/.test(flags.get('--pid')) || !Number.isSafeInteger(pid) || !Number.isSafeInteger(count) || count < 1 || !Number.isSafeInteger(interval) || interval < 1) throw new Error('invalid sampling window');
  const format = flags.get('--format') ?? 'json';
  if (!['json', 'md'].includes(format)) throw new Error('invalid format');
  // Real proc is Linux-only; injected fixtures require no OS probe.
  if (!injected.fs && process.platform !== 'linux') throw new Error('Linux proc collector unavailable');
  const fs = injected.fs ?? await import('node:fs/promises');
  const clock = injected.clock ?? (() => performance.now());
  const sleep = injected.sleep ?? (ms => new Promise(resolve => setTimeout(resolve, ms)));
  const config = JSON.parse(await fs.readFile(flags.get('--config'), 'utf8'));
  if (config.caseId !== flags.get('--case') || config.root?.pid !== pid) throw new Error('config identity mismatch');
  const collector = createPerformanceCollector({ fs, clock, root: config.root, caseId: config.caseId, metadata: config.metadata, declaredRoles: config.declaredRoles, clkTck: config.clkTck });
  let handles;
  try {
    for (const m of config.marks ?? []) collector.addMark(m);
    for (const r of config.receipts ?? []) collector.addReceipt(r);
    for (let i = 0; i < count; i++) {
      if (i) await sleep(interval);
      await collector.sample();
    }
  } finally { handles = await collector.close(); }
  const report = collector.report();
  report.collectorHandles = handles;
  await writeNewReport(fs, flags.get('--output'), report, format);
  return report;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  runPerformanceCli(process.argv.slice(2)).catch(() => {
    // Avoid reflecting config, filesystem paths, arbitrary OS error messages or argv.
    console.error('Performance evidence collection failed; no overwrite or automatic retry.');
    process.exitCode = 1;
  });
}
