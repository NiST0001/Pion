// Test-only SDK RPC entry, assembled alongside the same policy-client as P1.
import { appendFile, readFile, realpath } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { createProvider } from '@earendil-works/pi-ai'
import { getAgentDir, ModelRuntime, runRpcMode } from '@earendil-works/pi-coding-agent'
import { createPionRuntime } from '../../src/main/agent/runtime-host'
import { runRuntimeLifecycle } from '../../src/main/agent/runtime-lifecycle'
import { createP3AgentProvider, P3_G3_REFERENCE } from './p3-agent-provider'

console.log = console.error
console.info = console.error

async function createFixtureRuntime() {
  const temporary = await realpath('/work/tmp')
  const insideTemporary = (path: string) => {
    const within = relative(temporary, path)
    return !!within && within !== '..' && !within.startsWith('../') && !isAbsolute(within)
  }
  const root = await realpath(process.cwd())
  const configuredDir = process.env.PI_CODING_AGENT_DIR
  if (!configuredDir || !isAbsolute(configuredDir) || process.env.PION_POLICY_OWNER_REQUIRED !== '1') {
    throw new Error('Fixture requires an explicit temporary SDK root and policy owner')
  }
  const agentDir = await realpath(configuredDir)
  if (!insideTemporary(root) || !insideTemporary(agentDir) || resolve(getAgentDir()) !== agentDir
    || root !== join(dirname(agentDir), 'project') || agentDir !== join(dirname(root), 'sdk')
    || await realpath(join(dirname(root), 'profile')) !== join(dirname(root), 'profile')
    || await realpath(join(root, 'fixture.txt')) !== join(root, 'fixture.txt')) {
    throw new Error('Fixture requires canonical /work/tmp sibling project/sdk/profile paths')
  }
  const g3 = process.env.PION_P3_G3_FIXTURE === '1'
  if (process.env.PION_P3_G3_FIXTURE !== undefined && !g3) throw new Error('Invalid G3 fixture flag')
  if (g3 && (dirname(root) !== '/work/tmp/fresh' || process.env.PION_P3_PROBE_ROOT !== '/work/tmp/fresh'
    || root !== '/work/tmp/fresh/project' || agentDir !== '/work/tmp/fresh/sdk'
    || await realpath('/work/tmp/fresh') !== '/work/tmp/fresh')) {
    throw new Error('G3 requires exact canonical private /work/tmp/fresh root')
  }
  if (g3 && (await readFile(join(agentDir, 'auth.json'), 'utf8') !== '{}\n'
    || await readFile(join(root, 'sample.txt'), 'utf8') !== P3_G3_REFERENCE)) {
    throw new Error('G3 requires empty isolated auth and exact synthetic reference')
  }
  const settings = JSON.parse(await readFile(join(agentDir, 'settings.json'), 'utf8'))
  if (settings.defaultProvider !== 'pion-p1-fixture' || settings.defaultModel !== 'pion-p1-fixture'
    || settings.cacheWarming !== 'off'
    || JSON.stringify(settings.defaultTools) !== JSON.stringify(['read', 'write', 'oneiron_ask_user'])
    || JSON.stringify(settings.enabledModels) !== JSON.stringify(['pion-p1-fixture/pion-p1-fixture'])) {
    throw new Error('Fixture requires exact isolated faux model/tool settings')
  }
  // Root checks above remain mandatory for this metadata-only test observation.
  if (g3) await appendFile(join(dirname(root), 'runtime-starts.jsonl'), JSON.stringify({ pid: process.pid, root, agentDir }) + '\n', { mode: 0o600 })
  const core = createP3AgentProvider(g3 || process.env.PION_P3_ATTACHMENTS_FIXTURE === '1' ? async (message, images) => {
    await appendFile(join(dirname(root), 'provider-input.jsonl'), JSON.stringify({ ...(g3 ? { pid: process.pid } : {}), message, images: images.map(image => ({
      mimeType: image.mimeType, bytes: Buffer.from(image.data, 'base64').length,
      sha256: createHash('sha256').update(Buffer.from(image.data, 'base64')).digest('hex')
    })) }) + '\n', { mode: 0o600 })
  } : undefined, g3)
  // Same public SDK construction, auth isolation, registration and host factory as P1.
  const models = await ModelRuntime.create({ authPath: join(agentDir, 'auth.json'), modelsPath: null, allowModelNetwork: false, refreshOnCreate: false })
  models.registerNativeProvider(createProvider({
    id: core.provider, auth: { apiKey: { name: 'fixture', resolve: async () => ({ auth: {} }) } },
    models: core.models, api: { stream: core.stream, streamSimple: core.streamSimple }
  }))
  return createPionRuntime(process.argv.slice(2), root, { modelRuntime: models })
}

void runRuntimeLifecycle(createFixtureRuntime, async (runtime) => {
  for (const diagnostic of runtime.diagnostics) console.error(`[pion fixture] ${diagnostic.message}`)
  await runRpcMode(runtime)
}).then((result) => {
  if (result.runFailed) console.error('[pion fixture] Startup failed:', result.error)
  if (result.cleanupFailed) console.error('[pion fixture] Runtime cleanup failed.')
  if (result.runFailed || result.cleanupFailed) process.exit(1)
})
