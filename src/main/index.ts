import { app, BrowserWindow, clipboard, dialog, ipcMain, nativeImage, nativeTheme, Notification, shell } from 'electron'
import { dirname, join, resolve } from 'node:path'
import { homedir, release } from 'node:os'
import { fileURLToPath } from 'node:url'
import { AgentBridge } from './agent/agent-bridge'
import { SqliteToolReceiptArchive } from './agent/tool-receipt-archive'
import { AppSettings } from './app-settings'
import type { HostEventSink } from '../host/event-sink'
import { ConnectionOwner } from '../host/connection-owner'
import { ProfileWriter } from '../host/profile-writer'
import { formatSessionCompletionNotification, formatToolPermissionNotification,
  type NotificationSessionContext, type SessionCompletionNotice } from './system-notifications'
import { RunStore } from './run-store'
import { getAgentDir } from '@earendil-works/pi-coding-agent'
import { UsageLedger } from './usage-ledger'
import { VerificationService } from './verification'
import { GitService } from './git-service'
import { PiWorkflowWorkerRunner, VerificationWorkflowRunner, WorkflowManager } from './workflow-manager'
import { createNodeAgentRuntime } from '../host/agent-runtime'
import { selectNodeExecutable } from '../host/node-runtime-paths'
import { pionRuntimePath } from './pi-runtime'
import { PluginManager } from './plugin-manager'
import { ProjectStore } from './projects'
import { IPC, IPC_EVENTS } from '../shared/ipc'
import { TerminalService } from './terminal-service'
import { bindBrowserSecurity } from './browser-security'
import { WindowEffectsService } from './window-effects'
import { subagentSettingsFilePath, SubagentSettingsStore } from './subagent-settings'
import { CapabilitySettingsStore } from './capability-settings'
import { questionSettingsFilePath, QuestionSettingsStore } from './question-settings'
import { sessionOrganizationFilePath, SessionOrganizationStore } from './session-organization'
import { registerSessionOrganizationIpc } from './ipc/session-organization'
import { ThemeSettingsStore } from './theme-settings'
import { ProviderVisibilityStore } from './provider-visibility'
import { registerAgentIpc } from './ipc/agent'
import { captureIpcOwner } from './ipc/owner'
import { registerUsageIpc } from './ipc/usage'
import { registerGitIpc } from './ipc/git'
import { registerWindowIpc } from './ipc/window'
import { registerComputerUseIpc, projectComputerUseState } from './ipc/computer-use'
import { ComputerUseService } from './computer-use/service'
import { PersistentComputerUseCoordination } from './computer-use/coordination'
import { WaylandComputerUseDriver } from './computer-use/wayland-driver'
import { sameComputerUseOwner, type ComputerUseOwner } from '../shared/computer-use'
import { COMPUTER_USE_AGENT_LIMITS as COMPUTER_USE_AGENT_IMAGE_LIMITS } from '../shared/computer-use-agent'
import { randomUUID } from 'node:crypto'
import { performance } from 'node:perf_hooks'
import type {
  ProjectMeta,
  StartVerificationOptions,
  ToolPermissionRequest,
  VerificationPolicy
} from '../shared/types'

const MODULE_DIR = dirname(fileURLToPath(import.meta.url))
const userDataOverride = process.env.PION_USER_DATA_DIR?.trim()
if (userDataOverride) app.setPath('userData', resolve(userDataOverride))

const hostOwner = new ConnectionOwner()
let profileWriter: ProfileWriter | undefined
let profileServicesStarted = false
let settleProfileAdmission!: () => void
const profileAdmission = new Promise<void>(resolve => { settleProfileAdmission = resolve })
const domainIpcMain: Pick<typeof ipcMain, 'handle' | 'on'> = {
  handle(channel, listener) {
    ipcMain.handle(channel, (event, ...args) => hostOwner.run(() => listener(event, ...args)))
  },
  on(channel, listener) {
    return ipcMain.on(channel, (event, ...args) => {
      if (!hostOwner.isCurrent) return
      void hostOwner.run(() => listener(event, ...args)).catch(error => {
        if (hostOwner.isCurrent) console.error('[pion] window action failed:', error)
      })
    })
  }
}
const sdkAgentDir = resolve(getAgentDir())
// Freeze the trusted launcher's Node selection; runtime calls never search PATH.
const developmentNodeExecutable = process.env.PION_NODE_EXECUTABLE ?? process.env.npm_node_execpath
const nodeExecutable = () => selectNodeExecutable({
  packaged: app.isPackaged,
  resourcesPath: process.resourcesPath,
  developmentExecutable: developmentNodeExecutable
})
const runtimeFactory = createNodeAgentRuntime(() => ({ nodeExecutable: nodeExecutable(), cliPath: pionRuntimePath() }))
const runStore = new RunStore(join(app.getPath('userData'), 'pion-runs.json'))
const usageLedger = new UsageLedger({
  ledgerPath: join(app.getPath('userData'), 'pion-usage-ledger.json'),
  sessionRoot: join(sdkAgentDir, 'sessions')
})
const terminals = new TerminalService()
const appSettings = new AppSettings(join(app.getPath('userData'), 'pion-settings.json'))
const subagentSettings = new SubagentSettingsStore(() => subagentSettingsFilePath(app.getPath('userData')))
const questionSettings = new QuestionSettingsStore(() => questionSettingsFilePath(app.getPath('userData')))
const sessionOrganization = new SessionOrganizationStore(() => sessionOrganizationFilePath(app.getPath('userData')))
const themeSettings = new ThemeSettingsStore(() => join(app.getPath('userData'), 'pion-theme.json'))
let mainWindowId: number | undefined
// Host-only manual workflow ledger. These tokens never claim SDK/run/tool identity.
let localCaptureOwner: ComputerUseOwner | undefined
let localCaptureGeneration = 0
let localCaptureApproved = false
// Host-owned document incarnation; a WebContents id survives renderer reloads.
let captureDocument: { windowId: number; generation: number; ready: boolean; frame?: Electron.WebFrameMain } | undefined
let captureDocumentGeneration = 0
let localCaptureDocumentGeneration: number | undefined
let localCaptureFrame: Electron.WebFrameMain | undefined
let computerUseQuitting = false
let agentComputerUseHost: Pick<AgentBridge, 'assertComputerUseAgentOwned' | 'revokeComputerUseAgent' | 'onComputerUseState'> | undefined

function requireCaptureDocument(windowId: number, statusOnly = false): Electron.WebFrameMain {
  const win = BrowserWindow.getAllWindows().find(candidate => !candidate.isDestroyed() && candidate.webContents.id === windowId)
  const document = captureDocument
  if ((computerUseQuitting && !statusOnly) || windowId !== mainWindowId || !document || document.windowId !== windowId || !document.ready || !win || win.webContents.isDestroyed()) throw new Error('ComputerUse document unavailable')
  const frame = win.webContents.mainFrame
  if (!frame || frame.detached || frame !== document.frame) throw new Error('ComputerUse document unavailable')
  return frame
}

function requireLocalCaptureOwner(windowId: number): ComputerUseOwner {
  const frame = requireCaptureDocument(windowId)
  if (!localCaptureApproved || !localCaptureOwner || localCaptureOwner.ownerWindowId !== windowId || localCaptureDocumentGeneration !== captureDocument?.generation || localCaptureFrame !== frame) throw new Error('ComputerUse local owner unavailable')
  return { ...localCaptureOwner }
}

function createLocalCaptureOwner(windowId: number): ComputerUseOwner {
  const frame = requireCaptureDocument(windowId)
  const state = computerUse.getState()
  if (state.actualPending || state.owner) throw new Error('ComputerUse desktop lease occupied')
  localCaptureOwner = { ownerWindowId: windowId, backendId: 'local-manual', runtimeId: `local-manual-${windowId}-${captureDocument!.generation}`, runId: `local-manual-${randomUUID()}`, generation: ++localCaptureGeneration }
  localCaptureDocumentGeneration = captureDocument!.generation
  localCaptureFrame = frame
  localCaptureApproved = true
  return { ...localCaptureOwner }
}

function bindCaptureDocument(contents: Electron.WebContents): void {
  const windowId = contents.id
  // The initial host load has not committed yet and cannot carry approval.
  captureDocument = { windowId, generation: ++captureDocumentGeneration, ready: false }
  const invalidate = (): void => {
    if (captureDocument?.windowId !== windowId || mainWindowId !== windowId) return
    captureDocument = { windowId, generation: ++captureDocumentGeneration, ready: false }
    void stopLocalCapture(windowId).catch(error => console.error('[pion] ComputerUse document cleanup unverified:', error))
  }
  // Electron 44 details are authoritative; positional arguments are deprecated.
  // will-navigate excludes in-page changes and does not cover host loadURL/reload.
  contents.on('will-navigate', () => invalidate())
  contents.on('did-start-navigation', (details) => {
    if (details.isMainFrame && !details.isSameDocument && (!details.frame || details.frame === contents.mainFrame)) invalidate()
  })
  contents.on('did-finish-load', () => {
    if (captureDocument?.windowId !== windowId || mainWindowId !== windowId || contents.isDestroyed() || contents.mainFrame.detached) return
    captureDocument.frame = contents.mainFrame
    captureDocument.ready = true
  })
  contents.on('render-process-gone', invalidate)
  contents.once('destroyed', invalidate)
}
const allowDmaBufReadback = !app.isPackaged && process.env.PION_COMPUTER_USE_DMABUF_DEVELOPMENT === '1'
const computerUse = new ComputerUseService({
  allowVirtualInput: !app.isPackaged && process.env.PION_COMPUTER_USE_INPUT_DEVELOPMENT === '1',
  allowDmaBufReadback,
  coordination: new PersistentComputerUseCoordination(),
  clock: () => performance.now(),
  randomId: () => randomUUID(),
  driverFactory: () => {
    // Native packaging is not configured: no asar binary, download or fallback.
    if (app.isPackaged || process.platform !== 'linux' || process.env.XDG_SESSION_TYPE !== 'wayland') throw new Error('ComputerUse helper unavailable')
    return new WaylandComputerUseDriver(join(app.getAppPath(), 'native/computer-use/target/debug/pion-computer-use-helper'), allowDmaBufReadback)
  },
  assertOwned: (owner, operation) => {
    // Refuse unsupported hosts before even claiming a persistent marker.
    if (app.isPackaged || process.platform !== 'linux' || process.env.XDG_SESSION_TYPE !== 'wayland') throw new Error('ComputerUse helper unavailable')
    const win = BrowserWindow.getAllWindows().find(candidate => !candidate.isDestroyed() && candidate.webContents.id === mainWindowId)
    if (!win || win.webContents.isDestroyed()) throw new Error('ComputerUse owner unavailable')
    if (owner.backendId === 'local-manual') {
      const approvedOwner = requireLocalCaptureOwner(owner.ownerWindowId)
      if (!sameComputerUseOwner(owner, approvedOwner)) throw new Error('ComputerUse local approval revoked')
      // Manual local UI is not an Agent tool: no YOLO or SDK plan-mode grant.
    } else {
      if (!agentComputerUseHost) throw new Error('ComputerUse Agent unavailable')
      agentComputerUseHost.assertComputerUseAgentOwned(owner, operation)
    }
  },
  publish: (state) => {
    agentComputerUseHost?.onComputerUseState(state)
    const win = BrowserWindow.getAllWindows().find(candidate => !candidate.isDestroyed() && candidate.webContents.id === mainWindowId)
    if (!win || win.webContents.isDestroyed() || mainWindowId === undefined) return
    // Reading redacted status needs a live document, not a still-valid grant.
    // Otherwise host revocation would hide the very stopping/quarantine update.
    try { requireCaptureDocument(mainWindowId, true) } catch { return }
    win.webContents.send(IPC_EVENTS.ComputerUseState, projectComputerUseState(state))
  }
})
function stopLocalCapture(windowId?: number): Promise<import('../shared/computer-use').ComputerUseStatus> {
  if (windowId !== undefined && windowId !== mainWindowId) return Promise.resolve(computerUse.getState())
  const owner = localCaptureOwner
  agentComputerUseHost?.revokeComputerUseAgent()
  localCaptureApproved = false
  localCaptureOwner = undefined
  localCaptureDocumentGeneration = undefined
  localCaptureFrame = undefined
  if (owner) computerUse.revoke(owner)
  // No new owner can be installed until this physical lease actually settles.
  return computerUse.stop(undefined, 'host-lifecycle')
}
const windowEffects = new WindowEffectsService(appSettings, {
  platform: process.platform, release: release(), ozonePlatform: app.commandLine.getSwitchValue('ozone-platform'),
  sessionType: process.env.XDG_SESSION_TYPE, desktop: process.env.XDG_CURRENT_DESKTOP,
  hasDisplay: Boolean(process.env.DISPLAY), hasWaylandDisplay: Boolean(process.env.WAYLAND_DISPLAY)
}, () => nativeTheme.shouldUseHighContrastColors)
const providerVisibility = new ProviderVisibilityStore(join(app.getPath('userData'), 'pion-provider-visibility.json'))
const bridge = new AgentBridge(runStore, appSettings, undefined, undefined, providerVisibility, {
  userDataPath: () => app.getPath('userData'),
  sdkAgentDirPath: () => sdkAgentDir,
  writeClipboardText: (text) => clipboard.writeText(text),
  openExternal: (url) => shell.openExternal(url)
}, runtimeFactory)
bridge.configureQuestionSettings(questionSettings)
const toolReceiptArchive = new SqliteToolReceiptArchive()
bridge.configureToolReceiptArchive(toolReceiptArchive)
const capabilitySettings = new CapabilitySettingsStore(join(app.getPath('userData'), 'pion-capabilities.json'))
bridge.configureCapabilitySettings(capabilitySettings)
bridge.configureUsageLedger(usageLedger)
agentComputerUseHost = bridge
bridge.configureComputerUseAgent({
  enabled: !app.isPackaged && process.env.PION_COMPUTER_USE_AGENT_DEVELOPMENT === '1',
  service: computerUse,
  randomId: () => randomUUID(),
  clock: () => performance.now(),
  document: () => {
    if (mainWindowId === undefined) throw new Error('ComputerUse document unavailable')
    const frame = requireCaptureDocument(mainWindowId)
    return { windowId: mainWindowId, generation: captureDocument!.generation, frame }
  },
  projectFrame: async (png, frame) => {
    // Only reached after the approved service's complete bounded original-PNG
    // validation. Never reuse the independent 512px UI preview for targeting.
    const image = nativeImage.createFromBuffer(Buffer.from(png))
    const size = image.getSize()
    if (image.isEmpty() || size.width !== frame.width || size.height !== frame.height) throw new Error('ComputerUse model image unavailable')
    let scale = Math.min(1, COMPUTER_USE_AGENT_IMAGE_LIMITS.maxModelEdge / Math.max(size.width, size.height))
    // This is an explicitly bounded model projection, not a change to original
    // capture settings. Actual dimensions are returned and mapped privately.
    for (let attempt = 0; attempt < 12; attempt++, scale *= 0.85) {
      const width = Math.max(1, Math.floor(size.width * scale))
      const height = Math.max(1, Math.floor(size.height * scale))
      const projected = scale < 1 ? image.resize({ width, height, quality: 'best' }) : image
      const actual = projected.getSize()
      if (projected.isEmpty() || actual.width !== width || actual.height !== height) throw new Error('ComputerUse model image unavailable')
      // The bridge validates these encoder bytes and strips ancillary chunks
      // once, before exposing the exact model image.
      const data = new Uint8Array(projected.toPNG())
      if (data.byteLength <= COMPUTER_USE_AGENT_IMAGE_LIMITS.maxModelImageBytes
        && Buffer.from(data).toString('base64').length < COMPUTER_USE_AGENT_IMAGE_LIMITS.maxModelBase64) return { png: data, width: actual.width, height: actual.height }
    }
    throw new Error('ComputerUse model image budget exhausted')
  }
  // No default trusted target/takeover guard: Agent input fails closed.
})
const verification = new VerificationService(join(app.getPath('userData'), 'pion-verification.json'))
const workflows = new WorkflowManager({
  filePath: join(app.getPath('userData'), 'pion-workflows.json'),
  worktreeRoot: join(app.getPath('userData'), 'workflow-worktrees'),
  permissionExtensionPath: () => bridge.getToolPermissionExtensionPath(),
  workerRunner: new PiWorkflowWorkerRunner(() => bridge.getToolPermissionExtensionPath(), {
    runtimeFactory,
    sdkAgentDir,
    attachPolicyPipe: (stream, options) => bridge.attachOwnedPolicyPipe(stream, options)
  }),
  verification: new VerificationWorkflowRunner(verification),
  projectTrusted: (cwd) => bridge.getProjectTrust(cwd).decision === 'trusted'
})
terminals.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
workflows.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
verification.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
const git = new GitService()
const plugins = new PluginManager({ getAgentDir: () => sdkAgentDir, nodeExecutable })
const projects = new ProjectStore(app.getPath('userData'))
let completionNotificationsEnabled = true

function focusMainWindow(): void {
  const win = BrowserWindow.getAllWindows().find((candidate) => !candidate.isDestroyed())
  if (!win) return
  if (win.isMinimized()) win.restore()
  win.show()
  win.focus()
}

function showSessionCompletionNotification(info: SessionCompletionNotice): void {
  if (!completionNotificationsEnabled || !Notification.isSupported()) return
  try {
    const notification = new Notification(formatSessionCompletionNotification(info))
    notification.on('click', focusMainWindow)
    notification.show()
  } catch (error) {
    console.error('[pion] failed to show session completion notification:', error)
  }
}

function showToolPermissionNotification(request: ToolPermissionRequest, context?: NotificationSessionContext): void {
  if (!Notification.isSupported()) return
  try {
    const notification = new Notification(formatToolPermissionNotification(request, context))
    notification.on('click', focusMainWindow)
    notification.show()
  } catch (error) {
    console.error('[pion] failed to show tool permission notification:', error)
  }
}

bridge.onSessionCompleted(showSessionCompletionNotification)
bridge.onToolPermissionRequested(showToolPermissionNotification)
bridge.onRunCompleted((run) => verification.handleAgentRunCompleted(run))
verification.setAutoRepairHandler((run, prompt, signal) =>
  bridge.startVerificationRepair(run.sessionPath, run.cwd, prompt, signal)
)

let projectsPush = (list: ProjectMeta[]): void => {
  // replaced once a window exists
  void list
}

let projectsPushRevision = 0

async function pushProjects(): Promise<void> {
  const revision = ++projectsPushRevision
  const push = projectsPush
  const ownerId = mainWindowId
  const list = await projects.listGrouped()
  if (revision !== projectsPushRevision || push !== projectsPush || ownerId !== mainWindowId) return
  push(list)
}

function createWindow(): void {
  if (!hostOwner.isCurrent) return
  const win = new BrowserWindow({
    width: 1280,
    height: 820,
    minWidth: 900,
    minHeight: 560,
    title: 'Pion',
    ...windowEffects.windowOptions(),
    show: false,
    frame: false, // 自绘标题栏
    webPreferences: {
      preload: join(MODULE_DIR, '../preload/index.mjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false, // required for ESM preload scripts
      webviewTag: false,
      spellcheck: false
    }
  })

  bindBrowserSecurity(win)
  const ownerId = win.webContents.id
  mainWindowId = ownerId
  const windowEvents: HostEventSink = {
    isAlive: () => mainWindowId === ownerId && !win.isDestroyed() && !win.webContents.isDestroyed(),
    send: (channel, payload) => {
      if (windowEvents.isAlive()) win.webContents.send(channel, payload)
    }
  }
  bindCaptureDocument(win.webContents)
  const push = (list: ProjectMeta[]): void => {
    if (!win.isDestroyed()) win.webContents.send(IPC_EVENTS.Projects, list)
  }
  projectsPush = push
  void pushProjects().catch(() => console.error('[pion] 项目列表读取失败，已保留原文件。'))

  const pushMaximized = (): void => {
    if (!win.isDestroyed()) win.webContents.send(IPC_EVENTS.WindowState, win.isMaximized())
  }
  win.on('maximize', pushMaximized)
  win.on('unmaximize', pushMaximized)
  win.once('ready-to-show', () => {
    win.show()
    pushMaximized()
  })
  let captureCloseSettled = false
  let captureClosePending = false
  win.on('close', (event) => {
    if (captureCloseSettled || captureQuitSettled) return
    event.preventDefault()
    if (captureClosePending) return
    captureClosePending = true
    void Promise.allSettled([
      Promise.resolve().then(() => stopLocalCapture(ownerId)),
      Promise.resolve().then(() => terminals.disposeOwner(ownerId))
    ]).then(([capture, terminal]) => {
      if (capture.status === 'rejected') throw capture.reason
      if (terminal.status === 'rejected') throw terminal.reason
      if (capture.value.actualPending) return // Unknown physical exit stays quarantined.
      captureCloseSettled = true
      if (!win.isDestroyed()) win.close()
    }).catch(error => console.error('[pion] window resource close unverified:', error))
      .finally(() => { captureClosePending = false })
  })
  win.webContents.once('destroyed', () => {
    void stopLocalCapture(ownerId).catch(error => console.error('[pion] ComputerUse destroyed cleanup unverified:', error))
  })
  win.on('closed', () => {
    if (mainWindowId === ownerId) mainWindowId = undefined
    bridge.unbind(win)
    verification.unbind(windowEvents)
    workflows.unbind(windowEvents)
    git.unbind(windowEvents)
  })
  windowEffects.bind(win)
  terminals.bind(win)
  bridge.bind(win)
  verification.bind(windowEvents)
  workflows.bind(windowEvents)
  git.bind(windowEvents)

  win.webContents.on('did-fail-load', (_e, code, desc, url) => {
    console.error(`[pion] page load FAILED: ${code} ${desc} ${url}`)
  })
  win.webContents.on('render-process-gone', (_e, details) => {
    void stopLocalCapture(ownerId).catch(error => console.error('[pion] ComputerUse renderer cleanup unverified:', error))
    console.error(`[pion] renderer GONE: ${details.reason} ${details.exitCode ?? ''}`)
  })
  win.webContents.on('console-message', (event) => {
    if (event.level === 'warning' || event.level === 'error') {
      console.error(`[pion:renderer] ${event.message}`)
    }
  })

  if (process.env.ELECTRON_RENDERER_URL) {
    void win.loadURL(process.env.ELECTRON_RENDERER_URL)
  } else {
    void win.loadFile(join(MODULE_DIR, '../renderer/index.html'))
  }
}

function registerIpc(): void {
  const getMainWindowId = (): number | undefined => mainWindowId
  const handle: typeof ipcMain.handle = (channel, listener) => {
    domainIpcMain.handle(channel, async (event, ...args) => {
      const assertCurrent = captureIpcOwner(event, getMainWindowId)
      const value = await listener(event, ...args)
      assertCurrent()
      return value
    })
  }
  registerComputerUseIpc({
    ipcMain: domainIpcMain, service: computerUse, getMainWindowId,
    createLocalOwner: createLocalCaptureOwner,
    getLocalOwner: requireLocalCaptureOwner
  })
  handle(IPC.GetTheme, () => themeSettings.get())
  handle(IPC.SetTheme, (event, theme: unknown) => themeSettings.set(theme, captureIpcOwner(event, getMainWindowId)))
  handle(IPC.GetSubagentSettings, () => subagentSettings.get())
  handle(IPC.SetSubagentSettings, (event, settings: unknown) => subagentSettings.set(settings, captureIpcOwner(event, getMainWindowId)))
  registerWindowIpc({
    ipcMain: domainIpcMain,
    windowFromWebContents: (sender) => BrowserWindow.fromWebContents(sender),
    openExternal: (url) => shell.openExternal(url),
    windowEffects,
    terminals,
    questionSettings,
    getMainWindowId,
    reserveMutation: (operation) => bridge.withSessionOperation(operation)
  })
  registerSessionOrganizationIpc({ ipcMain: domainIpcMain, store: sessionOrganization, getMainWindowId })
  registerUsageIpc({ ipcMain: domainIpcMain, ledger: usageLedger, appSettings, getMainWindowId })
  registerAgentIpc({ ipcMain: domainIpcMain, bridge, projects, pushProjects, getMainWindowId,
    assertWorktreeDeletionIdle: (cwd) => {
      terminals.assertWorktreeDeletionIdle(cwd)
      workflows.assertWorktreeDeletionIdle(cwd)
      verification.assertWorktreeDeletionIdle(cwd)
    }
  })
  registerGitIpc({ ipcMain: domainIpcMain, git, getMainWindowId })

  // automatic verification --------------------------------------------------
  handle(IPC.VerificationDiscover, (_event, cwd: string, force?: boolean) =>
    verification.discover(cwd, force)
  )
  handle(IPC.VerificationRuns, (_event, cwd?: string, sessionPath?: string) =>
    verification.listRuns(cwd, sessionPath)
  )
  handle(
    IPC.VerificationStart,
    (_event, cwd: string, options?: StartVerificationOptions) => bridge.withSessionOperation(() => verification.start(cwd, options))
  )
  handle(IPC.VerificationRerun, (_event, runId: string) => bridge.withSessionOperation(() => verification.rerun(runId)))
  handle(IPC.VerificationCancel, (_event, runId: string) => verification.cancel(runId))
  handle(IPC.VerificationPolicyGet, (_event, cwd: string) => verification.getPolicy(cwd))
  handle(
    IPC.VerificationPolicySet,
    (_event, cwd: string, updates: Partial<Omit<VerificationPolicy, 'cwd'>>) =>
      verification.setPolicy(cwd, updates)
  )

  // bounded multi-agent workflows ------------------------------------------
  handle(IPC.WorkflowList, (_event, cwd?: string) => workflows.list(cwd))
  handle(IPC.WorkflowCreate, (_event, request) => bridge.withSessionOperation(() => workflows.create(request)))
  handle(IPC.WorkflowStart, (_event, id: string) => bridge.withSessionOperation(() => workflows.start(id)))
  handle(IPC.WorkflowApprovePlan, (_event, id: string) => bridge.withSessionOperation(() => workflows.approvePlan(id)))
  handle(IPC.WorkflowRepair, (_event, id: string) => bridge.withSessionOperation(() => workflows.repair(id)))
  handle(IPC.WorkflowWaiveTests, (_event, id: string) => bridge.withSessionOperation(() => workflows.waiveTests(id)))
  handle(IPC.WorkflowResume, (_event, id: string) => bridge.withSessionOperation(() => workflows.resume(id)))
  handle(IPC.WorkflowCancel, (_event, id: string) => workflows.cancel(id))
  handle(IPC.WorkflowMerge, (_event, id: string) => bridge.withSessionOperation(() => workflows.merge(id)))
  handle(IPC.WorkflowCleanup, (_event, id: string) => bridge.withSessionOperation(() => workflows.cleanup(id)))

  // plugin store --------------------------------------------------------------
  handle(IPC.PluginsCatalog, () => plugins.getCatalog())
  handle(IPC.PluginsInstalled, () => plugins.getInstalled())
  const changePlugin = async (event: Parameters<typeof captureIpcOwner>[0], source: string, action: 'install' | 'uninstall') => {
    const frameCurrent = captureIpcOwner(event, getMainWindowId)
    const result = await plugins[action](source, () => { hostOwner.assertCurrent(); frameCurrent() })
    if (hostOwner.isCurrent) bridge.notifyPluginResourcesChanged()
    return result
  }
  handle(IPC.PluginsInstall, (event, source: string) => changePlugin(event, source, 'install'))
  handle(IPC.PluginsUninstall, (event, source: string) => changePlugin(event, source, 'uninstall'))

  // app settings ------------------------------------------------------------------
  handle(IPC.GetCompletionNotifications, () => completionNotificationsEnabled)
  handle(IPC.SetCompletionNotifications, async (event, enabled: boolean) => {
    const assertCurrent = captureIpcOwner(event, getMainWindowId)
    await appSettings.setCompletionNotificationsEnabled(enabled === true, assertCurrent)
    assertCurrent()
    completionNotificationsEnabled = appSettings.completionNotificationsEnabled
  })

  // projects ----------------------------------------------------------------------
  handle(IPC.ProjectsList, () => projects.listGrouped())
  handle(IPC.ProjectsAdd, async (event, cwd: string) => {
    const assertCurrent = captureIpcOwner(event, getMainWindowId)
    await projects.touchCanonical(cwd)
    assertCurrent()
    await pushProjects()
    assertCurrent()
    return projects.listGrouped()
  })
  handle(IPC.ProjectsRemove, async (event, cwd: string) => {
    const assertCurrent = captureIpcOwner(event, getMainWindowId)
    await projects.removeCanonical(cwd)
    assertCurrent()
    await pushProjects()
    assertCurrent()
    return projects.listGrouped()
  })

  // misc --------------------------------------------------------------------------
  handle(IPC.ClipboardImage, async (event) => {
    const assertCurrent = captureIpcOwner(event, getMainWindowId)
    const items = await clipboard.read()
    assertCurrent()
    for (const item of items) {
      const mimeType = item.types.find((type) => type.startsWith('image/'))
      if (!mimeType) continue
      const blob = await item.getType(mimeType) as Blob
      assertCurrent()
      const data = await blob.arrayBuffer()
      assertCurrent()
      return { type: 'image' as const, data: Buffer.from(data).toString('base64'), mimeType }
    }
    return null
  })
  handle(IPC.PickWorkspace, async () => {
    const result = await dialog.showOpenDialog({
      properties: ['openDirectory', 'createDirectory'],
      title: '选择工作目录'
    })
    return result.canceled || result.filePaths.length === 0 ? null : result.filePaths[0]
  })
  handle(IPC.DefaultWorkspace, () => homedir())
}

void hostOwner.run(async () => {
  await app.whenReady()
  hostOwner.assertCurrent()
  profileWriter = await ProfileWriter.acquire(app.getPath('userData'))
  hostOwner.assertCurrent()
  profileServicesStarted = true
  settleProfileAdmission()
  const loads = await Promise.allSettled([
    appSettings.load().catch(() => {
      const message = 'Pion 设置读取失败，已保留原文件。本次使用默认设置，后续保存前会重新读取。'
      console.error(`[pion] ${message}`)
      if (hostOwner.isCurrent) dialog.showErrorBox('Pion 设置读取失败', message)
    }),
    bridge.loadToolPermissions(),
    verification.load().catch(console.warn),
    workflows.load().catch(console.warn)
  ])
  const errors = loads.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
  if (errors.length) throw new AggregateError(errors, '宿主初始化未完成')
  hostOwner.assertCurrent()
  completionNotificationsEnabled = appSettings.completionNotificationsEnabled
  usageLedger.setBackgroundCollectionEnabled(appSettings.usageBackgroundCollectionEnabled)
  registerIpc()
  nativeTheme.on('updated', () => { void windowEffects.refresh() })
  createWindow()

  app.on('activate', async () => {
    if (!hostOwner.isCurrent || computerUseQuitting || BrowserWindow.getAllWindows().length) return
    await windowShutdown.catch(() => undefined)
    if (hostOwner.isCurrent && !computerUseQuitting && BrowserWindow.getAllWindows().length === 0) createWindow()
  })
}).finally(settleProfileAdmission).catch(error => {
  if (hostOwner.isCurrent) {
    console.error('[pion] initialization failed:', error)
    app.quit()
  }
})

/** Join every cleanup even when an already-finished save failed. */
async function settleApplicationCleanup(operations: Array<() => unknown>): Promise<void> {
  const results = await Promise.allSettled(operations.map((operation) => Promise.resolve().then(operation)))
  let closeUnknown: unknown
  for (const result of results) {
    if (result.status !== 'rejected') continue
    console.error('[pion] application cleanup failed:', result.reason)
    // Resource owners explicitly retain unknown physical-close failures.
    // Pending operations stay joined above; ordinary save errors are settled.
    if (result.reason?.closeUnknown === true) closeUnknown ??= result.reason
  }
  if (closeUnknown) throw closeUnknown
}

let windowShutdown: Promise<void> = Promise.resolve()
app.on('window-all-closed', () => {
  if (captureQuitSettled) return
  // macOS keeps the application alive: only drain/stop reusable owners here.
  windowShutdown = windowShutdown.catch(() => undefined).then(() => settleApplicationCleanup([
    () => bridge.stop(), () => verification.flush(), () => workflows.flush()
  ]))
  void windowShutdown.catch((error) => console.error('[pion] window shutdown incomplete:', error))
  if (process.platform !== 'darwin') app.quit()
})

let captureQuitSettled = false
let captureQuitPending = false
app.on('before-quit', (event) => {
  usageLedger.stopBackgroundCollection()
  if (!captureQuitSettled) {
    event.preventDefault()
    computerUseQuitting = true
    if (!captureQuitPending) {
      captureQuitPending = true
      hostOwner.retire()
      bridge.retire()
      const resources = settleApplicationCleanup([
        async () => {
          try {
            const state = await stopLocalCapture()
            if (state.actualPending) throw Object.assign(new Error('ComputerUse helper close remains unknown'), { closeUnknown: true })
          } catch (error) {
            if (computerUse.getState().actualPending) throw Object.assign(new Error('ComputerUse helper close remains unknown'), { closeUnknown: true, cause: error })
            throw error
          }
        },
        () => windowShutdown.catch(() => undefined).then(() => settleApplicationCleanup([
          () => bridge.stop(),
          () => profileAdmission.then(() => profileServicesStarted
            ? settleApplicationCleanup([() => verification.shutdown(), () => workflows.shutdown()]) : undefined)
        ])),
        () => terminals.shutdown(), () => git.shutdown(), () => plugins.shutdown()
      ])
      void settleApplicationCleanup([
        () => resources,
        async () => {
          await resources.catch(() => undefined)
          await hostOwner.drain()
          if (!profileServicesStarted) return
          await settleApplicationCleanup([
            () => bridge.shutdownServices(), () => runStore.shutdown(), () => appSettings.shutdown(),
            () => subagentSettings.shutdown(), () => questionSettings.shutdown(), () => themeSettings.shutdown(),
            () => capabilitySettings.shutdown(), () => providerVisibility.shutdown(),
            () => projects.shutdown(), () => sessionOrganization.shutdown()
          ])
          await usageLedger.flush()
        }
      ]).then(async () => {
        toolReceiptArchive.close()
        if (profileWriter) await profileWriter.release(async () => {})
        captureQuitSettled = true
        app.quit()
      }).catch(error => console.error('[pion] shutdown unverified:', error))
        .finally(() => { captureQuitPending = false })
    }
    return
  }
  bridge.disposeSubagentSessions()
})
