#!/usr/bin/env node
// Source-only offline maintenance entry. Requires an explicitly built local ESM adapter.
// Never imports bare TS, discovers a default profile, or constructs an SDK runtime.
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path'
import { pathToFileURL } from 'node:url'

export function parseMigrationCliOptions(argv) {
  const flags = new Map()
  for (let index = 0; index < argv.length; index += 2) {
    const key = argv[index], value = argv[index + 1]
    if (!['--adapter-module', '--capture-source-profile', '--capture-sessions-root'].includes(key)
      || flags.has(key) || typeof value !== 'string' || value.includes('\0') || !isAbsolute(value)
      || resolve(value) !== value || value === dirname(value)) throw new Error('Explicit normalized absolute migration paths required')
    flags.set(key, value)
  }
  const adapterModule = flags.get('--adapter-module')
  if (!adapterModule || !/\.(?:mjs|js)$/.test(adapterModule)) throw new Error('Explicit built local ESM adapter required; loading it executes trusted local code')
  const captureSourceProfile = flags.get('--capture-source-profile')
  const captureSessionsRoot = flags.get('--capture-sessions-root')
  if ((captureSourceProfile === undefined) !== (captureSessionsRoot === undefined)) throw new Error('Capture flags must be supplied together')
  if (captureSourceProfile !== undefined) {
    const within = (a, b) => {
      const path = relative(a, b)
      return path === '' || (path !== '..' && !path.startsWith(`..${sep}`) && !isAbsolute(path))
    }
    if (within(captureSourceProfile, captureSessionsRoot) || within(captureSessionsRoot, captureSourceProfile)) throw new Error('Capture paths overlap')
  }
  return { adapterModule, factoryOptions: captureSourceProfile === undefined ? {} : { captureSourceProfile, captureSessionsRoot } }
}

export async function runMigrationCli(argv, input, output) {
  const { adapterModule, factoryOptions } = parseMigrationCliOptions(argv)
  const chunks = []
  let bytes = 0
  for await (const chunk of input) {
    bytes += Buffer.byteLength(chunk)
    if (bytes > 16 * 1024 * 1024) throw new Error('Intent exceeds 16 MiB budget')
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))
  }
  const intent = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks)))
  if (!intent || !['export', 'import', 'inspect', 'reconcile'].includes(intent.operation)) throw new Error('Explicit operation required')
  const adapter = await import(pathToFileURL(adapterModule).href)
  // The composition factory binds the actual ledger. A bare low-level factory has a
  // different options contract and must never silently ignore explicit capture flags.
  const factory = adapter.createMigrationTool
  if (typeof factory !== 'function') throw new Error('Adapter must export trusted createMigrationTool')
  const tool = await factory(factoryOptions)
  const method = { export: 'exportData', import: 'importData', inspect: 'inspect', reconcile: 'inspect' }[intent.operation]
  try {
    const result = await tool[method](intent)
    output.write(JSON.stringify(result) + '\n')
    return result.error || result.resourceState === 'unknown' ? 2 : 0
  } finally { await tool.drain() }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { process.exitCode = await runMigrationCli(process.argv.slice(2), process.stdin, process.stdout) }
  catch (error) { process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`); process.exitCode = 1 }
}
