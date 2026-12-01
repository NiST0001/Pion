import { app, BrowserWindow, clipboard, dialog, ipcMain, nativeTheme, Notification } from 'electron'
import { dirname, join, resolve } from 'node:path'
import { homedir, release } from 'node:os'
import { fileURLToPath } from 'node:url'
import { AgentBridge } from './agent/agent-bridge'
import { SqliteToolReceiptArchive } from './agent/tool-receipt-archive'
import { AppSettings } from './app-settings'
import { formatSessionCompletionNotification, formatToolPermissionNotification,
  type NotificationSessionContext, type SessionCompletionNotice } from './system-notifications'
import { RunStore } from './run-store'
import { getAgentDir } from '@earendil-works/pi-coding-agent'
import { UsageLedger } from './usage-ledger'
import { VerificationService } from './verification'
import { GitService } from './git-service'
import { ToolPermissionStore } from './tool-permissions'
import { VerificationWorkflowRunner, WorkflowManager } from './workflow-manager'
import { PluginManager } from './plugin-manager'
import { ProjectStore } from './projects'
import { IPC, IPC_EVENTS } from '../shared/ipc'
import { TerminalService } from './terminal-service'
import { bindBrowserSecurity } from './browser-security'
import { WindowEffectsService } from './window-effects'
import { SubagentSettingsStore } from './subagent-settings'
import { CapabilitySettingsStore } from './capability-settings'
import { QuestionSettingsStore } from './question-settings'
import { SessionOrganizationStore } from './session-organization'
import { registerSessionOrganizationIpc } from './ipc/session-organization'
import { ThemeSettingsStore } from './theme-settings'
import { ProviderVisibilityStore } from './provider-visibility'
import { registerAgentIpc } from './ipc/agent'
import { captureIpcOwner } from './ipc/owner'
import { registerUsageIpc } from './ipc/usage'
import { registerGitIpc } from './ipc/git'
import { registerWindowIpc } from './ipc/window'
import type {
  ProjectMeta,
  StartVerificationOptions,
  ToolPermissionRequest,
  VerificationPolicy
} from '../shared/types'

const MODULE_DIR = dirname(fileURLToPath(import.meta.url))
const userDataOverride = process.env.PION_USER_DATA_DIR?.trim()
if (userDataOverride) app.setPath('userData', resolve(userDataOverride))

const runStore = new RunStore(join(app.getPath('userData'), 'pion-runs.json'))
const usageLedger = new UsageLedger({
  ledgerPath: join(app.getPath('userData'), 'pion-usage-ledger.json'),
  sessionRoot: join(getAgentDir(), 'sessions')
})
const terminals = new TerminalService()
const appSettings = new AppSettings()
const subagentSettings = new SubagentSettingsStore()
const questionSettings = new QuestionSettingsStore()
const sessionOrganization = new SessionOrganizationStore()
const themeSettings = new ThemeSettingsStore()
let mainWindowId: number | undefined
const windowEffects = new WindowEffectsService(appSettings, {
  platform: process.platform, release: release(), ozonePlatform: app.commandLine.getSwitchValue('ozone-platform'),
  sessionType: process.env.XDG_SESSION_TYPE, desktop: process.env.XDG_CURRENT_DESKTOP,
  hasDisplay: Boolean(process.env.DISPLAY), hasWaylandDisplay: Boolean(process.env.WAYLAND_DISPLAY)
}, () => nativeTheme.shouldUseHighContrastColors)
const providerVisibility = new ProviderVisibilityStore(join(app.getPath('userData'), 'pion-provider-visibility.json'))
const bridge = new AgentBridge(runStore, appSettings, undefined, undefined, providerVisibility)
const toolReceiptArchive = new SqliteToolReceiptArchive()
bridge.configureToolReceiptArchive(toolReceiptArchive)
const capabilitySettings = new CapabilitySettingsStore(join(app.getPath('userData'), 'pion-capabilities.json'))
bridge.configureCapabilitySettings(capabilitySettings)
bridge.configureUsageLedger(usageLedger)
const verification = new VerificationService(join(app.getPath('userData'), 'pion-verification.json'))
const workflowPermissionStore = new ToolPermissionStore()
const workflows = new WorkflowManager({
  filePath: join(app.getPath('userData'), 'pion-workflows.json'),
  worktreeRoot: join(app.getPath('userData'), 'workflow-worktrees'),
  permissionExtensionPath: () => workflowPermissionStore.ensureExtension(),
  verification: new VerificationWorkflowRunner(verification),
  projectTrusted: (cwd) => bridge.getProjectTrust(cwd).decision === 'trusted'
})
terminals.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
workflows.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
verification.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
const git = new GitService()
const plugins = new PluginManager()
const projects = new ProjectStore()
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
      webviewTag: true,
      spellcheck: false
    }
  })

  bindBrowserSecurity(win)
  const ownerId = win.webContents.id
  mainWindowId = ownerId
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
  let windowCloseSettled = false
  let windowClosePending = false
  win.on('close', (event) => {
    if (windowCloseSettled || quitSettled) return
    event.preventDefault()
    if (windowClosePending) return
    windowClosePending = true
    void Promise.resolve().then(() => terminals.disposeOwner(ownerId)).then(() => {
      windowCloseSettled = true
      if (!win.isDestroyed()) win.close()
    }).catch(error => console.error('[pion] window resource close unverified:', error))
      .finally(() => { windowClosePending = false })
  })
  win.on('closed', () => {
    if (mainWindowId === ownerId) mainWindowId = undefined
    bridge.unbind(win)
    verification.unbind(win)
    workflows.unbind(win)
    git.unbind(win)
  })
  windowEffects.bind(win)
  terminals.bind(win)
  bridge.bind(win)
  verification.bind(win)
  workflows.bind(win)
  git.bind(win)

  win.webContents.on('did-fail-load', (_e, code, desc, url) => {
    console.error(`[pion] page load FAILED: ${code} ${desc} ${url}`)
  })
  win.webContents.on('render-process-gone', (_e, details) => {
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
    ipcMain.handle(channel, async (event, ...args) => {
      const assertCurrent = captureIpcOwner(event, getMainWindowId)
      const value = await listener(event, ...args)
      assertCurrent()
      return value
    })
  }
  handle(IPC.GetTheme, () => themeSettings.get())
  handle(IPC.SetTheme, (event, theme: unknown) => themeSettings.set(theme, captureIpcOwner(event, getMainWindowId)))
  handle(IPC.GetSubagentSettings, () => subagentSettings.get())
  handle(IPC.SetSubagentSettings, (event, settings: unknown) => subagentSettings.set(settings, captureIpcOwner(event, getMainWindowId)))
  registerWindowIpc({
    ipcMain,
    windowFromWebContents: (sender) => BrowserWindow.fromWebContents(sender),
    windowEffects,
    terminals,
    questionSettings,
    getMainWindowId,
    reserveMutation: (operation) => bridge.withSessionOperation(operation)
  })
  registerSessionOrganizationIpc({ ipcMain, store: sessionOrganization, getMainWindowId })
  registerUsageIpc({ ipcMain, ledger: usageLedger, appSettings, getMainWindowId })
  registerAgentIpc({ ipcMain, bridge, projects, pushProjects, getMainWindowId,
    assertWorktreeDeletionIdle: (cwd) => {
      terminals.assertWorktreeDeletionIdle(cwd)
      workflows.assertWorktreeDeletionIdle(cwd)
      verification.assertWorktreeDeletionIdle(cwd)
    }
  })
  registerGitIpc({ ipcMain, git, getMainWindowId })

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
  handle(IPC.PluginsInstall, (_event, source: string) => plugins.install(source))
  handle(IPC.PluginsUninstall, (_event, source: string) => plugins.uninstall(source))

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

app.whenReady().then(async () => {
  await Promise.all([
    appSettings.load().catch(() => {
      const message = 'Pion 设置读取失败，已保留原文件。本次使用默认设置，后续保存前会重新读取。'
      console.error(`[pion] ${message}`)
      dialog.showErrorBox('Pion 设置读取失败', message)
    }),
    bridge.loadToolPermissions(),
    verification.load().catch(console.warn),
    workflows.load().catch(console.warn)
  ])
  completionNotificationsEnabled = appSettings.completionNotificationsEnabled
  usageLedger.setBackgroundCollectionEnabled(appSettings.usageBackgroundCollectionEnabled)
  registerIpc()
  nativeTheme.on('updated', () => { void windowEffects.refresh() })
  createWindow()

  app.on('activate', async () => {
    if (quitting || BrowserWindow.getAllWindows().length) return
    await windowShutdown.catch(() => undefined)
    if (!quitting && BrowserWindow.getAllWindows().length === 0) createWindow()
  })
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
  if (quitSettled) return
  // macOS keeps the application alive: only drain/stop reusable owners here.
  windowShutdown = windowShutdown.catch(() => undefined).then(() => settleApplicationCleanup([
    () => bridge.stop(), () => verification.flush(), () => workflows.flush()
  ]))
  void windowShutdown.catch((error) => console.error('[pion] window shutdown incomplete:', error))
  if (process.platform !== 'darwin') app.quit()
})

let quitting = false
let quitSettled = false
let quitPending = false
app.on('before-quit', (event) => {
  usageLedger.stopBackgroundCollection()
  if (!quitSettled) {
    event.preventDefault()
    quitting = true
    if (!quitPending) {
      quitPending = true
      const resources = settleApplicationCleanup([
        // Wait for admitted window cleanup, then ask current owners again.
        // A settled prior rejection is not a fresh unknown-close receipt.
        () => windowShutdown.catch(() => undefined).then(() => settleApplicationCleanup([
          () => bridge.stop(), () => verification.shutdown(), () => workflows.shutdown()
        ])),
        () => terminals.shutdown(),
        () => appSettings.shutdown(),
        () => subagentSettings.shutdown(),
        () => questionSettings.shutdown(),
        () => themeSettings.shutdown(),
        () => capabilitySettings.shutdown(),
        () => providerVisibility.shutdown(),
        () => projects.shutdown(),
        () => sessionOrganization.shutdown()
      ])
      // Final usage collection follows all admitted work, including finished
      // save failures. Genuine unknown resources still reject the final join.
      void settleApplicationCleanup([
        () => resources,
        async () => { await resources.catch(() => undefined); await usageLedger.flush() }
      ]).then(() => {
        toolReceiptArchive.close()
        quitSettled = true
        app.quit()
      }).catch(error => console.error('[pion] shutdown unverified:', error))
        .finally(() => { quitPending = false })
    }
    return
  }
  bridge.disposeSubagentSessions()
})
