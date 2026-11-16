import { beforeEach, expect, it, vi } from 'vitest'

// All Electron and service dependencies are fakes; only the host owner is real.
const fixture = vi.hoisted(() => {
  function deferred() {
    let resolve!: () => void
    const promise = new Promise<void>(done => { resolve = done })
    return { promise, resolve }
  }
  const state = {
    ready: deferred(), acquire: deferred(), acquireEntered: deferred(), load: deferred(), loadEntered: deferred(),
    producer: deferred(), producerEntered: deferred(), store: deferred(), storeEntered: deferred(),
    ledger: deferred(), ledgerEntered: deferred(), quitCalled: deferred(), secondQuit: deferred(),
    heldDomain: null as 'verification' | 'workflows' | null,
    domainLoad: deferred(), domainLoadEntered: deferred(),
    events: new Map<string, (...args: any[]) => void>(), calls: [] as string[]
  }
  const { events, calls } = state
  const release = vi.fn(async (drain: () => Promise<void>) => {
    calls.push('lease.release')
    await drain()
  })
  const acquireProfile = vi.fn((_path: string) => {
    calls.push('lease.acquire')
    state.acquireEntered.resolve()
    return state.acquire.promise.then(() => ({ release }))
  })
  const app = {
    isPackaged: true,
    commandLine: { getSwitchValue: () => '' },
    getPath: () => '/isolated-mock-profile',
    setPath: vi.fn(),
    whenReady: vi.fn(() => state.ready.promise),
    on: vi.fn((name: string, listener: (...args: any[]) => void) => { events.set(name, listener) }),
    quit: vi.fn(() => {
      calls.push('app.quit')
      state.quitCalled.resolve()
      if (calls.filter(call => call === 'app.quit').length === 2) state.secondQuit.resolve()
    })
  }
  const BrowserWindow = vi.fn(function () { throw new Error('unexpected window construction') })
  const ipcMain = { handle: vi.fn(), on: vi.fn() }
  function service(name: string) {
    return class {
      completionNotificationsEnabled = true
      usageBackgroundCollectionEnabled = false
      configureCapabilitySettings() {}
      configureQuestionSettings() {}
      configureUsageLedger() {}
      configureToolReceiptArchive() {}
      configureComputerUseAgent() {}
      revokeComputerUseAgent() { calls.push(`${name}.revokeComputerUseAgent`) }
      setMutationGuard() {}
      setAutoRepairHandler() {}
      onSessionCompleted() {}
      onToolPermissionRequested() {}
      onRunCompleted() {}
      load() {
        calls.push(`${name}.load`)
        if (name === 'appSettings') { state.loadEntered.resolve(); return state.load.promise }
        if (name === state.heldDomain) {
          state.domainLoadEntered.resolve()
          return state.domainLoad.promise.then(() => { throw new Error(`settled ${name} load failure`) })
        }
        return Promise.resolve()
      }
      loadToolPermissions() { calls.push(`${name}.loadToolPermissions`); return Promise.resolve() }
      setBackgroundCollectionEnabled() {}
      retire() { calls.push(`${name}.retire`) }
      stop() {
        calls.push(`${name}.stop`)
        return Promise.resolve(name === 'computerUse' ? { actualPending: false } : undefined)
      }
      shutdown() {
        calls.push(`${name}.shutdown`)
        if (name === 'verification') { state.producerEntered.resolve(); return state.producer.promise }
        if (name === 'appSettings') { state.storeEntered.resolve(); return state.store.promise }
        return Promise.resolve()
      }
      shutdownServices() { calls.push(`${name}.shutdownServices`); return Promise.resolve() }
      stopBackgroundCollection() { calls.push(`${name}.stopBackgroundCollection`) }
      flush() { calls.push(`${name}.flush`); state.ledgerEntered.resolve(); return state.ledger.promise }
    }
  }
  function reset() {
    for (const key of ['ready', 'acquire', 'acquireEntered', 'load', 'loadEntered', 'producer', 'producerEntered',
      'store', 'storeEntered', 'ledger', 'ledgerEntered', 'quitCalled', 'secondQuit',
      'domainLoad', 'domainLoadEntered'] as const) state[key] = deferred()
    state.heldDomain = null
    events.clear()
    calls.length = 0
  }
  return { state, reset, acquireProfile, release, app, BrowserWindow, ipcMain, service }
})

vi.mock('electron', () => ({
  app: fixture.app, BrowserWindow: fixture.BrowserWindow, ipcMain: fixture.ipcMain,
  clipboard: {}, dialog: {}, nativeImage: {}, nativeTheme: {}, Notification: {}, shell: {}
}))
vi.mock('@earendil-works/pi-coding-agent', () => ({ getAgentDir: () => '/isolated-mock-sdk' }))
vi.mock('../../../../src/host/profile-writer', () => ({ ProfileWriter: { acquire: fixture.acquireProfile } }))
vi.mock('../../../../src/main/agent/agent-bridge', () => ({ AgentBridge: fixture.service('bridge') }))
vi.mock('../../../../src/main/agent/tool-receipt-archive', () => ({ SqliteToolReceiptArchive: class { close() {} } }))
vi.mock('../../../../src/main/app-settings', () => ({ AppSettings: fixture.service('appSettings') }))
vi.mock('../../../../src/main/run-store', () => ({ RunStore: fixture.service('runStore') }))
vi.mock('../../../../src/main/usage-ledger', () => ({ UsageLedger: fixture.service('usageLedger') }))
vi.mock('../../../../src/main/usage-ledger-store', () => ({ UsageLedgerError: class extends Error { closeUnknown = false } }))
vi.mock('../../../../src/main/verification', () => ({ VerificationService: fixture.service('verification') }))
vi.mock('../../../../src/main/git-service', () => ({ GitService: fixture.service('git') }))
vi.mock('../../../../src/main/workflow-manager', () => ({ WorkflowManager: fixture.service('workflows'), PiWorkflowWorkerRunner: fixture.service('workflowRunner'), VerificationWorkflowRunner: fixture.service('verificationRunner') }))
vi.mock('../../../../src/main/plugin-manager', () => ({ PluginManager: fixture.service('plugins') }))
vi.mock('../../../../src/main/projects', () => ({ ProjectStore: fixture.service('projects') }))
vi.mock('../../../../src/main/terminal-service', () => ({ TerminalService: fixture.service('terminals') }))
vi.mock('../../../../src/main/window-effects', () => ({ WindowEffectsService: fixture.service('windowEffects') }))
vi.mock('../../../../src/main/subagent-settings', () => ({ SubagentSettingsStore: fixture.service('subagentSettings'), subagentSettingsFilePath: () => '', assertSubagentSettingsOwner: vi.fn() }))
vi.mock('../../../../src/main/capability-settings', () => ({ CapabilitySettingsStore: fixture.service('capabilitySettings') }))
vi.mock('../../../../src/main/question-settings', () => ({ QuestionSettingsStore: fixture.service('questionSettings'), questionSettingsFilePath: () => '' }))
vi.mock('../../../../src/main/session-organization', () => ({ SessionOrganizationStore: fixture.service('sessionOrganization'), sessionOrganizationFilePath: () => '' }))
vi.mock('../../../../src/main/theme-settings', () => ({ ThemeSettingsStore: fixture.service('themeSettings'), assertThemeSettingsOwner: vi.fn() }))
vi.mock('../../../../src/main/provider-visibility', () => ({ ProviderVisibilityStore: fixture.service('providerVisibility') }))
vi.mock('../../../../src/main/computer-use/service', () => ({ ComputerUseService: fixture.service('computerUse') }))
vi.mock('../../../../src/main/computer-use/coordination', () => ({ PersistentComputerUseCoordination: fixture.service('coordination') }))
vi.mock('../../../../src/main/computer-use/wayland-driver', () => ({ WaylandComputerUseDriver: fixture.service('driver') }))
vi.mock('../../../../src/main/agent/computer-use-bridge', () => ({ normalizeComputerUseModelPng: vi.fn() }))
vi.mock('../../../../src/main/browser-security', () => ({ bindBrowserSecurity: vi.fn() }))
vi.mock('../../../../src/main/system-notifications', () => ({ formatSessionCompletionNotification: vi.fn(), formatToolPermissionNotification: vi.fn() }))
vi.mock('../../../../src/main/ipc/owner', () => ({ captureIpcOwner: vi.fn() }))
vi.mock('../../../../src/main/ipc/agent', () => ({ registerAgentIpc: vi.fn() }))
vi.mock('../../../../src/main/ipc/git', () => ({ registerGitIpc: vi.fn() }))
vi.mock('../../../../src/main/ipc/usage', () => ({ registerUsageIpc: vi.fn() }))
vi.mock('../../../../src/main/ipc/window', () => ({ registerWindowIpc: vi.fn() }))
vi.mock('../../../../src/main/ipc/session-organization', () => ({ registerSessionOrganizationIpc: vi.fn() }))
vi.mock('../../../../src/main/ipc/computer-use', () => ({ registerComputerUseIpc: vi.fn(), projectComputerUseState: vi.fn() }))

beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
  fixture.reset()
})

const storeShutdowns = ['bridge.shutdownServices', 'runStore.shutdown', 'appSettings.shutdown',
  'subagentSettings.shutdown', 'themeSettings.shutdown', 'questionSettings.shutdown',
  'projects.shutdown', 'sessionOrganization.shutdown', 'providerVisibility.shutdown', 'capabilitySettings.shutdown']
const domainLoads = ['appSettings.load', 'bridge.loadToolPermissions', 'verification.load', 'workflows.load']

async function settleMicrotasks() {
  for (let i = 0; i < 20; i++) await Promise.resolve()
}

function beginQuit() {
  const preventDefault = vi.fn()
  const beforeQuit = fixture.state.events.get('before-quit')
  expect(beforeQuit).toBeDefined()
  beforeQuit!({ preventDefault })
  expect(preventDefault).toHaveBeenCalledOnce()
}

function expectNoWindowOrIpc() {
  expect(fixture.BrowserWindow).not.toHaveBeenCalled()
  expect(fixture.ipcMain.handle).not.toHaveBeenCalled()
  expect(fixture.ipcMain.on).not.toHaveBeenCalled()
}

it('retires before ready without acquiring or starting profile services', async () => {
  await import('../../../../src/main/index')
  beginQuit()
  await settleMicrotasks()
  const { calls } = fixture.state
  expect(calls).toContain('bridge.retire')
  expect(calls.indexOf('bridge.revokeComputerUseAgent')).toBeGreaterThanOrEqual(0)
  expect(calls.indexOf('bridge.revokeComputerUseAgent')).toBeLessThan(calls.indexOf('computerUse.stop'))
  for (const name of ['computerUse.stop', 'bridge.stop', 'terminals.shutdown', 'git.shutdown', 'plugins.shutdown']) {
    expect(calls).toContain(name)
  }
  for (const name of ['verification.shutdown', 'workflows.shutdown', ...storeShutdowns]) expect(calls).not.toContain(name)
  expect(fixture.app.quit).not.toHaveBeenCalled()

  fixture.state.ready.resolve()
  await fixture.state.quitCalled.promise
  expect(fixture.acquireProfile).not.toHaveBeenCalled()
  expect(fixture.release).not.toHaveBeenCalled()
  for (const name of [...domainLoads, 'verification.shutdown', 'workflows.shutdown', ...storeShutdowns, 'usageLedger.flush']) {
    expect(calls).not.toContain(name)
  }
  expectNoWindowOrIpc()
  expect(fixture.app.quit).toHaveBeenCalledOnce()
})

it('drains producers, admitted loading, stores and ledger before releasing the lease and quitting', async () => {
  await import('../../../../src/main/index')
  fixture.state.ready.resolve()
  await fixture.state.acquireEntered.promise
  expect(fixture.acquireProfile).toHaveBeenCalledWith('/isolated-mock-profile')
  for (const name of domainLoads) expect(fixture.state.calls).not.toContain(name)
  fixture.state.acquire.resolve()
  await fixture.state.loadEntered.promise
  const { calls } = fixture.state
  for (const name of domainLoads) expect(calls).toContain(name)
  beginQuit()
  await fixture.state.producerEntered.promise
  expect(calls).toContain('bridge.retire')
  expect(calls.indexOf('bridge.revokeComputerUseAgent')).toBeGreaterThanOrEqual(0)
  expect(calls.indexOf('bridge.revokeComputerUseAgent')).toBeLessThan(calls.indexOf('computerUse.stop'))
  for (const name of ['computerUse.stop', 'bridge.stop', 'verification.shutdown', 'workflows.shutdown',
    'terminals.shutdown', 'git.shutdown', 'plugins.shutdown']) expect(calls).toContain(name)
  expect(calls).not.toContain('appSettings.shutdown')
  expect(fixture.release).not.toHaveBeenCalled()

  fixture.state.producer.resolve()
  await settleMicrotasks()
  expect(calls).not.toContain('appSettings.shutdown')
  expect(fixture.release).not.toHaveBeenCalled()
  expect(fixture.app.quit).not.toHaveBeenCalled()
  fixture.state.load.resolve()
  await fixture.state.storeEntered.promise
  expectNoWindowOrIpc()
  for (const name of storeShutdowns) expect(calls).toContain(name)
  expect(calls).not.toContain('usageLedger.flush')
  expect(fixture.release).not.toHaveBeenCalled()
  expect(fixture.app.quit).not.toHaveBeenCalled()

  fixture.state.store.resolve()
  await fixture.state.ledgerEntered.promise
  expect(calls.indexOf('usageLedger.flush')).toBeGreaterThan(calls.indexOf('appSettings.shutdown'))
  expect(fixture.release).not.toHaveBeenCalled()
  expect(fixture.app.quit).not.toHaveBeenCalled()
  fixture.state.ledger.resolve()
  await fixture.state.quitCalled.promise
  expect(fixture.release).toHaveBeenCalledOnce()
  expect(calls.indexOf('lease.release')).toBeGreaterThan(calls.indexOf('usageLedger.flush'))
  expect(calls.indexOf('app.quit')).toBeGreaterThan(calls.indexOf('lease.release'))
  expect(fixture.app.quit).toHaveBeenCalledOnce()
  expectNoWindowOrIpc()
})

it.each(['verification', 'workflows'] as const)('retires during held %s load and drains its settled failure before lease release', async domain => {
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {})
  try {
    fixture.state.heldDomain = domain
    await import('../../../../src/main/index')
    fixture.state.ready.resolve()
    await fixture.state.acquireEntered.promise
    fixture.state.acquire.resolve()
    await fixture.state.loadEntered.promise
    await fixture.state.domainLoadEntered.promise
    fixture.state.load.resolve()
    await settleMicrotasks()
    expectNoWindowOrIpc()
    expect(fixture.app.quit).not.toHaveBeenCalled()
    beginQuit()
    await fixture.state.producerEntered.promise
    expect(fixture.state.calls).toContain('workflows.shutdown')
    fixture.state.producer.resolve()
    await settleMicrotasks()
    expect(fixture.state.calls).not.toContain('appSettings.shutdown')
    expect(fixture.release).not.toHaveBeenCalled()
    expect(fixture.app.quit).not.toHaveBeenCalled()
    fixture.state.domainLoad.resolve()
    await fixture.state.storeEntered.promise
    expect(warning).toHaveBeenCalledWith(expect.objectContaining({ message: `settled ${domain} load failure` }))
    expect(consoleError).not.toHaveBeenCalled()
    expect(fixture.release).not.toHaveBeenCalled()
    fixture.state.store.resolve()
    await fixture.state.ledgerEntered.promise
    expect(fixture.release).not.toHaveBeenCalled()
    fixture.state.ledger.resolve()
    await fixture.state.quitCalled.promise
    expect(fixture.release).toHaveBeenCalledOnce()
    expect(fixture.state.calls.lastIndexOf('app.quit')).toBeGreaterThan(fixture.state.calls.indexOf('lease.release'))
    expectNoWindowOrIpc()
  } finally {
    warning.mockRestore()
    consoleError.mockRestore()
  }
})

it('releases a lease acquired after retirement only after the admitted startup settles', async () => {
  await import('../../../../src/main/index')
  fixture.state.ready.resolve()
  await fixture.state.acquireEntered.promise
  beginQuit()
  await settleMicrotasks()
  expect(fixture.release).not.toHaveBeenCalled()
  expect(fixture.app.quit).not.toHaveBeenCalled()
  expect(fixture.state.calls).not.toContain('verification.shutdown')
  fixture.state.acquire.resolve()
  await fixture.state.quitCalled.promise
  for (const name of [...domainLoads, 'verification.shutdown', 'workflows.shutdown', ...storeShutdowns, 'usageLedger.flush']) {
    expect(fixture.state.calls).not.toContain(name)
  }
  expect(fixture.release).toHaveBeenCalledOnce()
  expect(fixture.state.calls.indexOf('app.quit')).toBeGreaterThan(fixture.state.calls.indexOf('lease.release'))
  expectNoWindowOrIpc()
})
