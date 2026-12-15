import { isAbsolute, join, relative, resolve, sep } from 'node:path'
import { NativeTextTransport, needsTextDownload } from './native/conversation/text-transport'
import { APP_VERSION } from '../shared/app-metadata'
import { RELEASE_NOTES } from '../shared/release-notes'
import { createNativePreferencesDomain } from './native/business/preferences'
import { NATIVE_TEXT_METHODS, type NativeTextMethod } from '../shared/desktop-protocol/native-text-transport'
import type { NativeDraftKey } from '../shared/desktop-protocol/native-drafts'
import { AsyncLocalStorage } from 'node:async_hooks'
import { realpath, stat } from 'node:fs/promises'
import { homedir } from 'node:os'
import { NativeClipboardBroker } from './native/system/clipboard'
import { AgentBridge } from '../main/agent/agent-bridge'
import { SqliteToolReceiptArchive } from '../main/agent/tool-receipt-archive'
import { PluginManager } from '../main/plugin-manager'
import { TerminalService } from '../main/terminal-service'
import { createNativePtyLoader } from './native/system/node-pty'
import { createNativeP6TerminalDomain } from './native/business/terminal'
import { NativeNotificationService } from './native/system/notifications'
import { createNativeNotificationSettingsDomain } from './native/system/notification-settings'
import { createNativeP5PluginsDomain } from './native/business/plugins'
import { AppSettings } from '../main/app-settings'
import { ThemeSettingsStore } from '../main/theme-settings'
import { CapabilitySettingsStore } from '../main/capability-settings'
import type { CapabilitySettingsUpdate } from '../shared/capability-settings'
import { ProviderVisibilityStore } from '../main/provider-visibility'
import { SubagentSettingsStore, subagentSettingsFilePath } from '../main/subagent-settings'
import { SessionOrganizationStore, sessionOrganizationFilePath } from '../main/session-organization'
import { createNativeBusinessService, NativeBusinessPublicationRetiredError } from './native/business/registry'
import type { NativeBusinessContext } from './native/business/types'
import { NATIVE_DIAGNOSTICS_OPERATION, type NativeCommandDiagnostics } from '../shared/desktop-protocol/native-command-diagnostics'
import { createNativeP4CommandSource } from './native/business/command-source'
import { createNativeP4CommandsDomain, executeNativeP4ComposerCommand } from './native/business/commands'
import { createNativeP4SessionEffects, publishNativeSessionEffectResponse, SESSION_EFFECT_OPERATIONS } from './native/business/session-effects'
import { createNativeP4Destinations } from './native/business/destinations'
import { createNativeWorktreeHelperScope } from './native/business/worktree-helper'
import { createNativeP4WorktreeSource } from './native/business/worktree-source'
import { createNativeP4ModelsDomain } from './native/business/models'
import { createNativeModelCatalog, describeNativeCatalogSdkPaths, type NativeCatalogFixedPaths, type NativeModelCatalogMetadata } from './native/business/model-catalog'
import { createNativeP4AuthController, type NativeP4AuthController } from './native/business/auth'
import { createNativeP4AuthSourcePorts } from './native/business/auth-source'
import { createNativeP4SessionSource, type NativeP4SessionSelectionReceipt } from './native/business/session-source'
import { createNativeP4CapabilitiesDomain } from './native/business/capabilities'
import { createNativeP4TasksDomain } from './native/business/tasks'
import { createNativeP4GitDomain } from './native/business/git'
import { createNativeP4GitSource } from './native/business/git-source'
import { isNativeGitConflictMutation } from '../shared/desktop-protocol/native-p4-git'
import { CommandRunner } from '../main/command-runner'
import { createNativeP4VerificationDomain } from './native/business/verification'
import { createNativeP4SessionsDomain } from './native/business/sessions'
import { createNativeSessionRewind } from './native/business/session-rewind'
import { createNativeP4UsageDomain } from './native/business/usage'
import { ProjectStore } from '../main/projects'
import { BotCollection } from '../main/bots/collection'
import { readCapabilityResources } from '../main/capability-catalogue'
import { createBotsDomain } from './native/business/bots'
import { createCreationDomain } from './native/business/creation'
import { createCreationPeople } from './native/business/creation-people'
import type { ProjectWorktreeRegistry } from '../main/git'
import { QuestionSettingsStore, questionSettingsFilePath } from '../main/question-settings'
import { RunStore } from '../main/run-store'
import { UsageLedger } from '../main/usage-ledger'
import { checkDirectories, directoryProof } from '../main/usage-ledger-store'
import { GitService } from '../main/git-service'
import { VerificationService } from '../main/verification'
import type { AgentHostWindow } from './agent-host'
import type { HostEventSink } from './event-sink'
import { IPC_EVENTS } from '../shared/ipc'
import { AGENT_METHODS, validateAgentRequest, type AgentDomainParameters, type AgentRequest, type CreationProjectChange, type ParsedAgentRequest } from '../shared/desktop-protocol/agent'
import { ConnectionOwner } from './connection-owner'
import { NativeHistoryReader } from './native/conversation/history-reader'
import { scopedHistoryGuards } from './native/conversation/history-transfer'
import { createLiveToolSummaries } from './native/conversation/tool-summary'
import { createNativeWorkspaceService, readCatalogWorktrees } from './native/conversation/workspace'
import { createNativeProjectCatalog, type CatalogPublication } from './native/conversation/project-catalog'
import { createNativeProjectPicker } from './native/conversation/project-picker'
import { createNativeConversationService } from './native/conversation/conversation'
import { NativeReadingStore } from './native/conversation/reading-store'
import { NativeDisplaySettingsStore, verifyNativeDisplayFavoriteTarget } from './native/system/display-settings'
import { NativeAttachmentStore } from './native/media/attachments'
import { isNativeClipboardNonce } from '../shared/desktop-protocol/native-attachments'
import { NativeReferenceService } from './native/media/references'
import { NativeTextReferenceStore, rebindNativeInputScopes } from './native/media/text-references'
import type { NativeTextReferencePreview } from '../shared/desktop-protocol/native-text-references'
import { NativeAttachmentPreviewService } from './native/media/attachment-preview'
import { NativeJpegPreviewWorker } from './native/media/jpeg-preview-worker'
import { NativeDraftStore } from './native/conversation/draft-store'
import { NativeRemoteResourceService } from './native/media/remote-resources'
import { createNativeGeneratedImageService } from './native/media/generated-image-service'
import { createNativeDraftService } from './native/conversation/draft-service'
import { NativeSystemUrlOpener } from './native/system/system-url'
import { createNativeQueueService } from './native/conversation/queue'
import { sameTarget, type NativeConversationTarget } from '../shared/desktop-protocol/native-conversation'
import type { ImageContent, QueuedMessageEditResult } from '../shared/types'
import { describeAgentSdkPaths } from './agent-sdk-paths'
import { createNodeAgentRuntime } from './agent-runtime'
import { AGENT_READ_ONLY_METHODS, agentReadOnlyMode, createReadOnlyAgentRuntime, isAgentReadOnlyMethod } from './agent-read-only'

export interface AgentServicePaths { userData: string; sdkAgentDir: string; nodeExecutable: string; runtimeEntry: string; readOnly?: boolean; previewExecutable?: string; externalOpener?: string; nodePtyRoot?: string; notificationExecutable?: string; catalogSdkPaths?: NativeCatalogFixedPaths; clipboardWindow?: string }
export type AgentEventSink = (channel: string, value: unknown) => void
// Native views read run/checkpoint records from their existing Store owners;
// Run telemetry is projected by Bridge before it reaches the native surface.
const eventChannels = new Set<string>([IPC_EVENTS.AgentEvent, IPC_EVENTS.AgentStatus,
  IPC_EVENTS.AgentState, IPC_EVENTS.AgentSessions, IPC_EVENTS.AgentRunningSessions,
  IPC_EVENTS.AgentUnreadSessions, IPC_EVENTS.ToolPermissionRequests, IPC_EVENTS.ExtensionUiRequests,
  IPC_EVENTS.GitSnapshot, IPC_EVENTS.VerificationRuns, IPC_EVENTS.VerificationLog,
  IPC_EVENTS.ModelProviderAuthState])
function absolute(path: string): void {
  if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) throw new Error('Explicit absolute host path required')
}

/** In-process callers supply objects; the G1 pipe already parsed the original frame. */
export async function openAgentService(paths: AgentServicePaths, publish: AgentEventSink) {
  const readOnly = paths.readOnly
  const service = await openAgentPipeService(paths, publish)
  return { ...service, async request(request: AgentRequest, publication?: CatalogPublication) {
    if (readOnly && !isAgentReadOnlyMethod(request.method)) throw new Error('Read-only method rejected')
    return service.request(validateAgentRequest(request), publication)
  } }
}

/** The surface and its frame are host-created, live for exactly one private connection. */
export async function openAgentPipeService(paths: AgentServicePaths, publish: AgentEventSink) {
  const readOnly = agentReadOnlyMode(paths.readOnly)
  paths = Object.freeze({ userData: paths.userData, sdkAgentDir: paths.sdkAgentDir,
    nodeExecutable: paths.nodeExecutable, runtimeEntry: paths.runtimeEntry, readOnly, previewExecutable: paths.previewExecutable, externalOpener: paths.externalOpener,
    nodePtyRoot: paths.nodePtyRoot, notificationExecutable: paths.notificationExecutable, clipboardWindow: paths.clipboardWindow,
    catalogSdkPaths: paths.catalogSdkPaths === undefined ? undefined : describeNativeCatalogSdkPaths(paths.catalogSdkPaths) })
  for (const path of [paths.userData, paths.sdkAgentDir, paths.nodeExecutable, paths.runtimeEntry]) absolute(path)
  if (paths.previewExecutable !== undefined) {
    absolute(paths.previewExecutable)
    if (readOnly) throw new Error('Read-only preview executable forbidden')
  }
  if (paths.externalOpener !== undefined) {
    absolute(paths.externalOpener)
    if (readOnly) throw new Error('Read-only external opener forbidden')
  }
  for (const path of [paths.nodePtyRoot, paths.notificationExecutable]) {
    if (path !== undefined) { absolute(path); if (readOnly) throw new Error('Read-only system helper forbidden') }
  }
  const clipboardWindow = paths.clipboardWindow
  if (clipboardWindow !== undefined && (readOnly || process.platform !== 'linux' || !isNativeClipboardNonce(clipboardWindow))) throw new Error('Invalid clipboard window capability')
  // A user may point Pi at a symlinked config root. Anchor the existing
  // directory once so the SDK, discovery and no-follow history reader agree.
  // Leave a new root absent until ordinary SDK use; never chmod an old root.
  const sdkRoot = readOnly ? paths.sdkAgentDir : await realpath(paths.sdkAgentDir).catch((error: NodeJS.ErrnoException) => {
    if (error.code === 'ENOENT') return undefined
    throw error
  })
  if (!readOnly && sdkRoot !== undefined && !(await stat(sdkRoot)).isDirectory()) throw new Error('Expected SDK directory')
  const sdk = describeAgentSdkPaths(sdkRoot ?? paths.sdkAgentDir)
  // Pin existing aliases without creating a root or taking a profile-wide lease.
  const userData = await realpath(paths.userData).catch((error: NodeJS.ErrnoException) => {
    if (error.code === 'ENOENT') return resolve(paths.userData)
    throw error
  })
  const owner = new ConnectionOwner()
  const assertCurrent = () => owner.assertCurrent()
  const verifyConnection = async () => assertCurrent()
  const hasSystemOpener = !readOnly && (paths.externalOpener !== undefined || process.platform === 'linux')
  const externalOpener = hasSystemOpener ? new NativeSystemUrlOpener(paths.externalOpener, assertCurrent) : undefined
  const terminal = readOnly ? undefined : new TerminalService(paths.nodePtyRoot
    ? createNativePtyLoader({ addonRoot: paths.nodePtyRoot, nodeExecutable: paths.nodeExecutable })
    : undefined)
  terminal?.bindOwner(1, { isDestroyed: () => !owner.isCurrent, send: () => {} })
  const notifications = readOnly ? undefined : new NativeNotificationService({
    executable: paths.notificationExecutable, assertCurrent: () => owner.assertCurrent(),
    assertRequestCurrent: (request, context) => bridge.assertNativeNotificationRequest(request, context)
  })
  let nativeAuth: NativeP4AuthController | undefined
  let nativeSelectionReceipt: NativeP4SessionSelectionReceipt | null = null
  let nativeViewEpoch: number | undefined
  let modelView = {}
  const nativeDocument = Object.freeze({})
  let nativeDocumentClosed = false
  const historyImageGuard = scopedHistoryGuards(() => {
    if (nativeDocumentClosed) throw new Error('Native history image view retired')
  })
  let clipboard: NativeClipboardBroker | undefined
  let clipboardDocumentId: string | undefined
  let clipboardEpoch: number | undefined
  let clipboardRequestHighWater = 0
  const clipboardRequests = new WeakSet<object>()
  const originalRequest = new AsyncLocalStorage<AgentRequest>()
  const privateCopyInvocation = new AsyncLocalStorage<{ request: AgentRequest; requestId: number; assertCurrent(): void }>()
  const publishNativeAuth = () => {
    if (readOnly || !owner.isCurrent || !nativeAuth) return
    try { publish(IPC_EVENTS.ModelProviderAuthState, nativeAuth.read()) }
    catch { /* only current, complete source projections can enter G1 */ }
  }
  // Fixed connection root; no reader or SDK session is opened by status/initialization.
  let historyReader: NativeHistoryReader | undefined
  const getHistoryReader = (): NativeHistoryReader => {
    if (!historyReader) {
      historyReader = new NativeHistoryReader(sdk.agentDir,
        readOnly ? undefined : (sessionPath, guard) => bridge.getSessionHistorySnapshot(sessionPath, guard))
      if (!readOnly && (nativeConversationUsed || nativeDocumentClosed)) {
        historyReader.selectSdkSource(nativeDocumentClosed ? null : conversation.selectedTarget())
      }
    }
    return historyReader
  }
  const runStore = new RunStore(join(userData, 'pion-runs.json'))
  const settings = new AppSettings(join(userData, 'pion-settings.json'))
  const visibility = new ProviderVisibilityStore(join(userData, 'pion-provider-visibility.json'))
  const capability = new CapabilitySettingsStore(join(userData, 'pion-capabilities.json'))
  const questionSettings = new QuestionSettingsStore(() => questionSettingsFilePath(userData))
  const projects = new ProjectStore(userData)
  const subagents = new SubagentSettingsStore(() => subagentSettingsFilePath(userData))
  const organization = new SessionOrganizationStore(() => sessionOrganizationFilePath(userData))
  const ledger = new UsageLedger({ ledgerPath: join(userData, 'pion-usage-ledger.json'), sessionRoot: sdk.sessions })
  // Cold construction only: the explicit Models snapshot opens credential-blind metadata.
  const catalog = createNativeModelCatalog({ agentDir: sdk.agentDir, fixedPaths: paths.catalogSdkPaths })
  const usageDomain = createNativeP4UsageDomain({ ledger: {
    getOverview: query => ledger.getDisplayOverview(query),
    setBackgroundCollectionEnabled: enabled => { owner.assertCurrent(); ledger.setBackgroundCollectionEnabled(enabled) }
  }, settings: {
    load: () => settings.load(),
    get usageBackgroundCollectionEnabled() { return settings.usageBackgroundCollectionEnabled },
    setUsageBackgroundCollectionEnabled: (enabled, guard) => settings.setUsageBackgroundCollectionEnabled(enabled, () => {
      owner.assertCurrent(); guard?.()
    })
  }, preference: {
    readStartDay: () => settings.usageBillingStartDay,
    saveStartDay: (day, guard) => settings.setUsageBillingStartDay(day, () => { owner.assertCurrent(); guard() })
  } })
  const runtimeFactory = readOnly ? createReadOnlyAgentRuntime(paths.runtimeEntry)
    : createNodeAgentRuntime({ nodeExecutable: paths.nodeExecutable, cliPath: paths.runtimeEntry })
  const bots = readOnly ? undefined : new BotCollection(userData, sdk.agentDir)
  const resourcesChanged = () => { if (owner.isCurrent) bridge.notifyPluginResourcesChanged() }
  const creation = bots && createCreationDomain({
    userData, agentDir: sdk.agentDir,
    changed: () => { if (owner.isCurrent) bridge.notifyPluginResourcesChanged('creation') },
    progress(value) {
      if (!owner.isCurrent || nativeDocumentClosed) return
      try { publish(IPC_EVENTS.CreationRenderProgress, value) }
      catch { /* Completion still belongs to the export request. */ }
    },
    committed({ projectId, revision }: CreationProjectChange) {
      if (!owner.isCurrent || nativeDocumentClosed) return
      try { publish(IPC_EVENTS.CreationProjectChanged, { projectId, revision }) }
      catch { /* A display hint cannot change the committed edit's outcome. */ }
    },
    ...createCreationPeople({ bots, destinations: () => destinations.list(assertCurrent),
      sessions: cwd => bridge.listSidebarMetadata(cwd) })
  })
  const bridge: AgentBridge = new AgentBridge(runStore, settings, undefined, undefined, visibility, {
    userDataPath: () => userData, sdkAgentDirPath: () => sdk.agentDir,
    nativeScopedEvents: !readOnly, nativeProviderAuth: !readOnly, bots, creation,
    ...(!readOnly ? { writeClipboardText: (text: string, source?: { lastReplySource: object; context: object; assertCurrent(): void }) => {
      const invocation = privateCopyInvocation.getStore()
      if (!invocation || !source || !clipboard || nativeDocumentClosed) throw new Error('Clipboard source unavailable')
      invocation.assertCurrent(); source.assertCurrent()
      return clipboard.requestCopy({ command: '/copy', owner, document: nativeDocument,
        request: invocation.request, requestId: invocation.requestId,
        lastReplySource: source.lastReplySource, context: source.context,
        assertCurrent: () => { invocation.assertCurrent(); source.assertCurrent() } }, text)
    } } : { writeClipboardText: () => { throw new Error('Clipboard unavailable') } }),
    openExternal: async () => { throw new Error('External URL unavailable') }
  }, runtimeFactory)
  const git = new GitService()
  // The original service synchronously emits its own write readback. Conflict
  // routes publish only after the domain independently checks that snapshot.
  const nativeConflictReadback = new AsyncLocalStorage<true>()
  const verification = new VerificationService(join(userData, 'pion-verification.json'))
  terminal?.setMutationGuard(() => bridge.assertWorktreeMutationAvailable())
  const notificationListeners = notifications ? [
    bridge.onSessionCompleted((info, assertSource) => {
      if (owner.isCurrent && settings.completionNotificationsEnabled && notifications.snapshot().available) {
        void notifications.completion(info, () => {
          assertSource()
          if (!settings.completionNotificationsEnabled) throw new Error('Completion notification disabled')
        }).catch(() => {})
      }
    }),
    bridge.onToolPermissionRequested((request, context) => {
      if (context?.origin && owner.isCurrent && notifications.snapshot().available) {
        void notifications.permission(request, context).catch(() => {})
      }
    })
  ] : []
  const assertVerificationTrusted = (cwd: string) => {
    if (bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Project trust required')
  }
  verification.setMutationGuard(cwd => {
    owner.assertCurrent()
    assertVerificationTrusted(cwd)
    bridge.assertWorktreeMutationAvailable()
  })
  const unsubscribeVerificationCompletion = bridge.onRunCompleted(run => {
    if (owner.isCurrent) return verification.handleAgentRunCompleted(run)
  })
  verification.setAutoRepairHandler((run, prompt, signal, guard, register) =>
    bridge.withSessionOperation(() => bridge.startVerificationRepair(
      run.sessionPath, run.cwd, prompt, signal, guard, register, run.sourceRunId
    )))
  bridge.configureCapabilitySettings(capability)
  const pluginHome = process.env.HOME
  const plugins = readOnly ? undefined : new PluginManager({
    getAgentDir: () => sdk.agentDir,
    nodeExecutable: () => paths.nodeExecutable,
    homeDir: () => {
      if (!pluginHome || !isAbsolute(pluginHome) || pluginHome.includes('\0')) throw new Error('Explicit plugin HOME unavailable')
      return pluginHome
    }
  })
  bridge.configureQuestionSettings(questionSettings)
  bridge.configureUsageLedger(ledger)
  const toolReceiptArchive = readOnly ? undefined : new SqliteToolReceiptArchive()
  if (toolReceiptArchive) bridge.configureToolReceiptArchive(toolReceiptArchive)
  const toolSummaries = createLiveToolSummaries()
  const frame = { get detached() { return !owner.isCurrent } }
  const surface: AgentHostWindow = {
    isDestroyed: () => !owner.isCurrent,
    webContents: { id: 1, mainFrame: frame, isDestroyed: () => !owner.isCurrent,
      send(channel: string, ...args: unknown[]) {
        // Native telemetry is a batched wakeup. Sample the current backend now.
        if (channel === IPC_EVENTS.AgentRunTelemetry && owner.isCurrent && !readOnly && !nativeDocumentClosed) {
          const sample = bridge.activeNativeMetrics()
          if (sample) publish(channel, sample)
          return
        }
        // Coalesce child activity on the native side. Read only the open child's text.
        if (channel === IPC_EVENTS.SubagentSessions) {
          if (owner.isCurrent && !readOnly && !nativeDocumentClosed) publish(channel, null)
          return
        }
        // Native auth exclusively publishes controller-whitelisted global state.
        // The legacy facade contains raw URLs and never crosses this G1 path.
        if (channel === IPC_EVENTS.ModelProviderAuthState) { publishNativeAuth(); return }
        if (channel === IPC_EVENTS.ExtensionUiRequests && Array.isArray(args[0])) {
          args[0] = args[0].filter(request => request?.source !== 'provider-auth')
        }
        if (owner.isCurrent && eventChannels.has(channel)) {
          if (!readOnly && !nativeDocumentClosed && channel === IPC_EVENTS.AgentEvent && args.length === 1) {
            toolSummaries.observe(args[0], nativeSelectionReceipt)
          }
          publish(channel, args.length === 1 ? args[0] : args)
        }
      } }
  }
  const events: HostEventSink = {
    isAlive: () => owner.isCurrent && !surface.isDestroyed() && !surface.webContents.isDestroyed()
      && surface.webContents.mainFrame === frame && !frame.detached,
    send: (channel, payload) => {
      if (channel === IPC_EVENTS.GitSnapshot && nativeConflictReadback.getStore()) return
      if (events.isAlive() && eventChannels.has(channel)) publish(channel, payload)
    }
  }
  // The surface is private to this connection. Requests carry no sender or
  // frame identity; the same connection owner guards admission and publication.
  const invokeOwned = <T>(operation: () => T | Promise<T>): T | Promise<T> => {
    assertCurrent()
    const value = operation()
    return value instanceof Promise ? value.then(result => { assertCurrent(); return result }) : value
  }
  const invokeSessionOperation = <T>(operation: () => T | Promise<T>) =>
    invokeOwned(() => bridge.withSessionOperation(() => { assertCurrent(); return operation() }))
  const agentOperations = {
    start: (cwd: string) => invokeSessionOperation(async () => {
      const result = await bridge.start(cwd)
      assertCurrent()
      if (!bots?.sessionDirectory(cwd)) await projects.touchCanonical(cwd)
      assertCurrent()
      return result
    }),
    switchSession: (path: string) => invokeSessionOperation(() => bridge.switchSession(path)),
    newSession: () => invokeSessionOperation(() => bridge.newSession()),
    setMode: (mode: 'build' | 'plan') => invokeSessionOperation(() => bridge.setMode(mode)),
    setYolo: (enabled: boolean) => invokeSessionOperation(() => bridge.setYoloMode(enabled)),
    getProjectTrust: (cwd: string) => invokeOwned(() => bridge.getProjectTrust(cwd))
  }
  const attachments = new NativeAttachmentStore(owner)
  const references = new NativeReferenceService(owner)
  const textReferences = new NativeTextReferenceStore(owner)
  const jpegPreview = readOnly ? undefined : new NativeJpegPreviewWorker(owner, paths.previewExecutable)
  const remoteOperations = new Set<NativeRemoteResourceService>()
  const ordinaryOpener = hasSystemOpener ? new NativeSystemUrlOpener(paths.externalOpener, assertCurrent) : undefined
  const remoteOpen = new NativeRemoteResourceService(owner, { externalOpener: ordinaryOpener })
  const remoteResources = () => new NativeRemoteResourceService(owner, readOnly ? {} : {
    jpegEncoder: new NativeJpegPreviewWorker(owner, paths.previewExecutable)
  })
  const attachmentPreview = new NativeAttachmentPreviewService(owner, (target, id, guard) =>
    attachments.snapshot(owner, [id], conversation.canonicalTarget(target), guard)[0], undefined, jpegPreview)
  const retainedQueueEdits = new Map<string, QueuedMessageEditResult>()
  const nativeReading = new NativeReadingStore(join(userData, 'pion-native-reading.json'))
  const nativeTheme = new ThemeSettingsStore(() => join(userData, 'pion-theme.json'))
  const nativeDisplay = new NativeDisplaySettingsStore(join(userData, 'pion-native-display.json'), undefined, () => nativeTheme.get())
  const draftStore = new NativeDraftStore(userData)
  const workspace = createNativeWorkspaceService({ projects })
  let catalogWorktrees = new Map<string, ProjectWorktreeRegistry>()
  const projectCatalog = readOnly ? undefined : createNativeProjectCatalog({
    listProjects: () => {
      const snapshot = new Map<string, ProjectWorktreeRegistry>()
      catalogWorktrees = snapshot
      return projects.listGrouped((cwd, registry) => { snapshot.set(cwd, registry) })
    },
    readWorktrees: (cwd, guard) => readCatalogWorktrees(cwd, guard, catalogWorktrees.get(cwd)),
    listSessions: cwd => bridge.listSidebarMetadata(cwd),
    streamSessions: cwd => bridge.streamSidebarMetadata(cwd)
  })
  const assertProjectCatalog = () => {
    owner.assertCurrent()
    if (nativeDocumentClosed || !projectCatalog) throw new Error('Native project catalog unavailable')
  }
  const projectPicker = createNativeProjectPicker(projects)
  const assertProjectPicker = () => {
    owner.assertCurrent()
    if (nativeDocumentClosed) throw new Error('Native project picker retired')
  }
  let nativeConversationUsed = false
  const legacyMutations = new Set(['agent.start', 'agent.stop', 'agent.send', 'agent.queue', 'agent.abort',
    'agent.mode.set', 'agent.yolo.set', 'session.switch', 'session.new'])
  const invokeConversation = async (method: string, params: unknown, onAccepted?: () => void, onInvoked?: () => void): Promise<unknown> => {
    owner.assertCurrent()
    const p = params as Record<string, unknown>
    // Preserve the actual RPC acceptance receipt inside the conversation ledger.
    // Service/pipe publication remains owner-fenced after this operation resolves.
    if (method === 'agent.send' || method === 'agent.queue' || method === 'agent.abort') {
      return bridge.withSessionOperation(() => {
        owner.assertCurrent()
        if (method === 'agent.abort') return bridge.abortNativeConversation(p.target as NativeConversationTarget, p.expectedBackendId as string | undefined)
        if (typeof p.expectedBackendId === 'string') return bridge.dispatchNativePrepared(
          p.target as NativeConversationTarget, p.expectedBackendId, method === 'agent.send' ? 'send' : 'queue',
          p.message as string, p.images as ImageContent[] | undefined, onAccepted, onInvoked)
        return method === 'agent.send' ? bridge.send(p.message as string, p.images as ImageContent[] | undefined, undefined, onAccepted, onInvoked)
          : bridge.queue(p.message as string, p.images as ImageContent[] | undefined, undefined, onAccepted, onInvoked)
      })
    }
    if (method === 'session.state') {
      const value = await bridge.getNativeConversationState(p.target as NativeConversationTarget)
      owner.assertCurrent()
      return value
    }
    let operation: unknown
    switch (method) {
      case 'agent.start': operation = agentOperations.start(p.cwd as string); break
      case 'session.switch': operation = agentOperations.switchSession(p.sessionPath as string); break
      case 'session.new': operation = agentOperations.newSession(); break
      case 'agent.mode.set': operation = agentOperations.setMode(p.mode as 'build' | 'plan'); break
      // The conversation fallback may turn YOLO off, but never enables it.
      case 'agent.yolo.set': operation = agentOperations.setYolo(false); break
      case 'project.trust.get': operation = agentOperations.getProjectTrust(p.cwd as string); break
      default: throw new Error('Native conversation operation unavailable')
    }
    const value = await operation
    owner.assertCurrent()
    return value
  }
  const assertConversationInput = (guard: () => void) => {
    guard()
    if (readOnly || nativeDocumentClosed) throw new Error('Conversation input retired')
  }
  const conversation = createNativeConversationService({ invoke: invokeConversation,
    assertCurrent: () => owner.assertCurrent(),
    tracksSendInvocation: true,
    selectionAccepted: (intent, logicalSelectionChanged, viewEpoch) => {
      nativeConversationUsed = true
      drafts.selected(intent)
      textTransport.retireStale()
      if (logicalSelectionChanged || nativeViewEpoch !== viewEpoch) businessSelectionIncarnation++
      if (nativeViewEpoch !== viewEpoch) modelView = {}
      nativeViewEpoch = viewEpoch
      refreshNativeSelectionReceipt()
    },
    prepare: (target, guard, expectedBackendId) => bridge.withSessionOperation(() =>
      bridge.prepareNativeConversation(target, () => assertConversationInput(guard), { expectedBackendId })),
    captureSend: async (target, guard) => {
      const check = () => {
        guard()
        if (readOnly || nativeDocumentClosed) throw new Error('Conversation input retired')
      }
      check()
      const lease = await bridge.captureNativeConversationSend(target, check)
      return { ...lease, dispatch: (kind, message, images, accepted, onInvoked) =>
        bridge.withSessionOperation(() => lease.dispatch(kind, message, images, accepted, onInvoked)) }
    },
    prepareNew: (target, mode, guard) => bridge.withSessionOperation(() => bridge.prepareNativeNewConversation(target, mode, () => {
      guard()
      if (readOnly || nativeDocumentClosed) throw new Error('Draft startup unavailable')
    })),
    prepareResume: (target, guard) => bridge.withSessionOperation(() =>
      bridge.prepareNativeConversation(target, () => assertConversationInput(guard), { resume: true })),
    executeCommand: async (target, raw, guard, intent) => {
      const context: NativeBusinessContext = { target, ownerId: 1, intentRevision: target.selectionRevision,
        assertCurrent: () => { owner.assertCurrent(); guard() } }
      const execute = () => executeNativeP4ComposerCommand(commandSource, commandDomain, raw, context)
      if (raw.trim() !== '/copy') return execute()
      const request = originalRequest.getStore()
      const receipt = nativeSelectionReceipt
      if (readOnly || nativeDocumentClosed || !intent || !request || request.method !== 'conversation.send'
        || nativeViewEpoch !== intent.ownerEpoch
        || !receipt || receipt.selectionEpoch !== nativeViewEpoch
        || clipboardRequests.has(request) || intent.requestId <= clipboardRequestHighWater) throw new Error('Original clipboard request required')
      const check = () => {
        context.assertCurrent(); receipt.assertCurrent()
        if (nativeDocumentClosed || nativeSelectionReceipt !== receipt || nativeViewEpoch !== intent.ownerEpoch
          || clipboardDocumentId !== intent.documentId || clipboardEpoch !== intent.ownerEpoch) throw new Error('Clipboard document retired')
      }
      if (!clipboard) {
        receipt.assertCurrent()
        clipboardDocumentId = intent.documentId; clipboardEpoch = nativeViewEpoch
        clipboard = new NativeClipboardBroker(owner, { ownerEpoch: receipt.selectionEpoch, documentId: intent.documentId,
          document: nativeDocument, publish: (channel, value) => publish(channel, value) })
      }
      check()
      clipboardRequests.add(request); clipboardRequestHighWater = intent.requestId
      return privateCopyInvocation.run(Object.freeze({ request, requestId: intent.requestId, assertCurrent: check }), execute)
    },
    resolveReferences: (ids, logical, actual, guard, message, checkOnly) =>
      textReferences.resolve(owner, ids, [logical, actual], guard, message, checkOnly),
    consumeReferences: ids => textReferences.consume(owner, ids, () => owner.assertCurrent()),
    attachmentsAccepted: (ids, target) => { attachments.release(owner, { target, ids }, () => owner.assertCurrent()) },
    preparedTarget: (logical, actual, guard, ids) => rebindNativeInputScopes(attachments, textReferences, owner, logical, actual, guard, ids),
    resolveAttachments: (ids, logical, actual, guard, checkOnly) =>
      attachments.resolve(owner, ids, [logical, actual], guard, checkOnly)
  })
  const assertSelection = (target: NativeConversationTarget) => { owner.assertCurrent(); conversation.assertSelected(target) }
  const queue = createNativeQueueService({
    assertCurrent: assertSelection,
    captureSendSelection: target => conversation.assertSelected(target),
    invoke: async (method, request, sendGuard) => {
      if (method === 'queue.send') {
        if (!sendGuard) throw new Error('Native queue send selection required')
        assertCurrent()
        return conversation.dispatchQueuedSend(sendGuard.assertCurrent, guard =>
          bridge.withSessionOperation(() => {
            const assertSendCurrent = () => { assertCurrent(); guard() }
            assertSendCurrent()
            return bridge.sendQueuedMessage(request, surface.webContents.id, { sessionId: sendGuard.sessionId, assertCurrent: assertSendCurrent })
          }))
      }
      if (method === 'queue.move') return invokeSessionOperation(() =>
        bridge.moveQueuedMessage(request, request.toRunId!, surface.webContents.id))
      return invokeSessionOperation<unknown>(() => method === 'queue.remove'
        ? bridge.removeQueuedMessage(request, surface.webContents.id)
        : bridge.editQueuedMessage(request, surface.webContents.id))
    },
    retainEdit: (result, target, _guard) => {
      const key = JSON.stringify([target.cwd, target.sessionPath, target.sessionId, result.runId])
      // Keep the exact original even if its take completed after selection retirement.
      const source = retainedQueueEdits.get(key) ?? result
      retainedQueueEdits.set(key, source)
      const receipts = attachments.importImages(owner, target, source.runId, source.images, () => owner.assertCurrent())
      retainedQueueEdits.delete(key)
      return { text: source.text, attachments: receipts }
    }
  })
  // Composition owns every store and adapter. Domain modules receive existing ports only.
  const readNativeProviders = async (metadata: NativeModelCatalogMetadata | null, models: readonly { provider: string }[] | null) => {
    if (!metadata && !models) return null
    await visibility.load(); owner.assertCurrent()
    const hidden = new Set(visibility.disabledProviderIds)
    const names = new Map(metadata?.providers.map(provider => [provider.id, provider.name]))
    for (const model of models ?? []) if (!names.has(model.provider)) names.set(model.provider, model.provider)
    return [...names].map(([id, name]) => ({
      id, name, visible: !hidden.has(id), configured: 'unknown' as const
    }))
  }
  const legacyRoleRoot = join(userData, 'workflow-worktrees')
  const assertExternalGitIdle = (cwd: string) => {
    owner.assertCurrent()
    // Keep native Git writes out of retired role directories without loading old
    // workflow records. Branch deletion also checks the shared Git-side guard.
    const path = resolve(cwd)
    const fromLegacyRoot = relative(legacyRoleRoot, path)
    if (path.split(sep).some(part => part.toLowerCase() === '.pion-workflow-worktrees')
      || (!isAbsolute(fromLegacyRoot) && fromLegacyRoot !== '..' && !fromLegacyRoot.startsWith(`..${sep}`))) {
      throw new Error('Historical workflow worktree is protected')
    }
    verification.assertWorktreeDeletionIdle(cwd)
    terminal?.assertWorktreeDeletionIdle(cwd)
  }
  const worktreeHelper = createNativeWorktreeHelperScope({ runner: new CommandRunner(), assertCurrent: () => owner.assertCurrent(),
    assertMutationReady: cwd => { bridge.assertNativeGitMutationReady(cwd); assertExternalGitIdle(cwd) },
    withMutation: (cwd, work) => bridge.withNativeGitMutation(cwd, work) })
  const worktreeLifecycle = createNativeP4WorktreeSource({ bridge, terminal: terminal
    ? { kind: 'enabled', assertIdle: cwd => terminal.assertWorktreeDeletionIdle(cwd) } : { kind: 'disabled' }, helperScope: worktreeHelper,
    assertCurrent: () => owner.assertCurrent(), assertExternalIdle: cwd => assertExternalGitIdle(cwd) })
  const nativeGitSource = createNativeP4GitSource({ git, runner: new CommandRunner(), assertCurrent: () => owner.assertCurrent(),
    assertTrusted: cwd => { if (bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Git project trust required') },
    assertMutationReady: cwd => { bridge.assertNativeGitMutationReady(cwd); assertExternalGitIdle(cwd) }, worktreeLifecycle })
  const gitDomain = createNativeP4GitDomain({ ...nativeGitSource, publishConflictSnapshot: snapshot => {
    const event = { snapshot }
    // Large readbacks still require an explicit, bounded status refresh.
    if (!nativeDocumentClosed && events.isAlive()) {
      publish(IPC_EVENTS.GitSnapshot, event)
    }
  } })
  const destinations = createNativeP4Destinations({ projects, listWorktrees: cwd => nativeGitSource.listWorktrees(cwd) })
  const sessionEffectContexts = new Map<string, NativeBusinessContext>()
  const nativeSessionSource = createNativeP4SessionSource({ connection: owner, bridge, conversation,
    currentSelection: () => nativeSelectionReceipt, validateDestination: (cwd, guard) => destinations.capture(cwd, guard) })
  const sessionPort = { ...nativeSessionSource,
    capture: ((operation, args, context, guard) => {
      const lease = nativeSessionSource.capture(operation, args, context, guard)
      return { invoke: async () => { const outcome = await lease.invoke()
        if (outcome.effect) sessionEffectContexts.set(outcome.effect.effectId, context)
        return outcome
      } }
    }) as typeof nativeSessionSource.capture
  }
  const commandSource = createNativeP4CommandSource({ connection: owner, bridge, clipboardAvailable: !readOnly,
    currentSelection: () => nativeSelectionReceipt })
  const commandDomain = createNativeP4CommandsDomain(commandSource)
  const drafts = createNativeDraftService({ store: draftStore, attachments, textReferences, owner,
    selectedTarget: () => conversation.selectedTarget(), canonicalTarget: target => conversation.canonicalTarget(target),
    assertSelected: target => conversation.assertSelected(target) })
  const rewind = readOnly ? undefined : createNativeSessionRewind({ bridge, conversation, store: draftStore,
    assertOwner: () => owner.assertCurrent(), selection: () => nativeSelectionReceipt, captureDraft: drafts.captureRewindSource,
    assertMedia: target => {
      if (textReferences.hasPending(target)) throw new Error('Native rewind media preparation pending')
    } })
  const generatedImages = createNativeGeneratedImageService({ owner,
    captureClaim: (target, guard) => bridge.captureNativeGeneratedImageClaim(target, guard),
    selectedTarget: () => conversation.selectedTarget(), canonicalTarget: target => conversation.canonicalTarget(target),
    assertSelected: target => conversation.assertSelected(target), publish: (channel, value) => publish(channel, value) })
  if (!readOnly) bridge.configureNativeGeneratedImageObserver((receipt, scope) => generatedImages.retain(receipt, scope))
  const refreshNativeSelectionReceipt = () => {
    if (nativeDocumentClosed) { nativeSelectionReceipt = null; return }
    const target = conversation.selectedTarget()
    // Ordinary selection, effect adoption and a verified draft binding all
    // arrive here, even when the peer has no business view epoch.
    historyReader?.selectSdkSource(target)
    if (!nativeViewEpoch || !target) { nativeSelectionReceipt = null; return }
    const previous = nativeSelectionReceipt
    if (previous?.selectionEpoch === nativeViewEpoch && sameTarget(previous.target, target)) {
      try { previous.assertCurrent(); return } catch { /* a real generation change retires only its own receipt */ }
    }
    const guard = conversation.assertSelected(target)
    nativeSelectionReceipt = Object.freeze({ connection: owner, selection: Object.freeze({}),
      selectionEpoch: nativeViewEpoch, ownerId: 1, target: Object.freeze({ ...target }),
      assertCurrent: () => { owner.assertCurrent(); guard() } })
  }
  const assertEffectOwner = (ownerId: number, epoch: number) => {
    owner.assertCurrent()
    if (ownerId !== 1 || nativeViewEpoch !== epoch) throw new Error('Session effect view owner retired')
  }
  const effects = createNativeP4SessionEffects({ source: nativeSessionSource, conversation, attachments, owner,
    assertOwner: assertEffectOwner,
    adopted: (target, epoch, ownerId) => {
      assertEffectOwner(ownerId, epoch)
      drafts.selected(target)
      textTransport.retireStale()
      businessSelectionIncarnation++
      refreshNativeSelectionReceipt()
      if (!sameTarget(nativeSelectionReceipt?.target, target)) throw new Error('Session effect selection registration failed')
    },
    assertAdopted: (target, epoch, ownerId) => {
      assertEffectOwner(ownerId, epoch)
      const receipt = nativeSelectionReceipt
      if (!receipt || receipt.ownerId !== ownerId || receipt.selectionEpoch !== epoch
        || !sameTarget(receipt.target, target)) throw new Error('Session effect current selection mismatch')
      receipt.assertCurrent()
    } })
  let diagnosticsHighWater = 0
  let effectHighWater = 0
  let effectPending = false
  const verificationDomain = createNativeP4VerificationDomain({ verification,
    assertTrusted: assertVerificationTrusted,
    assertMutationReady: (_cwd, operation) => { owner.assertCurrent(); if (!operation.endsWith('.cancel')) bridge.assertWorktreeMutationAvailable() },
    repair: async (run, guard) => {
      await verification.waitForRun(run.id)
      guard()
      verification.assertWorktreeDeletionIdle(run.cwd)
      const receipt = await bridge.startVerificationRepair(run.sessionPath, run.cwd, run.repairPrompt!, undefined, guard)
      if (!receipt) throw new Error('Repair requires the original session to be idle')
      return receipt.id
    }
  })
  const assertBusinessTarget = (target: NativeConversationTarget, domain?: string) => {
    if (domain === 'models') {
      const selected = conversation.assertSelectionInstance(target)
      const view = modelView
      return () => {
        owner.assertCurrent()
        if (view !== modelView) throw new Error('Native model view retired')
        selected()
      }
    }
    const selectedGuard: unknown = conversation.assertSelected(target)
    const incarnation = businessSelectionIncarnation
    return () => {
      owner.assertCurrent()
      if (incarnation !== businessSelectionIncarnation) throw new Error('Native business selection retired')
      if (typeof selectedGuard === 'function') selectedGuard()
      else conversation.assertSelected(target)
    }
  }
  const sdkMetadataVersion = 'unknown'
  const preferencesDomain = createNativePreferencesDomain({ display: nativeDisplay, readOnly,
        setTheme: (themeId, guard) => nativeTheme.set(themeId, guard),
        captureExisting: (target, context) => {
          const actual = conversation.modelTarget(target) ?? conversation.canonicalTarget(target)
          return actual ? bridge.captureNativeSessionPreferences(actual, context.assertCurrent) : null
        },
        about: { version: APP_VERSION, get sdkVersion() { return sdkMetadataVersion }, nodeVersion: process.versions.node,
          profileDir: userData, agentDir: sdk.agentDir, releaseNotes: RELEASE_NOTES },
        diagnostics: context => {
          context.assertCurrent()
          const categories = [{ title: '宿主', detail: `Oneiron ${APP_VERSION} · Pi ${sdkMetadataVersion} · Node ${process.versions.node}` },
            { title: '工作区', detail: readOnly ? '只读' : '交互' }]
          if (context.target) {
            const { runtimeTarget, ...state } = conversation.diagnostics(context.target)
            const runtime = bridge.readNativeRuntimeDiagnostics(runtimeTarget)
            categories.push({ title: '会话诊断', detail: JSON.stringify({ ...state, runtime }) })
          }
          return categories
        }
      })
  const business = createNativeBusinessService({ ownerId: 1,
    assertCurrent: () => owner.assertCurrent(),
    assertTarget: assertBusinessTarget,
    domains: [
      preferencesDomain,
      ...(creation ? [creation] : []),
      ...(bots ? [createBotsDomain(bots, async () => {
        const choices = bridge.readNativeExistingSubagentModels() ?? (await catalog.read()).models
        const hidden = new Set(visibility.disabledProviderIds)
        return choices.filter(model => !hidden.has(model.provider)).map(({ provider, id }) => ({ provider, id }))
      }, async () => (await readCapabilityResources({ agentDir: sdk.agentDir, projectTrusted: false,
        preferences: await capability.get() })).extensionPaths, destinations.list)] : []),
      createNativeP4ModelsDomain({
        captureExisting: (target, context) => {
          context.assertCurrent()
          const expectedBackendId = conversation.modelBackendId(target) ?? null
          const resolveTarget = () => conversation.modelTarget(target) ?? conversation.canonicalTarget(target)
          const actual = resolveTarget()
          if (!actual) return null
          let lease: ReturnType<typeof bridge.captureNativeModelControl> = null
          const assertModelTarget = () => {
            context.assertCurrent()
            const current = resolveTarget()
            const currentBackend = conversation.modelBackendId(target)
            if ((currentBackend !== null && currentBackend !== (lease?.backendId ?? expectedBackendId))
              || !current || current.cwd !== actual.cwd || current.sessionPath !== actual.sessionPath
              || current.sessionId !== actual.sessionId || current.selectionRevision !== actual.selectionRevision) {
              throw new Error('Native model target retired')
            }
          }
          try { lease = bridge.captureNativeModelControl(actual, assertModelTarget) } catch (error) {
            assertModelTarget()
            if (expectedBackendId === null) throw error
            return null
          }
          assertModelTarget()
          if (!lease || (expectedBackendId !== null && lease.backendId !== expectedBackendId)) return null
          return lease
        },
        readCatalog: () => catalog.read(),
        readProviders: readNativeProviders,
        filterVisibleModels: models => visibility.filterModels(models),
        readSubagentModels: async () => bridge.readNativeExistingSubagentModels(),
        configuredProviders: async () => new Set((await bridge.getModelProviders()).filter(p => p.configured).map(p => p.id)),
        setProviderVisibility: (changes, guard) => visibility.setEnabledMany(changes, guard),
        setProviderVisible: async (provider, visible, guard) => {
          guard()
          await visibility.setEnabled(provider, visible, guard)
          guard()
        }, subagents,
        addProvider: async (input, guard) => {
          guard()
          if (readOnly || nativeDocumentClosed) throw new Error('Native provider configuration unavailable')
          await bridge.addModelProvider({ ...input, apiKey: '' })
          guard()
        },
        setSubagentSettings: (patch, guard) => subagents.update(current => ({ ...current, ...patch }), guard),
        get auth() { return nativeAuth }
      }),
      createNativeP4CapabilitiesDomain({ bridge, questions: questionSettings,
        trust: { get: cwd => bridge.getProjectTrust(cwd), set: (cwd, trusted, guard) => {
          guard?.()
          return bridge.setProjectTrust(cwd, trusted)
        } },
        readPolicy: (cwd, guard) => bridge.readNativeToolPermissionPolicy(cwd, guard),
        captureModeControl: context => {
          const target = context.target
          if (!target) return null
          const draft = target.sessionPath === null ? conversation.preparedRuntime(target) : undefined
          const lease = bridge.captureNativeModeControl(draft?.target ?? target, context.assertCurrent, draft?.backendId)
          if (!lease) return null
          const mutate = (kind: 'plan' | 'yolo', enabled: boolean) => conversation.withExternalMutation(target, async laneGuard => {
            const guard = () => { context.assertCurrent(); laneGuard(); lease.assertCurrent() }
            guard()
            if (!lease.assertMutable) throw new Error('Native mode control unavailable')
            lease.assertMutable(kind)
            const backendId = lease.read().backendId
            if (kind === 'plan') conversation.invalidateBackendMode(backendId)
            else conversation.setBackendYoloApproval(backendId, false)
            if (kind === 'plan') await lease.setPlan(enabled)
            else await lease.setYolo(enabled)
            guard()
            if (kind === 'plan') conversation.recordBackendMode(backendId, enabled ? 'plan' : 'build')
            else conversation.setBackendYoloApproval(backendId, enabled)
          }, draft?.backendId)
          // First Send and disposal share the staged backend with this switch.
          // On an established session the original live control stays independent.
          const setSubagents = lease.setSubagents
          return { ...lease, setPlan: enabled => mutate('plan', enabled), setYolo: enabled => mutate('yolo', enabled),
            setSubagents: draft && setSubagents
              ? enabled => conversation.withExternalMutation(target, () => setSubagents(enabled), draft.backendId)
              : setSubagents }
        } }),
      createNativeP4TasksDomain({
        rowHistoryAllowed: target => bridge.getProjectTrust(target.cwd).decision === 'trusted',
        existingScope: context => context.target ? bridge.cachedNativeTaskScope(context.target, context.assertCurrent) : null,
        readTaskSnapshot: scope => bridge.readNativeTaskSnapshot(scope),
        editTask: async (context, backendId, change) => {
          const target = context.target
          if (!target?.sessionId || !target.sessionPath) throw new Error('Select a session first')
          const check = conversation.assertSelected(target)
          const edit = () => bridge.withSessionOperation(() => bridge.editNativeTask(
            { ...target, sessionId: target.sessionId!, sessionPath: target.sessionPath! }, backendId, change,
            () => { context.assertCurrent(); check() }))
          if (change.action === 'start') await conversation.dispatchQueuedSend(check, edit)
          else await edit()
        },
        readPersistedTaskDisplay: async context => {
          const target = context.target
          if (!target?.sessionPath || !target.sessionId) return undefined
          const reader = getHistoryReader()
          return reader.taskDisplay({ ...target, sessionPath: target.sessionPath, sessionId: target.sessionId }, context.assertCurrent)
        },
        getRunTelemetry: query => bridge.getRunTelemetry(query),
        getSubagentSessions: id => bridge.getSubagentSessions(id),
        getSubagentSession: (id, backendId, ownerId) => bridge.getSubagentSession(id, backendId, ownerId)
      }),
      { ...gitDomain, execute: async (operation, args, context) => {
        if (operation === 'readConflict' || isNativeGitConflictMutation(operation)) {
          const cwd = context.target?.cwd
          const guard = () => {
            context.assertCurrent()
            if (readOnly || nativeDocumentClosed || !cwd || (args as { root?: string }).root !== cwd) throw new Error('Git conflict target unavailable')
          }
          guard()
          const { projects: registered, guard: membership } = await projects.captureNativeProjects(guard)
          if (!registered.some(row => row.cwd === cwd)) {
            const worktrees = await nativeGitSource.listWorktrees(cwd!); membership()
            const main = worktrees.find(row => row.isMain)
            if (!main || !registered.some(row => row.cwd === main.cwd)) throw new Error('Git conflict project registration required')
            const ownerWorktrees = await nativeGitSource.listWorktrees(main.cwd); membership()
            if (JSON.stringify(ownerWorktrees) !== JSON.stringify(worktrees)) throw new Error('Git conflict worktree registration changed')
          }
          const captured = { ...context, assertCurrent: membership }
          membership()
          if (operation === 'readConflict') return gitDomain.execute(operation, args, captured)
          return bridge.withNativeGitMutation(cwd!, () => nativeConflictReadback.run(true, async () =>
            gitDomain.execute(operation, args, captured)))
        }
        return ['stage', 'unstage', 'discard', 'commit', 'applySelection', 'createWorktree', 'deleteWorktree', 'renameBranch'].includes(operation)
          ? bridge.withNativeGitMutation(context.target!.cwd, () => Promise.resolve(gitDomain.execute(operation, args, context)))
          : gitDomain.execute(operation, args, context)
      } },
      { ...verificationDomain, execute: (operation, args, context) => {
        const invoke = () => { context.assertCurrent(); return verificationDomain.execute(operation, args, context) }
        if (operation === 'verification.repair' && context.target) {
          return bridge.withSessionOperation(() => conversation.withExternalMutation(context.target!, laneGuard =>
            verificationDomain.execute(operation, args, { ...context, assertCurrent: () => { context.assertCurrent(); laneGuard() } })))
        }
        return operation === 'verification.start' ? bridge.withSessionOperation(invoke) : invoke()
      } },
      createNativeP4SessionsDomain({ organization, source: sessionPort, rewind,
        captureWorktree: destinations.capture,
        listDestinations: guard => destinations.list(guard), listSessions: async cwd => {
        const sessions = await bridge.listSessions(cwd)
        return sessions.map(session => {
          if (session.projectCwd !== cwd) throw new Error('Native session discovery cwd unverified')
          return { cwd: session.projectCwd, path: session.path, title: session.name, sessionId: session.id,
            ...(session.optimistic === undefined ? {} : { temporary: session.optimistic }) }
        })
      } }),
      usageDomain, commandDomain,
      ...(notifications ? [createNativeNotificationSettingsDomain(settings, notifications)] : []),
      ...(terminal ? [createNativeP6TerminalDomain({ service: terminal, ownerId: 1,
        assertCurrent: () => owner.assertCurrent(),
        assertCwd: cwd => destinations.capture(cwd, () => {
          owner.assertCurrent(); bridge.assertWorktreeMutationAvailable()
        })
      })] : []),
      ...(plugins ? [createNativeP5PluginsDomain({
        manager: plugins, ownerGuard: () => owner.assertCurrent(),
        getScope: () => plugins.getUserScope(),
        mutationAvailable: plugins.nativeRuntimeAvailable && !!pluginHome && isAbsolute(pluginHome) && !pluginHome.includes('\0'),
        opener: ordinaryOpener?.openExternal,
        resourcesChanged
      })] : [])
    ]
  })
  let businessSelectionIncarnation = 0
  let closing: Promise<void> | undefined
  const producers = new Set<Promise<unknown>>()
  const textTransport = new NativeTextTransport(() => { owner.assertCurrent(); if (readOnly || nativeDocumentClosed) throw new Error('Text transport unavailable') },
    (operation, params) => operation === 'drafts.save' || (operation === 'drafts.load' && Object.hasOwn(params, 'key'))
      ? drafts.captureTextSource(params.target as NativeConversationTarget, params.key as NativeDraftKey, params.expectedRevision as number)
      : operation === 'queue.edit' ? () => owner.assertCurrent()
      : conversation.assertSelected(params.target as NativeConversationTarget))
  const retire = () => {
    projectCatalog?.retire()
    textTransport.retire()
    unsubscribeVerificationCompletion?.()
    toolSummaries.clear()
    conversation.retire()
    clipboard?.retire(); owner.retire(); catalog.retire(); for (const resource of remoteOperations) resource.retire(); generatedImages.retire(); drafts.retire(); draftStore.retire(); nativeSelectionReceipt = null; business.retire(); commandSource.retire(); nativeSessionSource.retire(); nativeGitSource.retire(); historyReader?.retire(); nativeReading.retire(); nativeDisplay.retire(); attachmentPreview.retire(); attachments.retire(); textReferences.retire(); references.retire(); queue.retire(); bridge.retire(); bridge.unbind(surface)
    externalOpener?.retire(); remoteOpen.retire(); notifications?.retire()
    for (const unsubscribe of notificationListeners) unsubscribe()
    git.unbind(events); verification.unbind(events)
  }
  // Shared services follow main's settled-save-error semantics. Native stores
  // below keep their own private close receipts and actual operation drains.
  const settleShared = async (operation: () => unknown): Promise<void> => {
    try { await operation() } catch (error) {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown === true) throw error
      console.warn('[oneiron] shared service shutdown completed with an error:', error)
    }
  }
  const shutdown = () => closing ??= Promise.resolve().then(async () => {
    retire()
    ledger.stopBackgroundCollection()
    // Stop first: a session operation may await SDK work that requires stop.
    // stop fences selection and waits already-registered backend starts.
    const stopped = Promise.allSettled([settleShared(() => bridge.stop()), business.shutdown(), commandSource.shutdown(), nativeSessionSource.shutdown(), nativeGitSource.shutdown(), worktreeHelper.shutdown(), settleShared(() => verification.shutdown()), git.shutdown(),
      Promise.resolve().then(() => plugins?.shutdown()),
      Promise.resolve().then(() => terminal?.shutdown()), Promise.resolve().then(() => notifications?.shutdown()),
      Promise.resolve().then(() => historyReader?.shutdown()), Promise.resolve().then(() => externalOpener?.shutdown()), Promise.resolve().then(() => remoteOpen.shutdown()),
      Promise.resolve().then(() => clipboard?.shutdown())])
    while (producers.size) await Promise.allSettled([...producers])
    const stopResults = await stopped
    await owner.drain()
    await conversation.shutdownExternalMutations()
    const stores = await Promise.allSettled([bots?.shutdown(), projectCatalog?.drain(), ...Array.from(remoteOperations, resource => resource.shutdown()), generatedImages.shutdown(), drafts.shutdown(), draftStore.shutdown(), queue.drain(), attachmentPreview.shutdown(), attachments.shutdown(), textReferences.shutdown(), references.shutdown(), nativeReading.shutdown(), nativeDisplay.shutdown(), settleShared(() => nativeTheme.shutdown()), settleShared(() => bridge.shutdownServices()), settleShared(() => runStore.shutdown()), settleShared(() => settings.shutdown()),
      catalog.shutdown(), settleShared(() => visibility.shutdown()), settleShared(() => capability.shutdown()), settleShared(() => questionSettings.shutdown()), settleShared(() => subagents.shutdown()), settleShared(() => organization.shutdown()), settleShared(() => projects.shutdown()), settleShared(() => ledger.flush())])
    const failures = [...stopResults, ...stores].flatMap(result => result.status === 'rejected' ? [result.reason] : [])
    try { projectCatalog?.assertClosed() } catch (error) { failures.push(error) }
    if (failures.length) throw new AggregateError(failures, 'Agent host shutdown unverified')
    toolReceiptArchive?.close()
    retainedQueueEdits.clear(); sessionEffectContexts.clear()
    bridge.disposeSubagentSessions()
  })
  try {
    const loaded = await Promise.allSettled([settings.load(), bridge.loadToolPermissions({ prepareExtension: false }), verification.load().catch(console.warn)])
    const errors = loaded.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
    if (errors.length) throw new AggregateError(errors, 'Agent host initialization failed')
    if (!readOnly) await usageDomain.initialize()
    bridge.bind(surface)
    if (!readOnly && typeof bridge.captureNativeProviderAuthPort === 'function') {
      const ports = createNativeP4AuthSourcePorts(bridge.captureNativeProviderAuthPort(() => owner.assertCurrent(), publishNativeAuth))
      nativeAuth = createNativeP4AuthController({ ...ports, changed: publishNativeAuth, openExternal: externalOpener?.openExternal, cancelExternal: () => externalOpener?.cancelCurrent() })
    }
    git.bind(events); verification.bind(events)
  } catch (error) {
    try { await shutdown() } catch (closeError) { throw new AggregateError([error, closeError], 'Agent host initialization and shutdown failed') }
    throw error
  }
  return {
    retire,
    shutdown,
    notifyNativeDocumentClosed() {
      nativeDocumentClosed = true
      projectCatalog?.retire()
      textTransport.retire()
      conversation.retire()
      historyReader?.selectSdkSource(null)
      toolSummaries.clear()
      clipboard?.ownerClosed(owner, nativeDocument)
    },
    request(request: ParsedAgentRequest, catalogPublication?: CatalogPublication): Promise<unknown> {
      if (readOnly && !isAgentReadOnlyMethod(request.method)) return Promise.reject(new Error('Read-only method rejected'))
      // ACK alone bypasses retired owner.run: it records an already-dispatched
      // interface fact and still requires the actual connection/document objects.
      if (request.method === 'clipboard.ack') {
        try {
          if (readOnly || nativeDocumentClosed || !clipboard) throw new Error('Clipboard ACK unavailable')
          clipboard.acknowledgeParsed(owner, nativeDocument, request.params)
          return Promise.resolve({ acknowledged: true })
        } catch (error) { return Promise.reject(error) }
      }
      if (nativeConversationUsed && legacyMutations.has(request.method)) return Promise.reject(new Error('Native conversation owns session mutations'))
      let preparedText: ReturnType<NativeTextTransport['resolve']>
      const operation = owner.run(async () => {
        if (NATIVE_TEXT_METHODS.includes(request.method as NativeTextMethod)) {
          return textTransport.requestParsed(request.method as NativeTextMethod, request.params as Record<string, unknown>)
        }
        if (request.method === 'conversation.send' || request.method === 'drafts.save') {
          preparedText = textTransport.resolve(request)
          if (preparedText) request = preparedText.request
        }
        if (request.method === 'business.request') {
          const envelope = request.params
          if (envelope.domain === 'commands' && envelope.operation === NATIVE_DIAGNOSTICS_OPERATION) {
            const { target, intentRevision, args, domain, operation } = envelope
            const receipt = nativeSelectionReceipt
            if (readOnly || nativeDocumentClosed || !target || !receipt
              || !args || typeof args !== 'object' || Array.isArray(args) || Object.keys(args).length
              || intentRevision <= diagnosticsHighWater) throw new Error('Command diagnostics unavailable')
            const check = assertBusinessTarget(target)
            receipt.assertCurrent()
            check()
            diagnosticsHighWater = intentRevision
            // A synchronous private read independent of mutation lanes, with
            // no await between runtime read and reply.
            const { runtimeTarget, ...state } = conversation.diagnostics(target)
            const runtime = bridge.readNativeRuntimeDiagnostics(runtimeTarget)
            if (nativeDocumentClosed || nativeSelectionReceipt !== receipt) throw new Error('Command diagnostics retired')
            receipt.assertCurrent()
            check()
            const payload: NativeCommandDiagnostics = { ...state, runtime }
            return { domain, operation, target, intentRevision, payload }
          }
          if (envelope.domain === 'sessions' && (SESSION_EFFECT_OPERATIONS as readonly string[]).includes(envelope.operation)) {
            if (effectPending || envelope.intentRevision <= effectHighWater) throw new Error('Session effect request pending or retired')
            const args = effects.parse(envelope.operation, envelope.args)
            const retained = sessionEffectContexts.get(args.effectId)
            if (!retained) throw new Error('Original session effect operation receipt required')
            let context = retained
            if (envelope.operation === 'effect.take') {
              if (!retained.target || !sameTarget(envelope.target, retained.target)) throw new Error('Session effect original target mismatch')
              retained.assertCurrent()
            } else {
              if (!envelope.target) throw new Error('Session effect acknowledgement target required')
              const guard = conversation.assertSelected(envelope.target)
              context = { target: envelope.target, ownerId: 1, intentRevision: envelope.intentRevision,
                assertCurrent: () => { owner.assertCurrent(); guard() } }
            }
            effectHighWater = envelope.intentRevision; effectPending = true
            try {
              // Keep the original mutation high-water intact through take. Adopt
              // intentionally retires it; publication uses the new selection.
              const result = effects.executeParsed(envelope.operation, args, context)
              owner.assertCurrent()
              const value = publishNativeSessionEffectResponse({ ...envelope, domain: 'sessions' }, result)
              if (envelope.operation === 'effect.ack') sessionEffectContexts.delete(args.effectId)
              const payload = value.payload as Record<string, unknown>
              if (envelope.operation === 'effect.take' && typeof payload.text === 'string' && needsTextDownload(value, payload.text)) {
                return { ...value, payload: { ...payload, text: textTransport.download({ target: payload.target }, payload.text) } }
              }
              return value
            } finally { effectPending = false }
          }
          const assertModelSelection = envelope.domain === 'models' && envelope.target
            ? assertBusinessTarget(envelope.target, 'models') : undefined
          const value = await business.requestParsed(envelope)
          owner.assertCurrent()
          try { assertModelSelection?.() } catch { throw new NativeBusinessPublicationRetiredError() }
          return value
        }
        if (request.method === 'resources.preview' || request.method === 'resources.open') {
          const open = request.method === 'resources.open'
          const params = request.params
          const selection = conversation.assertSelected(params.target)
          const guard = () => { owner.assertCurrent(); selection() }
          guard()
          // The opener owns its helper independently of image downloads.
          if (open) {
            const result = await remoteOpen.openLink(owner, params, guard)
            guard()
            return { target: result.target, url: result.sourceUrl, opened: result.opened }
          }
          const resource = remoteResources()
          remoteOperations.add(resource)
          try {
            const result = await resource.preview(owner, params, guard)
            guard()
            return { target: result.target, url: result.sourceUrl, thumbnail: result.thumbnail }
          } finally {
            await resource.shutdown()
            remoteOperations.delete(resource)
          }
        }
        if (request.method === 'generated.list' || request.method === 'generated.preview' || request.method === 'generated.reference') {
          const { params } = request
          const bound = params && Object.hasOwn(params, 'binding')
          if (request.method === 'generated.list') return bound ? generatedImages.listBound(params, verifyConnection) : generatedImages.list(params)
          if (request.method === 'generated.preview') return bound ? generatedImages.previewBound(params, verifyConnection) : generatedImages.preview(params)
          return generatedImages.selectReference(params)
        }
        if (request.method.startsWith('drafts.')) {
          const value = await drafts.executeParsed(request as Parameters<typeof drafts.executeParsed>[0])
          if (request.method === 'drafts.load' && 'text' in value && needsTextDownload(value, value.text)) {
            return { ...value, text: textTransport.download({ ...(request.params as Record<string, unknown>), expectedRevision: value.revision }, value.text) }
          }
          return value
        }
        if (request.method === 'pending.target') {
          return bridge.nativePendingTarget(request.params, assertCurrent, verifyConnection)
        }
        if (request.method === 'question.pending') return bridge.getPendingExtensionUiRequests().filter(item => item.source !== 'provider-auth')
        if (request.method === 'question.resolve') {
          const id = (request.params as { requestId: string }).requestId
          if (bridge.getPendingExtensionUiRequests().some(item => item.id === id && item.source === 'provider-auth')) throw new Error('Global auth response requires its original source receipt')
        }
        if (request.method === 'control.status' && request.params !== null) {
          const cwd = await projects.lastAvailableCwd() ?? homedir()
          assertCurrent()
          return { startupCwd: cwd }
        }
        if (request.method === 'control.status') return { agentEnabled: !readOnly,
          ...(readOnly ? { readOnly: true } : {}), methods: [...(readOnly ? AGENT_READ_ONLY_METHODS : AGENT_METHODS)], status: bridge.getStatus(),
          clipboard: 'unavailable', externalUrl: ordinaryOpener ? 'available' : 'unavailable',
          externalUrlBoundary: 'configured-owned-helper-request; desktop/browser/provider compatibility unverified', hardware: 'unavailable' }
        if (request.method === 'session.history.page' || request.method === 'session.history.index') {
          // selectionRevision is display correlation only; the connection supplies ownership.
          // Validate before constructing the lazy reader, including direct service callers.
          assertCurrent()
          const value = await (async () => {
            if (request.method !== 'session.history.page') {
              const params = request.params
              if (!readOnly && (params.windowed || params.snapshotId !== undefined)) {
                const readGuard = historyImageGuard(conversation.assertSelectionInstance(params.target))
                readGuard()
                return getHistoryReader().index(params, readGuard)
              }
              return getHistoryReader().index(params, assertCurrent)
            }
            const params = request.params
            // The historical read-only and non-selected projections stay text-only.
            // A peer's revision by itself is display correlation, never media authority.
            let assertSelected: (() => void) | undefined
            const selectedHistory = params.windowed || params.transfer
            if (!readOnly && selectedHistory) {
              // Windows and complete chunks belong to the same selection, not
              // the Send preparation generation. Fence stale requests before SDK open.
              assertSelected = historyImageGuard(conversation.assertSelectionInstance(params.target))
              assertSelected()
            } else if (!readOnly && !nativeDocumentClosed) {
              try {
                assertSelected = historyImageGuard(conversation.assertSelected(params.target))
              } catch { /* legacy non-selected text projection */ }
            }
            // The selected guard covers the connection and document. Reuse
            // its identity for context and continuation publication witnesses.
            const readGuard = !readOnly && selectedHistory && assertSelected ? assertSelected : assertCurrent
            const reader = getHistoryReader()
            // A verified draft binding can be visible while the original Send
            // still settles. An admitted root can already use that same source.
            if (assertSelected && (params.windowed || params.transfer?.snapshotId === null)) reader.selectSdkSource(params.target)
            return reader.page(params, readGuard, assertSelected && {
              assertSelected, jpeg: jpegPreview && ((bytes, guard) => jpegPreview.encode(owner, bytes, guard))
            })
          })()
          return value
        }
        if (request.method === 'project.add' || request.method === 'project.remove') {
          const value = await projectPicker.mutate(request.method, request.params, assertProjectPicker)
          assertProjectPicker()
          return value
        }
        if (request.method === 'project.list' || request.method === 'project.worktrees') {
          return workspace.request(request.method, request.params, assertCurrent)
        }
        if (request.method === 'project.catalog' && projectCatalog) {
          return projectCatalog.request(request.params, assertProjectCatalog, catalogPublication)
        }
        if (request.method === 'references.list') {
          const { target } = request.params
          const value = await references.list(owner, request.params, () => assertSelection(target))
          assertSelection(target)
          return value
        }
        if (request.method === 'references.preview') {
          const { target, id } = request.params
          const guard = () => assertSelection(target)
          guard()
          const [{ content }] = textReferences.snapshot(owner, [id], conversation.canonicalTarget(target), guard)
          // Only the explicit preview request returns the original content.
          return { id, text: content, truncated: false } satisfies NativeTextReferencePreview
        }
        if (request.method === 'references.prepare' || request.method === 'references.release') {
          const { target } = request.params
          const guard = () => assertSelection(target)
          const canonical = conversation.canonicalTarget(target)
          const input = { ...(request.params as object), target: canonical }
          if (request.method === 'references.release') {
            const value = textReferences.release(owner, input, guard)
            guard()
            return { ...value, target }
          }
          const value = await textReferences.prepare(owner, input, guard)
          // Send may have bound this selection during the read; move only this new receipt.
          if (canonical.sessionPath === null) {
            const actual = conversation.canonicalTarget(target)
            if (actual.sessionPath !== null) textReferences.rebindWithRollback(owner, canonical, actual, guard, [value.reference.id])
          }
          guard()
          return { ...value, target }
        }
        if (request.method === 'attachments.preview') {
          const { target } = request.params
          const guard = () => assertSelection(target)
          guard()
          const value = await attachmentPreview.preview(owner, request.params, guard)
          guard()
          return value
        }
        if (request.method === 'queue.remove' || request.method === 'queue.edit' || request.method === 'queue.send' || request.method === 'queue.move') {
          const value = await queue.requestParsed(request.method, request.params)
          if (value.payload && needsTextDownload(value, value.payload.text)) {
            return { ...value, payload: { ...value.payload, text: textTransport.download({ target: value.target }, value.payload.text, 'queue.edit') } }
          }
          return value
        }
        if (request.method === 'attachments.prepare' || request.method === 'attachments.importClipboard' || request.method === 'attachments.release') {
          const { target } = request.params
          const clipboardImport = request.method === 'attachments.importClipboard'
          const guard = () => {
            if (clipboardImport && nativeDocumentClosed) throw new Error('Clipboard document closed')
            assertSelection(target)
          }
          const canonical = conversation.canonicalTarget(target)
          const input = { ...(request.params as object), target: canonical }
          if (request.method === 'attachments.release') {
            const value = attachments.release(owner, input, guard)
            guard()
            return { ...value, target }
          }
          const value = await (async () => {
            if (!clipboardImport) return attachments.prepare(owner, input, guard)
            if (clipboardWindow === undefined) throw new Error('Clipboard image import unavailable')
            const directories = await directoryProof(userData)
            guard()
            return attachments.importClipboard(owner, input, userData, clipboardWindow, guard, () => checkDirectories(directories))
          })()
          if (canonical.sessionPath === null) {
            const actual = conversation.canonicalTarget(target)
            if (actual.sessionPath !== null) attachments.rebindWithRollback(owner, canonical, actual, guard, [value.attachment.id])
          }
          guard()
          return { ...value, target }
        }
        if (request.method === 'session.state' && !readOnly) {
          const target = conversation.selectedTarget()
          return target ? bridge.getNativeConversationState(target) : null
        }
        if (request.method === 'display.read') {
          return nativeDisplay.read(request.params, assertCurrent)
        }
        if (request.method === 'display.collections') {
          return nativeDisplay.collections(request.params, assertCurrent)
        }
        if (request.method === 'display.layout.set') {
          return nativeDisplay.setLayout(request.params, verifyConnection, () => {
            owner.assertCurrent()
            if (readOnly || nativeDocumentClosed) throw new Error('Layout mutation unavailable')
          })
        }
        if (request.method === 'display.favorite.set') {
          const guard = () => {
            owner.assertCurrent()
            if (readOnly || nativeDocumentClosed) throw new Error('Favorite mutation unavailable')
          }
          return nativeDisplay.setFavorite(request.params, verifyConnection, guard,
            target => verifyNativeDisplayFavoriteTarget(sdk.agentDir, target))
        }
        if (request.method === 'reading.get' || request.method === 'reading.set') {
          return request.method === 'reading.get'
            ? nativeReading.getParsed(request.params, assertCurrent)
            : nativeReading.setParsed(request.params, assertCurrent)
        }
        if (request.method === 'project.select' || request.method === 'conversation.select' || request.method === 'conversation.start' || request.method === 'conversation.resume' || request.method === 'conversation.send' || request.method === 'conversation.abort') {
          const method = request.method === 'project.select' ? 'conversation.select' : request.method
          // Any text receipt has been resolved against its original parameters above.
          const params = request.params as AgentDomainParameters[typeof method]
          if (request.method === 'project.select') {
            const selection = request.params
            assertProjectPicker()
            const previousTarget = conversation.selectedTarget()
            if (!previousTarget || previousTarget.cwd === selection.target.cwd || nativeViewEpoch !== selection.viewEpoch
              || previousTarget.selectionRevision >= selection.target.selectionRevision) throw new Error('Project picker source unavailable')
            const assertSource = conversation.assertSelected(previousTarget)
            const incarnation = businessSelectionIncarnation
            const guard = () => {
              assertProjectPicker()
              assertSource()
              if (incarnation !== businessSelectionIncarnation) throw new Error('Project picker source retired')
            }
            await projectPicker.verifySelection(selection.target.cwd, guard)
            guard()
          }
          // Even A -> B -> A retains the original admission incarnation in business guards.
          if (method === 'conversation.abort') businessSelectionIncarnation++
          const value = await originalRequest.run(request, () => conversation.requestParsed(method, params))
          owner.assertCurrent()
          if (method === 'conversation.select') {
            if (nativeDocumentClosed) throw new Error('Conversation input retired')
            return value
          }
          if (request.method === 'conversation.send' && value.phase === 'accepted') {
            drafts.acceptedSend(params.target, value.target)
          }
          refreshNativeSelectionReceipt()
          return value
        }
        const p = request.params as Record<string, any> | null
        if (request.method === 'question.settings.get' || request.method === 'question.settings.set') {
          assertCurrent()
          const value = request.method === 'question.settings.get'
            ? await questionSettings.get() : await questionSettings.set(p, assertCurrent)
          assertCurrent()
          return value
        }
        let operation: unknown
        switch (request.method) {
          case 'agent.start': operation = agentOperations.start(p!.cwd); break
          case 'agent.stop': operation = invokeSessionOperation(() => bridge.stop()); break
          case 'agent.send': operation = invokeSessionOperation(() => bridge.send(p!.message, undefined)); break
          case 'agent.queue': operation = invokeSessionOperation(() => bridge.queue(p!.message, undefined)); break
          case 'agent.mode.set': operation = agentOperations.setMode(p!.mode); break
          case 'agent.yolo.set': operation = agentOperations.setYolo(p!.enabled === true); break
          case 'agent.abort': operation = invokeSessionOperation(() => bridge.abort()); break
          case 'session.state': operation = invokeOwned(() => bridge.getSessionInfo()); break
          case 'session.list': operation = invokeOwned(() => bridge.listSessions(p?.cwd)); break
          case 'session.switch': operation = agentOperations.switchSession(p!.sessionPath); break
          case 'session.new': operation = agentOperations.newSession(); break
          case 'session.entries': operation = invokeOwned(() => bridge.getEntries()); break
          case 'project.trust.get': operation = agentOperations.getProjectTrust(p!.cwd); break
          case 'project.trust.set': operation = invokeSessionOperation(() => bridge.setProjectTrust(p!.cwd, p!.trusted)); break
          case 'permission.pending': operation = invokeOwned(() => bridge.getPendingToolPermissionRequests()); break
          // Pending interactions can complete while capabilities are being replaced.
          case 'permission.resolve': operation = invokeSessionOperation(() => bridge.resolveToolPermission(p!.requestId, p!.resolution)); break
          case 'permission.policy.get': operation = invokeOwned(() => bridge.getToolPermissionPolicy(p!.cwd)); break
          case 'permission.policy.set': operation = invokeOwned(() => bridge.setToolPermissionPolicy(p!.cwd, p!.updates, assertCurrent)); break
          case 'question.resolve': operation = invokeSessionOperation(() => bridge.resolveExtensionUiRequest(p!.requestId, p!.response)); break
          case 'capability.get': operation = invokeOwned(() => bridge.getCapabilitySettings(p?.cwd, assertCurrent)); break
          case 'capability.update': operation = invokeOwned(() => bridge.updateCapabilitySettings(request.params as CapabilitySettingsUpdate, assertCurrent)); break
          case 'git.status': operation = invokeOwned(() => git.getStatus(p!.cwd)); break
          case 'verification.discover': operation = invokeOwned(() => Promise.resolve(verification.discover(p!.cwd, p!.force))); break
          case 'verification.list': operation = invokeOwned(() => Promise.resolve(verification.listRuns(p?.cwd, p?.sessionPath))); break
          case 'verification.start': operation = invokeSessionOperation(() => verification.start(p!.cwd, p!.options)); break
          case 'verification.cancel': operation = invokeOwned(() => Promise.resolve(verification.cancel(p!.runId))); break
          default: throw new Error('Unknown agent method')
        }
        const value = await operation
        owner.assertCurrent()
        if (request.method === 'session.list') {
          // Seed the same owner-wide replacement stream used for lifecycle pushes.
          surface.webContents.send(IPC_EVENTS.AgentRunningSessions, bridge.getRunningSessionPaths())
        }
        return value
      })
      if (request.method === 'agent.start' || request.method === 'session.switch' || request.method === 'session.new'
        || request.method === 'conversation.start' || request.method === 'conversation.resume'
        || request.method === 'conversation.send' || request.method === 'conversation.abort') {
        producers.add(operation)
        void operation.then(() => producers.delete(operation), () => producers.delete(operation))
      }
      if (preparedText) void operation.then(preparedText.settle, preparedText.settle)
      return operation
    }
  }
}
export type AgentService = Awaited<ReturnType<typeof openAgentService>>
