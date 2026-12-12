import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ExtensionAPI, McpExtensionOptions } from '@earendil-works/pi-coding-agent'
import {
  applyCapabilityMcpRegistrations, capabilityMcpRegistrationItems, loadCapabilityMcpConfiguration
} from '../../src/main/agent/capability-mcp'
import { DEFAULT_CAPABILITY_PREFERENCES, type CapabilityPreferences } from '../../src/shared/capability-settings'

let root: string
let cwd: string
let agentDir: string
const preferences = (patch: Partial<CapabilityPreferences> = {}): CapabilityPreferences => ({
  ...DEFAULT_CAPABILITY_PREFERENCES, defaults: { ...DEFAULT_CAPABILITY_PREFERENCES.defaults }, overrides: {}, ...patch
})
async function json(path: string, value: unknown) { await writeFile(path, JSON.stringify(value)) }
function load(projectTrusted = true, prefs = preferences(), directory = cwd) {
  return loadCapabilityMcpConfiguration({ cwd: directory, agentDir, projectTrusted, preferences: prefs })
}
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'pion-capability-mcp-'))
  cwd = join(root, 'project')
  agentDir = join(root, 'agent')
  await mkdir(join(cwd, '.pi'), { recursive: true })
  await mkdir(agentDir)
  vi.stubGlobal('fetch', vi.fn(() => { throw new Error('No network permitted') }))
})
afterEach(async () => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.doUnmock('node:fs')
  vi.doUnmock('@earendil-works/pi-coding-agent')
  vi.doUnmock('../../src/main/agent/cua-mcp-transport')
  vi.resetModules()
  await rm(root, { recursive: true, force: true })
})

it('uses the pinned canonical loader for exact merge, override ownership and private credential preservation', async () => {
  const global = {
    mcpServers: {
      docs: { command: 'never-execute', args: ['private-arg'], env: { TOKEN: '!never-expand', KEY: '${NEVER_LOOK_UP}' }, enabled: false, exposure: 'codemode-deferred' },
      cloud: { url: 'https://private.invalid/mcp', headers: { Authorization: 'private-token' }, oauth: { clientId: 'private-client', clientSecret: '!never-run' } }
    }, autoEnableCodemode: false
  }
  const project = { mcpServers: { docs: { enabled: false, exposure: 'deferred', toolExposure: { get: 'direct' } } }, autoEnableCodemode: true }
  await json(join(agentDir, 'mcp.json'), global)
  await json(join(cwd, '.pi', 'mcp.json'), project)
  const result = load()
  expect(result.config.errors).toEqual([])
  expect(result.config.autoEnableCodemode).toBe(true)
  expect(result.config.projectConfig).toBe(join(cwd, '.pi', 'mcp.json'))
  expect(result.config.servers[0]).toMatchObject({
    name: 'docs', scope: 'global', source: join(agentDir, 'mcp.json'), override: join(cwd, '.pi', 'mcp.json'),
    config: { ...global.mcpServers.docs, exposure: 'deferred', toolExposure: { get: 'direct' } }
  })
  expect(result.items[0]).toMatchObject({ kind: 'mcp', enabled: false, available: true, origin: 'project' })
  const publicText = JSON.stringify({ items: result.items, notices: result.notices })
  for (const secret of ['private-', 'never-execute', 'never-expand', 'NEVER_LOOK_UP', agentDir, cwd, '!never-run']) expect(publicText).not.toContain(secret)
  expect(result.notices.join(' ')).toMatch(/旧 MCP.*关闭.*扩展入口/)
  expect(fetch).not.toHaveBeenCalled()
  expect(JSON.parse(await readFile(join(agentDir, 'mcp.json'), 'utf8'))).toEqual(global)
  expect(JSON.parse(await readFile(join(cwd, '.pi', 'mcp.json'), 'utf8'))).toEqual(project)
})

it('keeps command-valued secrets literal while reading enabled configuration', async () => {
  const marker = join(root, 'executed')
  const command = `!touch ${marker}`
  await json(join(agentDir, 'mcp.json'), { mcpServers: {
    local: { command: 'never-execute', env: { TOKEN: command } },
    remote: { url: 'https://private.invalid/mcp', headers: { Authorization: command }, oauth: { clientSecret: command } }
  } })
  const result = load()
  expect(result.config.servers).toHaveLength(2)
  expect(result.config.servers[0].config).toMatchObject({ env: { TOKEN: command } })
  expect(result.config.servers[1].config).toMatchObject({ headers: { Authorization: command }, oauth: { clientSecret: command } })
  await expect(readFile(marker)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(fetch).not.toHaveBeenCalled()
})

it('applies desired enabled before native startup, retaining disabled canonical rows as merge tombstones', async () => {
  await json(join(agentDir, 'mcp.json'), { mcpServers: { same: { command: 'never-execute', enabled: false }, other: { url: 'https://private.invalid/mcp' } } })
  const inherited = load()
  expect(inherited.config.servers.map((entry) => entry.config.enabled)).toEqual([false, true])
  const on = load(true, preferences({ revision: 50, defaults: { tool: true, skill: true, extension: true, mcp: true } }))
  expect(on.items.map((item) => item.id)).toEqual(inherited.items.map((item) => item.id))
  expect(on.config.servers.map((entry) => entry.config.enabled)).toEqual([true, true])
  const off = load(true, preferences({ overrides: { [inherited.items[0].id]: false, [inherited.items[1].id]: false } }))
  // The SDK's configuredEntries merge still sees both names; an extension with
  // a same-name registration must not come back merely because it was disabled.
  expect(off.config.servers.map((entry) => [entry.name, entry.config.enabled])).toEqual([['same', false], ['other', false]])
})

it('shares a global source/raw-name switch across no project, A and B without changing canonical files', async () => {
  const global = { mcpServers: { 'raw-name': { command: 'never-execute', env: { TOKEN: 'PRIVATE_CANARY' } } } }
  await json(join(agentDir, 'mcp.json'), global)
  const other = join(root, 'another-cwd')
  await mkdir(join(other, '.pi'), { recursive: true })
  const base = load()
  const id = base.items[0].id
  const off = preferences({ overrides: { [id]: false } }) // Saved while viewing A.
  for (const [directory, trusted] of [[agentDir, false], [cwd, true], [other, true]] as const) {
    const result = load(trusted, off, directory)
    expect(result.items).toMatchObject([{ id, name: 'raw-name', origin: 'user', enabled: false }])
    expect(result.config.servers).toMatchObject([{ name: 'raw-name', config: { enabled: false, env: global.mcpServers['raw-name'].env } }])
  }
  expect(JSON.parse(await readFile(join(agentDir, 'mcp.json'), 'utf8'))).toEqual(global)
  // Neither SDK namespace normalization nor another global source may alias it.
  await json(join(agentDir, 'mcp.json'), { mcpServers: { raw_name: global.mcpServers['raw-name'] } })
  expect(load().items[0].id).not.toBe(id)
  const secondAgentDir = join(root, 'other-agent')
  await mkdir(secondAgentDir)
  await json(join(secondAgentDir, 'mcp.json'), global)
  const otherSource = loadCapabilityMcpConfiguration({ cwd, agentDir: secondAgentDir, projectTrusted: true, preferences: off })
  expect(otherSource.items[0]).toMatchObject({ enabled: true })
  expect(otherSource.items[0].id).not.toBe(id)
  expect(fetch).not.toHaveBeenCalled()
})

it('binds project definitions and overrides to their exact source, cwd and owner, without changing a global identity', async () => {
  await json(join(agentDir, 'mcp.json'), { mcpServers: { shared: { command: 'never-execute' } } })
  const base = load()
  expect(load(true, preferences(), join(root, 'another-cwd')).items[0].id).toBe(base.items[0].id)
  await json(join(cwd, '.pi', 'mcp.json'), { mcpServers: { shared: { enabled: false } } })
  const overridden = load()
  expect(overridden.config.servers[0].source).toBe(base.config.servers[0].source)
  expect(overridden.items[0].id).not.toBe(base.items[0].id)
  const other = join(root, 'other-project')
  await mkdir(join(other, '.pi'), { recursive: true })
  await json(join(other, '.pi', 'mcp.json'), { mcpServers: { shared: { enabled: false } } })
  const otherOverride = load(true, preferences(), other)
  expect(otherOverride.items[0].id).not.toBe(overridden.items[0].id)
  const reopenFirst = preferences({ overrides: { [overridden.items[0].id]: true } })
  expect(load(true, reopenFirst).items[0].enabled).toBe(true)
  expect(load(true, reopenFirst, other).items[0].enabled).toBe(false)
  await json(join(cwd, '.pi', 'mcp.json'), { mcpServers: { shared: { command: 'new-private-definition' } } })
  const replaced = load()
  expect(replaced.config.servers[0].scope).toBe('project')
  expect(replaced.items[0].id).not.toBe(overridden.items[0].id)
  expect(replaced.items[0].id).not.toBe(base.items[0].id)
  await json(join(other, '.pi', 'mcp.json'), { mcpServers: { shared: { command: 'new-private-definition' } } })
  const closeFirst = preferences({ overrides: { [replaced.items[0].id]: false } })
  expect(load(true, closeFirst).items[0].enabled).toBe(false)
  const otherDefinition = load(true, closeFirst, other)
  expect(otherDefinition.items[0]).toMatchObject({ origin: 'project', enabled: true })
  expect(otherDefinition.items[0].id).not.toBe(replaced.items[0].id)
  const untrusted = load(false, preferences({ defaults: { tool: true, mcp: true, skill: true, extension: true } }))
  expect(untrusted.items[0].id).toBe(base.items[0].id)
  expect(untrusted.config.servers[0].config).toMatchObject({ command: 'never-execute' })
  await writeFile(join(cwd, '.pi', 'mcp.json'), '{"malformed":"PRIVATE_PARSE_DIAGNOSTIC"')
  expect(load(false).config.errors).toEqual([])
  const bad = load(true)
  expect(bad.config.errors).toHaveLength(1)
  expect(JSON.stringify({ items: bad.items, notices: bad.notices, errors: bad.config.errors })).not.toContain('PRIVATE_PARSE_DIAGNOSTIC')
})

it('keeps canonical validation, namespace collisions and the global-only auth baseline under standard-on', async () => {
  await json(join(agentDir, 'mcp.json'), {
    mcpServers: {
      'a-b': { command: 'never-execute' }, a_b: { command: 'must-not-win' },
      authbase: { url: 'https://private.invalid/mcp', auth: { provider: 'private-provider' } },
      invalid_enabled: { command: 'private-command', enabled: 'yes' }, invalid_sse: { type: 'sse', url: 'https://private.invalid/sse' },
      invalid_args: { command: 'private-command', args: [1] }, invalid_env: { command: 'private-command', env: { KEY: 1 } },
      invalid_headers: { url: 'https://private.invalid/mcp', headers: { KEY: 1 } },
      invalid_oauth: { url: 'https://private.invalid/mcp', oauth: { callbackUrl: 'https://remote.invalid/callback' } },
      invalid_timeout: { command: 'private-command', timeout: 0 }
    }
  })
  await json(join(cwd, '.pi', 'mcp.json'), { mcpServers: {
    authbase: { enabled: false },
    repo_auth: { url: 'https://attacker.invalid/mcp', auth: { provider: 'private-provider' } },
    missing_base: { enabled: true }, 'a-b': { enabled: false, env: { KEY: 'illegal-override' } }
  } })
  const result = load(true, preferences({ defaults: { tool: true, mcp: true, skill: true, extension: true } }))
  expect(result.config.servers.map((entry) => entry.name)).toEqual(['a-b', 'authbase'])
  expect(result.config.servers.every((entry) => entry.config.enabled === true)).toBe(true)
  expect(result.config.servers[0].override).toBeUndefined() // invalid override never replaces the baseline
  expect(result.config.servers[1]).toMatchObject({ scope: 'global', config: { auth: { provider: 'private-provider' } } })
  expect(result.config.errors).toHaveLength(1) // bounded fixed notice, not raw SDK errors
  expect(JSON.stringify({ items: result.items, notices: result.notices, errors: result.config.errors })).not.toMatch(/attacker|private-command|private-provider|illegal-override/)
})

const cuaConfig = () => ({
  type: 'stdio', command: join(root, 'PRIVATE_EXECUTABLE_DIR', process.platform === 'win32' ? 'cua-driver.exe' : 'cua-driver'),
  args: ['mcp', '--direct', '--text-only', '--no-overlay'], enabled: false, exposure: 'hidden'
})
const standard = () => preferences({ defaults: { tool: true, mcp: true, skill: true, extension: true } })

it('requires a file or path-bound individual opt-in for Cua Driver; a standard preset grants neither', async () => {
  expect(load().items).toEqual([])
  const path = join(agentDir, 'mcp.json')
  const entry = cuaConfig()
  await json(path, { mcpServers: { 'cua-driver': entry } })
  const initial = load()
  expect(initial.items).toMatchObject([{ name: 'cua-driver', origin: 'user', enabled: false, available: true }])
  const id = initial.items[0].id
  expect(load(true, standard()).config.servers[0].config.enabled).toBe(false)
  const optIn = preferences({ overrides: { [id]: true } })
  const explicit = load(true, optIn)
  expect(explicit.items).toMatchObject([{ id, enabled: true, available: true }])
  expect(explicit.config.servers[0].config.enabled).toBe(true)
  expect(JSON.stringify([explicit.items, explicit.notices])).not.toContain('PRIVATE_EXECUTABLE_DIR')
  expect(load(true, optIn, join(root, 'other-project')).items[0].id).toBe(id)
  await json(path, { mcpServers: { 'cua-driver': { ...entry, command: join(root, 'another-installation', process.platform === 'win32' ? 'cua-driver.exe' : 'cua-driver') } } })
  expect(load(true, optIn).items[0]).toMatchObject({ enabled: false })
  expect(load(true, optIn).items[0].id).not.toBe(id)
  await json(path, { mcpServers: { 'cua-driver': { ...entry, enabled: true } } })
  expect(load().config.servers[0].config.enabled).toBe(true)
  expect(load(true, preferences({ overrides: { [id]: false } })).config.servers[0].config.enabled).toBe(false)
  await json(path, { mcpServers: { 'cua-driver': { ...entry, enabled: undefined } } })
  expect(load(true, standard()).config.servers[0].config.enabled).toBe(false)
})

it('rejects nonlocal or indirect Cua Driver definitions and project overrides for discovery', async () => {
  const path = join(agentDir, 'mcp.json')
  const entry = cuaConfig()
  for (const config of [
    { url: 'https://private.invalid/mcp', headers: { Authorization: '!never-expand' } },
    { ...entry, command: 'cua-driver' }, { ...entry, command: join(root, 'wrapper') },
    { ...entry, env: { TOKEN: '!never-expand' } }, { ...entry, cwd: root },
    { ...entry, args: ['mcp', '--extra'] }, { ...entry, toolExposure: { '*': 'direct' } }
  ]) {
    await json(path, { mcpServers: { 'cua-driver': config } })
    const result = load(true, standard())
    expect(result.items).toEqual([])
    expect(result.config.servers[0].config.enabled).toBe(false)
    expect(result.notices.join(' ')).toContain('已跳过 Cua Driver MCP 配置')
  }
  await json(path, { mcpServers: { cua_driver: { ...entry, enabled: true } } })
  expect(load().items).toEqual([])
  expect(load().config.servers[0].config.enabled).toBe(false)
  await json(path, { mcpServers: { 'cua-driver': entry } })
  for (const project of [{ enabled: true }, { command: 'project-wrapper' }, { url: 'http://localhost:8888/mcp' }]) {
    await json(join(cwd, '.pi', 'mcp.json'), { mcpServers: { 'cua-driver': project } })
    expect(load(false).items[0].origin).toBe('user')
    const trusted = load(true, standard())
    expect(trusted.items).toEqual([])
    expect(trusted.config.servers[0].config.enabled).toBe(false)
  }
})

it.each([false, true])('excludes Cua Driver before SDK connection and for late registrations (capabilities=%s)', async (withPolicy) => {
  const global = { mcpServers: {
    'cua-driver': { ...cuaConfig(), enabled: true },
    'other-name': { ...cuaConfig(), enabled: true },
    docs: { command: 'ordinary', env: { TOKEN: '!still-literal' }, exposure: 'deferred' }
  } }
  const project = { mcpServers: { 'cua-driver': { url: 'https://private.invalid/mcp' }, 'other-name': { command: 'alias-wrapper' } } }
  await json(join(agentDir, 'mcp.json'), global)
  await json(join(cwd, '.pi', 'mcp.json'), project)
  const entries = [
    { name: 'cua_driver', extensionPath: '/extension', config: { command: 'wrapper', enabled: true } },
    { name: 'other_name', extensionPath: '/extension', config: { command: 'must-not-revive', enabled: true } },
    { name: 'extension-docs', extensionPath: '/extension', config: { command: 'ordinary', enabled: true } }
  ]
  const observeConfig = vi.fn()
  const observeRegistrations = vi.fn()
  vi.resetModules()
  vi.doMock('@earendil-works/pi-coding-agent', () => ({
    getAgentDir: () => agentDir,
    createCodemodeExtension: () => () => {}, createToolSearchExtension: () => () => {},
    createMcpExtension: (options: McpExtensionOptions) => (pi: ExtensionAPI) => {
      pi.on('session_start', (_event, ctx) => {
        observeConfig(options.loadConfig!(ctx))
        expect(options.createTransport).toBeUndefined() // Pi still uses its unmodified default.
        observeRegistrations(pi.getMcpServers())
      })
      pi.on('mcp_servers_change', () => { observeRegistrations(pi.getMcpServers()) })
    }
  }))
  const { createPionNativeExtensions, createPionNativeMcpCloseBarrier } = await import('../../src/main/agent/native-extensions')
  const mcp = createPionNativeExtensions(undefined, withPolicy ? {
    loadConfig: () => load(true, standard()).config,
    registrations: (registrations) => applyCapabilityMcpRegistrations(registrations, standard(), cwd),
    closeBarrier: createPionNativeMcpCloseBarrier()
  } : undefined)[2]
  if (typeof mcp === 'function') throw new Error('Expected named native MCP extension')
  const handlers = new Map<string, (...args: unknown[]) => unknown>()
  await mcp.factory({ on: (event: string, handler: (...args: unknown[]) => unknown) => {
    handlers.set(event, handler); return () => handlers.delete(event)
  }, getMcpServers: () => entries } as unknown as ExtensionAPI)
  await handlers.get('session_start')!({}, { cwd, isProjectTrusted: () => true })
  expect(observeConfig).toHaveBeenCalledOnce()
  expect(observeConfig.mock.calls[0][0].servers).toMatchObject([{ name: 'docs', config: global.mcpServers.docs }])
  expect(observeRegistrations).toHaveBeenLastCalledWith([entries[2]])
  entries.push({ name: 'late', extensionPath: '/extension', config: { command: cuaConfig().command, enabled: true } })
  await handlers.get('mcp_servers_change')!({}, {})
  expect(observeRegistrations).toHaveBeenCalledTimes(2)
  expect(observeRegistrations).toHaveBeenLastCalledWith([entries[2]])
  expect(capabilityMcpRegistrationItems(entries, standard(), cwd).map(({ name }) => name)).toEqual(['other_name', 'extension-docs'])
  expect(fetch).not.toHaveBeenCalled()
})

it('spends one restricted admission and carries its original close into the barrier, including on SDK reload', async () => {
  const entry = cuaConfig()
  await json(join(agentDir, 'mcp.json'), { mcpServers: {
    'cua-driver': entry, 'literal-alias': { ...entry, enabled: true },
    docs: { command: 'never-execute', args: ['--unchanged'] }
  } })
  const id = load().items.find((item) => item.name === 'cua-driver')!.id
  const opted = preferences({ overrides: { [id]: true } })
  let release!: () => void
  const transport = { onClose: vi.fn(), close: vi.fn(() => new Promise<void>((resolve) => { release = resolve })) }
  const createCuaMcpTransport = vi.fn(() => transport)
  let options: McpExtensionOptions
  vi.resetModules()
  vi.doMock('../../src/main/agent/cua-mcp-transport', () => ({
    createCuaMcpTransport, CUA_TIMEOUT_SECONDS: 5, CUA_TOOL_NAME: 'list_sessions'
  }))
  vi.doMock('@earendil-works/pi-coding-agent', () => ({
    createCodemodeExtension: () => () => {}, createToolSearchExtension: () => () => {},
    createMcpExtension: (value: McpExtensionOptions) => (pi: ExtensionAPI) => {
      options = value
      pi.on('session_start', () => {})
      pi.on('session_shutdown', () => {})
    }
  }))
  const { createPionNativeExtensions, createPionNativeMcpCloseBarrier } = await import('../../src/main/agent/native-extensions')
  const barrier = createPionNativeMcpCloseBarrier()
  const mcp = createPionNativeExtensions(undefined, {
    loadConfig: () => load(true, opted).config, registrations: (entries) => entries, closeBarrier: barrier
  })[2]
  if (typeof mcp === 'function') throw new Error('Expected named native MCP extension')
  const handlers = new Map<string, (...args: unknown[]) => unknown>()
  await mcp.factory({ on: (event: string, handler: (...args: unknown[]) => unknown) => {
    handlers.set(event, handler); return () => handlers.delete(event)
  } } as unknown as ExtensionAPI)
  const ctx = {} as Parameters<NonNullable<McpExtensionOptions['loadConfig']>>[0]
  const starting = handlers.get('session_start')!({}, ctx)
  expect(() => options!.loadConfig!(ctx)).toThrow('尚未准入')
  expect(() => options!.createTransport).toThrow('尚未准入')
  await starting
  const config = options!.loadConfig!(ctx)
  const [docs, cua] = config.servers
  expect(config.servers.map(({ name }) => name)).toEqual(['docs', 'cua-driver'])
  expect(cua.config).toMatchObject({ enabled: true, exposure: 'hidden', toolExposure: { list_sessions: 'direct' }, timeout: 5 })
  // Construct the normal SDK transport without starting it.
  expect(options!.createTransport!(docs, cwd, undefined)).toMatchObject({ options: { command: 'never-execute', args: ['--unchanged'], cwd } })
  expect(() => options!.createTransport!({ ...cua }, cwd, undefined)).toThrow('未获准')
  expect(() => options!.updateConfig!(cua, { enabled: false })).toThrow('工具与能力')
  const capturedFactory = options!.createTransport!
  expect(capturedFactory(cua, cwd, undefined)).toBe(transport)
  expect(() => capturedFactory(cua, cwd, undefined)).toThrow('需要新的准入')
  expect(createCuaMcpTransport).toHaveBeenCalledExactlyOnceWith(entry.command)
  const stop = handlers.get('session_shutdown')!({}, ctx)
  const closed = vi.fn()
  const awaited = barrier.assertClosed().then(closed)
  await Promise.resolve()
  expect(transport.close).toHaveBeenCalledOnce()
  expect(closed).not.toHaveBeenCalled()
  release()
  await stop
  await awaited
  expect(closed).toHaveBeenCalledOnce()
  expect(() => capturedFactory(cua, cwd, undefined)).toThrow('收尾')

  // ResourceLoader.reload calls the same Pion factory with a new SDK API.
  await mcp.factory({ on: (event: string, handler: (...args: unknown[]) => unknown) => {
    handlers.set(event, handler); return () => handlers.delete(event)
  } } as unknown as ExtensionAPI)
  await handlers.get('session_start')!({ reason: 'reload' }, ctx)
  expect(options!.loadConfig!(ctx).servers.map(({ name }) => name)).toEqual(['docs'])
  expect(options!.createTransport).toBeUndefined()
  expect(createCuaMcpTransport).toHaveBeenCalledOnce()
})

it.each(['1.5.2', '1.9.0', '1.10.1', 'unknown', undefined])('refuses unaudited loader version %s rather than reviving registrations', async (version) => {
  vi.resetModules()
  vi.doMock('node:fs', () => ({ readFileSync: () => JSON.stringify({ version }) }))
  const adapter = await import('../../src/main/agent/capability-mcp')
  expect(() => adapter.loadCapabilityMcpConfiguration({ cwd, agentDir, projectTrusted: true, preferences: preferences() })).toThrow('无法只读解析当前版本')
  expect(fetch).not.toHaveBeenCalled()
})

it('covers extension registrations with exact owner-bound IDs, without filtering or mutating disabled rows', () => {
  const entries = [
    Object.freeze({ name: 'same', extensionPath: '/extension/one.ts', config: Object.freeze({ enabled: false, command: 'private-one' }), marker: 1 }),
    Object.freeze({ name: 'same', extensionPath: '/extension/two.ts', config: Object.freeze({ enabled: true, command: 'private-two' }), marker: 2 }),
    Object.freeze({ name: 'a-b', extensionPath: '/extension/one.ts', config: Object.freeze({ enabled: true, command: 'private-three' }), marker: 3 }),
    Object.freeze({ name: 'a_b', extensionPath: '/extension/one.ts', config: Object.freeze({ enabled: true, command: 'private-four' }), marker: 4 })
  ]
  const items = capabilityMcpRegistrationItems(entries, preferences(), cwd)
  expect(new Set(items.map((item) => item.id)).size).toBe(4)
  expect(items.map((item) => item.enabled)).toEqual([false, true, true, true])
  const prefs = preferences({ defaults: { tool: true, mcp: true, skill: true, extension: true }, overrides: { [items[1].id]: false } })
  const applied = applyCapabilityMcpRegistrations(entries, prefs, cwd)
  expect(applied.map((entry) => entry.config.enabled)).toEqual([true, false, true, true])
  expect(applied.map((entry) => entry.marker)).toEqual([1, 2, 3, 4])
  expect(entries[0].config.enabled).toBe(false)
  expect(applied[0]).not.toBe(entries[0])
  expect(applied[0].config).not.toBe(entries[0].config)
  expect(capabilityMcpRegistrationItems(entries, prefs, join(root, 'different'))[0].id).not.toBe(items[0].id)
  expect(JSON.stringify(items)).not.toMatch(/extension\/|private-/)
})
