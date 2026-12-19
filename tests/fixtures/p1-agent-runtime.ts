// Test-only SDK RPC entry. Production never selects this provider or entrypoint.
import { realpath } from 'node:fs/promises'
import { isAbsolute, join, relative, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { createProvider } from '@earendil-works/pi-ai'
import { getAgentDir, ModelRuntime, runRpcMode } from '@earendil-works/pi-coding-agent'
import { createPionRuntime } from '../../src/main/agent/runtime-host'
import { runRuntimeLifecycle } from '../../src/main/agent/runtime-lifecycle'
import { createP1AgentProvider } from './p1-agent-provider'

// stdout is reserved for SDK RPC, including runtime construction.
console.log = console.error
console.info = console.error

async function createFixtureRuntime() {
  const temporary = await realpath(tmpdir())
  const insideTemporary = (path: string) => {
    const within = relative(temporary, path)
    return !!within && within !== '..' && !within.startsWith(`..${process.platform === 'win32' ? '\\' : '/'}`) && !isAbsolute(within)
  }
  const root = await realpath(process.cwd())
  const configuredDir = process.env.PI_CODING_AGENT_DIR
  if (!configuredDir || !isAbsolute(configuredDir) || process.env.PION_POLICY_OWNER_REQUIRED !== '1') {
    throw new Error('Fixture requires an explicit temporary SDK root and policy owner')
  }
  const agentDir = await realpath(configuredDir)
  if (!insideTemporary(root) || !insideTemporary(agentDir) || resolve(getAgentDir()) !== agentDir
    || await realpath(join(root, 'fixture.txt')) !== join(root, 'fixture.txt')) {
    throw new Error('Fixture requires canonical temporary paths')
  }
  const core = createP1AgentProvider(process.env.PION_BOT_SESSION === '1' ? [] : [
    { name: 'read', path: 'fixture.txt' },
    { name: 'write', path: 'result.txt', content: 'P1 fixture result\n' },
    { name: 'bash', command: 'cat fixture.txt' }
  ])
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
