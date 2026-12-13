import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { build } from 'esbuild'
import { Type } from 'typebox'
import { expect, it, vi } from 'vitest'
import {
  createSyntheticSourceInfo, DefaultResourceLoader, ExtensionRunner, SessionManager, SettingsManager, VERSION,
  type ExtensionActions, type ExtensionContextActions, type ModelRegistry
} from '@earendil-works/pi-coding-agent'
import { createNativePlanModeFactory, nativePlanModeExtensionSource } from '../../../src/main/agent/plan-mode'

// SDK 1.4's real loader/runner only. No AgentSession, ModelRuntime, auth or provider
// is created. Tool application and the unused model registry are host stubs.
const importMemoryModule = (source: string) =>
  import(/* @vite-ignore */ `data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)

function bindRunner(loader: DefaultResourceLoader, manager: SessionManager, cwd: string) {
  const loaded = loader.getExtensions()
  const runner = new ExtensionRunner(loaded.extensions, loaded.runtime, cwd, manager, {} as ModelRegistry)
  let active = ['read', 'write']
  const setActiveTools = vi.fn((names: string[]) => { active = names.slice() })
  // The host's pure tool stub supplies source metadata; extension/command source
  // metadata below comes exclusively from DefaultResourceLoader itself.
  const actions: ExtensionActions = {
    getActiveTools: () => active.slice(), setActiveTools,
    getAllTools: () => ['read', 'write'].map(name => ({ name, description: name, exposure: 'direct' as const,
      parameters: Type.Object({}), sourceInfo: createSyntheticSourceInfo(`builtin:${name}`, { source: 'builtin' }) })),
    appendUsage: () => {},
    appendEntry: (type, data) => { manager.appendCustomEntry(type, data) },
    getSettings: () => ({}), getSessionName: () => undefined,
    setSessionName: () => {}, setLabel: () => {}, refreshTools: async () => {},
    getCommands: () => [], sendMessage: () => {}, sendUserMessage: () => {},
    setModel: async () => true, getThinkingLevel: () => 'off', setThinkingLevel: () => {}
  }
  const context: ExtensionContextActions = {
    getModel: () => undefined, getScopedModels: () => [], isIdle: () => true,
    isProjectTrusted: () => true, getSignal: () => undefined, abort: () => {},
    hasPendingMessages: () => false, shutdown: () => {}, getContextUsage: () => undefined,
    compact: () => {}, getSystemPrompt: () => ''
  }
  runner.bindCore(actions, context)
  const errors: unknown[] = []
  runner.onError(error => errors.push(error))
  return { runner, setActiveTools, errors, active: () => active }
}

async function isolatedResources(run: (cwd: string, agentDir: string) => Promise<void>) {
  const root = await mkdtemp(join(tmpdir(), 'pion-owned-plan-loader-'))
  const cwd = join(root, 'workspace'), agentDir = join(root, 'agent')
  await Promise.all([mkdir(cwd), mkdir(agentDir)])
  try { await run(cwd, agentDir) } finally { await rm(root, { recursive: true, force: true }) }
}

function resourceLoader(cwd: string, agentDir: string, extra: Partial<ConstructorParameters<typeof DefaultResourceLoader>[0]>) {
  return new DefaultResourceLoader({ cwd, agentDir,
    settingsManager: SettingsManager.inMemory({}, { projectTrusted: true }),
    noExtensions: true, noSkills: true, noPromptTemplates: true, noThemes: true, noContextFiles: true,
    ...extra })
}

it('SDK 1.4 loads exactly one compiled Plan source and restores/tree/reloads through the actual manager', async () => {
  expect(VERSION).toBe('1.10.0')
  await isolatedResources(async (cwd, agentDir) => {
    const manager = SessionManager.inMemory(cwd)
    const rawEntries = vi.spyOn(manager, 'getEntries').mockImplementation(() => { throw new Error('unexpected raw get_entries') })
    const buildLeaf = manager.appendCustomEntry('plan-mode-state', { enabled: false })
    const planLeaf = manager.appendCustomEntry('plan-mode-state', { enabled: true, toolsBeforePlanMode: ['read', 'write'] })
    const facts: { mode: string | null; manager: unknown }[] = []
    const publish = vi.fn(async (mode: 'build' | 'plan' | null, actualManager: unknown) => { facts.push({ mode, manager: actualManager }) })
    const loader = resourceLoader(cwd, agentDir, {
      extensionFactories: [{ name: 'pion-owned-plan-mode', factory: createNativePlanModeFactory(publish) }]
    })
    await loader.reload()
    expect(loader.getExtensions().errors).toEqual([])
    expect(loader.getExtensions().extensions.map(item => item.path)).toEqual(['<inline:pion-owned-plan-mode>'])
    const first = bindRunner(loader, manager, cwd)
    const commands = first.runner.getRegisteredCommands().filter(item => item.name === 'plan')
    expect(commands).toHaveLength(1)
    expect(commands[0].sourceInfo.path).toBe('<inline:pion-owned-plan-mode>')
    expect(first.runner.createContext().sessionManager).toBe(manager)
    await first.runner.emit({ type: 'session_start', reason: 'resume' })
    expect(first.active()).toEqual(['read'])
    expect(facts.at(-1)).toEqual({ mode: 'plan', manager })
    expect(publish.mock.calls.at(-1)?.[1]).toBe(manager)
    manager.branch(buildLeaf)
    await first.runner.emit({ type: 'session_tree', oldLeafId: planLeaf, newLeafId: buildLeaf })
    expect(first.active()).toEqual(['read', 'write'])
    expect(facts.at(-1)).toEqual({ mode: 'build', manager })
    await commands[0].handler('start', first.runner.createCommandContext())
    expect(first.active()).toEqual(['read'])
    expect(manager.getBranch().at(-1)).toMatchObject({ customType: 'plan-mode-state', data: { enabled: true } })
    await first.runner.emit({ type: 'session_shutdown', reason: 'reload' })
    expect(facts.at(-1)).toEqual({ mode: null, manager })
    const retiredFactCount = facts.length
    await first.runner.emit({ type: 'session_tree', oldLeafId: buildLeaf, newLeafId: manager.getLeafId() })
    expect(facts).toHaveLength(retiredFactCount)
    await loader.reload()
    expect(loader.getExtensions().errors).toEqual([])
    const failed = bindRunner(loader, manager, cwd)
    failed.setActiveTools.mockImplementationOnce(() => { throw new Error('reload apply failed') })
    await failed.runner.emit({ type: 'session_start', reason: 'reload' })
    expect(failed.errors).toHaveLength(1)
    expect(facts.at(-1)).toEqual({ mode: null, manager })
    await failed.runner.emit({ type: 'session_shutdown', reason: 'reload' })
    const failedFactCount = facts.length
    await failed.runner.emit({ type: 'session_start', reason: 'reload' })
    expect(facts).toHaveLength(failedFactCount)
    await loader.reload()
    const next = bindRunner(loader, manager, cwd)
    expect(next.runner.getRegisteredCommands().filter(item => item.name === 'plan')).toHaveLength(1)
    expect(next.runner.getCommand('plan')?.sourceInfo.path).toBe('<inline:pion-owned-plan-mode>')
    await next.runner.emit({ type: 'session_start', reason: 'reload' })
    expect(next.active()).toEqual(['read'])
    expect(publish.mock.calls.at(-1)?.[1]).toBe(manager)
    await next.runner.getCommand('plan')!.handler('exit', next.runner.createCommandContext())
    expect(next.active()).toEqual(['read', 'write'])
    expect(facts.at(-1)?.mode).toBe('build')
    expect(first.errors).toEqual([])
    expect(next.errors).toEqual([])
    expect(rawEntries).not.toHaveBeenCalled()
    await next.runner.emit({ type: 'session_shutdown', reason: 'quit' })
  })
})

it.each(['development', 'production'])('loads generated CLI source from an independent %s esbuild memory bundle', async mode => {
  // Match the Node graph's ESM/node22/non-minified style. Dev has empty raw TS
  // config; production reads the project TS config, as buildNativeNode does.
  const output = await build({ entryPoints: [resolve('src/main/agent/plan-mode.ts')], bundle: true,
    write: false, platform: 'node', format: 'esm', target: 'node22', minify: false,
    ...(mode === 'development' ? { tsconfigRaw: '{}' } : {}),
    define: { 'process.env.NODE_ENV': JSON.stringify(mode) } })
  const compiled = await importMemoryModule(output.outputFiles[0].text)
  const source = compiled.nativePlanModeExtensionSource() as string
  expect(source).not.toMatch(/\b__name\b/)
  const standalone = await importMemoryModule(source)
  expect(standalone.default).toBeTypeOf('function')
  await isolatedResources(async (cwd, agentDir) => {
    const file = join(cwd, `generated-${mode}.mjs`)
    await writeFile(file, source)
    const loader = resourceLoader(cwd, agentDir, { additionalExtensionPaths: [file] })
    await loader.reload()
    expect(loader.getExtensions().errors).toEqual([])
    expect(loader.getExtensions().extensions.map(item => item.path)).toEqual([file])
    const manager = SessionManager.inMemory(cwd)
    manager.appendCustomEntry('plan-mode-state', { enabled: true, toolsBeforePlanMode: ['read', 'write'] })
    const bound = bindRunner(loader, manager, cwd)
    expect(bound.runner.getRegisteredCommands().filter(item => item.name === 'plan')).toHaveLength(1)
    expect(bound.runner.getCommand('plan')?.sourceInfo.path).toBe(file)
    await bound.runner.emit({ type: 'session_start', reason: 'resume' })
    expect(bound.active()).toEqual(['read'])
    await bound.runner.getCommand('plan')!.handler('exit', bound.runner.createCommandContext())
    expect(bound.active()).toEqual(['read', 'write'])
    expect(bound.errors).toEqual([])
    await bound.runner.emit({ type: 'session_shutdown', reason: 'quit' })
  })
})

it('keeps the unbundled CLI source independently importable', async () => {
  expect((await importMemoryModule(nativePlanModeExtensionSource())).default).toBeTypeOf('function')
})
