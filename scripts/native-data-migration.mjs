#!/usr/bin/env node
// Offline maintenance entry for dev and packaged ESM adapters. Never selects a default profile.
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

const HELP = `Usage: node native-data-migration.mjs --adapter-module /absolute/service/data-migration.mjs < intent.json
Operations (JSON on stdin):
  export: requestId, sourceProfile, bundlePath, files, optional rendererSnapshot
  plan-import: requestId, sourceProfile, bundlePath, targetProfile (read-only)
  import: same as plan-import plus confirmPlanSha256 from the reviewed plan
  inspect / reconcile: same paths and requestId as import, without confirmation (read-only)
Before export or import, stop all affected clients, helpers and other writers, including
writers of sessions read during ledger capture, and keep them stopped through completion.
Markers coordinate participating operations only; per-file checks do not establish a
consistent live profile snapshot. Preview and inspect are read-only observations and do
not verify shutdown.
Import requires an absent, isolated target. Auth, SDK sessions/settings/packages, browser data,
and usage ledger are excluded. Export-only ledger capture requires both explicit capture flags.
See docs/native/migration/gpui-offline-import.md for complete instructions.
`

export async function runMigrationCli(argv, input, output) {
  if (!argv.length || (argv.length === 1 && argv[0] === '--help')) {
    output.write(HELP)
    return 0
  }
  const { adapterModule, factoryOptions } = parseMigrationCliOptions(argv)
  const chunks = []
  let bytes = 0
  for await (const chunk of input) {
    bytes += Buffer.byteLength(chunk)
    if (bytes > 16 * 1024 * 1024) throw new Error('Intent exceeds 16 MiB budget')
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))
  }
  const intent = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks)))
  if (!intent || !['export', 'plan-import', 'import', 'inspect', 'reconcile'].includes(intent.operation)) throw new Error('Explicit operation required')
  const { operation, requestId, sourceProfile, bundlePath, targetProfile, confirmPlanSha256 } = intent
  const common = { requestId, sourceProfile, bundlePath }
  const allowed = ['operation', ...Object.keys(common), ...(operation === 'export' ? ['files', 'rendererSnapshot'] : ['targetProfile']),
    ...(operation === 'import' ? ['confirmPlanSha256'] : [])]
  if (Object.keys(intent).some(key => !allowed.includes(key))) throw new Error('Unknown migration intent field')
  if (operation !== 'export' && Object.keys(factoryOptions).length) throw new Error('Capture flags are export-only in this CLI')
  if (operation === 'import' && (typeof confirmPlanSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(confirmPlanSha256))) {
    throw new Error('Run plan-import and provide its reviewed confirmPlanSha256 for import')
  }
  const adapter = await import(pathToFileURL(adapterModule).href)
  const factory = operation === 'export' ? adapter.createMigrationTool : adapter.createNativeDataMigration
  if (typeof factory !== 'function') throw new Error('Adapter must export the trusted migration factory')
  const tool = await factory(factoryOptions)
  try {
    const paths = { ...common, targetProfile }
    if ((operation === 'plan-import' || operation === 'import') && typeof tool.executeImport !== 'function') {
      throw new Error('Rebuild the migration adapter with guarded import support')
    }
    const result = await (operation === 'export' ? tool.exportData(intent)
      : operation === 'plan-import' ? tool.planImport({ ...paths, operation: 'import' })
      : operation === 'import' ? tool.executeImport({ ...paths, operation }, confirmPlanSha256)
      : tool.inspect({ ...paths, operation }))
    output.write(JSON.stringify(result) + '\n')
    return result.error || result.resourceState === 'unknown' ? 2 : 0
  } finally { await tool.drain() }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { process.exitCode = await runMigrationCli(process.argv.slice(2), process.stdin, process.stdout) }
  catch (error) { process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`); process.exitCode = 1 }
}
