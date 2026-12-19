import { isAbsolute, join, resolve, sep } from 'node:path'
import { NativeTextTransport, needsTextDownload } from './native/conversation/text-transport'
import { APP_VERSION } from '../shared/app-metadata'
import { RELEASE_NOTES } from '../shared/release-notes'
import { createNativePreferencesDomain } from './native/business/preferences'
import { ExternalTools } from './native/business/external-tools'
import { NATIVE_TEXT_METHODS, type NativeTextMethod } from '../shared/desktop-protocol/native-text-transport'
import type { NativeDraftKey } from '../shared/desktop-protocol/native-drafts'
import { AsyncLocalStorage } from 'node:async_hooks'
import { realpath, stat } from 'node:fs/promises'
import { homedir } from 'node:os'
import { createAgentClipboard } from './agent-service/clipboard'
import { createGitWorkspace } from './agent-service/git-workspace'
import { createAgentOperations } from './agent-service/operations'
import { createRuntimeDomains } from './agent-service/runtime-domains'
import { createAgentSurface, type AgentEventSink } from './agent-service/surface'
import { AgentBridge } from '../main/agent/agent-bridge'
import { SqliteToolReceiptArchive } from '../main/agent/tool-receipt-archive'
import { PluginManager } from '../main/plugin-manager'
import { TerminalService } from '../main/terminal-service'
import { createNativePtyLoader } from './native/system/node-pty'
import { createNativeP6TerminalDomain } from './native/business/terminal'
import { desktopHelperPaths } from './native/system/helper-runner'
import { NativeNotificationService } from './native/system/notifications'
import { createNativeNotificationSettingsDomain } from './native/system/notification-settings'
import { createNativeP5PluginsDomain } from './native/business/plugins'
import { AppSettings } from '../main/app-settings'
import { ThemeSettingsStore } from '../main/theme-settings'
import { CapabilitySettingsStore } from '../main/capability-settings'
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
import { modelPairUnion } from './native/business/models'
import { createNativeModelCatalog, describeNativeCatalogSdkPaths, type NativeCatalogFixedPaths } from './native/business/model-catalog'
import { createNativeP4AuthController, type NativeP4AuthController } from './native/business/auth'
import { createNativeP4AuthSourcePorts } from './native/business/auth-source'
import { createNativeP4SessionSource, type NativeP4SessionSelectionReceipt } from './native/business/session-source'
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
import { GitService } from '../main/git-service'
import { VerificationService } from '../main/verification'
import { IPC_EVENTS } from '../shared/ipc'
import { AGENT_METHODS, validateAgentRequest, type AgentDomainParameters, type AgentRequest, type CreationProjectChange, type ParsedAgentRequest } from '../shared/desktop-protocol/agent'
import { ConnectionOwner } from './connection-owner'
import { NativeHistoryReader } from './native/conversation/history-reader'
import { createHistoryRequests } from './native/conversation/history-requests'
import { createNativeWorkspaceService, readCatalogWorktrees } from './native/conversation/workspace'
import { createNativeProjectCatalog, type CatalogPublication } from './native/conversation/project-catalog'
import { renameProject } from './native/conversation/project-rename'
import { createProjectDeletion } from './native/conversation/project-delete'
import { createNativeProjectPicker } from './native/conversation/project-picker'
import { createNativeConversationService } from './native/conversation/conversation'
import { NativeReadingStore } from './native/conversation/reading-store'
import { NativeDisplaySettingsStore, verifyNativeDisplayFavoriteTarget } from './native/system/display-settings'
import { NativeAttachmentStore } from './native/media/attachments'
import { isNativeClipboardNonce } from '../shared/desktop-protocol/native-attachments'
import { NativeReferenceService } from './native/media/references'
import { NativeTextReferenceStore, rebindNativeInputScopes } from './native/media/text-references'
import { createInputMediaRequests } from './native/media/input-requests'
import { deriveNativeAttachmentThumbnail, NativeAttachmentPreviewService } from './native/media/attachment-preview'
import { NativeJpegPreviewWorker } from './native/media/jpeg-preview-worker'
import { NativeDraftStore } from './native/conversation/draft-store'
import { NativeRemoteResourceService } from './native/media/remote-resources'
import { createNativeGeneratedImageService } from './native/media/generated-image-service'
import { createNativeDraftService } from './native/conversation/draft-service'
import { NativeSystemUrlOpener } from './native/system/system-url'
import { createNativeQueueService, queueBridgeRequest } from './native/conversation/queue'
import { sameTarget, type NativeConversationTarget } from '../shared/desktop-protocol/native-conversation'
import type { QueuedMessageEditResult } from '../shared/types'
import { describeAgentSdkPaths } from './agent-sdk-paths'
import { createNodeAgentRuntime } from './agent-runtime'
import { AGENT_READ_ONLY_METHODS, agentReadOnlyMode, createReadOnlyAgentRuntime, isAgentReadOnlyMethod } from './agent-read-only'

export interface AgentServicePaths { userData: string; sdkAgentDir: string; nodeExecutable: string; runtimeEntry: string; readOnly?: boolean; previewExecutable?: string; externalOpener?: string; nodePtyRoot?: string; notificationExecutable?: string; catalogSdkPaths?: NativeCatalogFixedPaths; clipboardWindow?: string }
export type { AgentEventSink }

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
  if (clipboardWindow !== undefined && (readOnly || !isNativeClipboardNonce(clipboardWindow))) throw new Error('Invalid clipboard window capability')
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
  const hasSystemOpener = !readOnly && (paths.externalOpener !== undefined || desktopHelperPaths() !== undefined)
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
  let nativeDocumentClosed = false
  const documentClosed = () => nativeDocumentClosed
  const currentAuth = () => nativeAuth
  const currentSelection = () => nativeSelectionReceipt
  const clipboard = createAgentClipboard({ readOnly, owner, publish, documentClosed, currentSelection, viewEpoch: () => nativeViewEpoch })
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
      catch { /* Completion still belongs to the original request. */ }
    },
    committed(change: CreationProjectChange) {
      if (!owner.isCurrent || nativeDocumentClosed) return
      try { publish(IPC_EVENTS.CreationProjectChanged, change) }
      catch { /* A display hint cannot change the committed edit's outcome. */ }
    },
    ...createCreationPeople({ bots, destinations: () => destinations.list(assertCurrent),
      sessions: cwd => bridge.listSidebarMetadata(cwd) })
  })
  const bridge: AgentBridge = new AgentBridge(runStore, settings, undefined, undefined, visibility, {
    userDataPath: () => userData, sdkAgentDirPath: () => sdk.agentDir,
    nativeScopedEvents: !readOnly, nativeProviderAuth: !readOnly, bots, creation,
    writeClipboardText: clipboard.writeClipboardText,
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
  const { surface, events, toolSummaries, publishNativeAuth } = createAgentSurface({
    readOnly, owner, bridge, publish, documentClosed, currentAuth, currentSelection,
    conflictReadback: () => nativeConflictReadback.getStore() === true
  })
  const { invokeAgent, invokeConversation, invokeSessionOperation } = createAgentOperations({
    bridge, bots, projects, questionSettings, git, verification, assertCurrent
  })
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
      return raw.trim() === '/copy' ? clipboard.executeCopy(intent, context, execute) : execute()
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
  const inputMedia = createInputMediaRequests({
    owner, attachments, attachmentPreview, references, textReferences, userData, clipboardWindow,
    documentClosed, assertSelection, canonicalTarget: conversation.canonicalTarget, getHistoryReader
  })
  const readHistory = createHistoryRequests({
    readOnly, owner, conversation, documentClosed, assertCurrent, getHistoryReader, jpegPreview
  })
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
  const { nativeGitSource, gitDomain, worktreeRunner, worktreeHelper, assertExternalGitIdle } = createGitWorkspace({
    userData, readOnly, git, gitFsHelper: paths.previewExecutable, projects, bridge, terminal, verification,
    nativeConflictReadback, assertCurrent, documentClosed,
    publishConflictSnapshot: snapshot => {
      if (!nativeDocumentClosed && events.isAlive()) publish(IPC_EVENTS.GitSnapshot, { snapshot })
    }
  })
  const deleteProject = createProjectDeletion({ projects, organization, bridge, git: nativeGitSource, userData,
    agentDir: sdk.agentDir, ownerId: surface.webContents.id, assertIdle: assertExternalGitIdle, conversation })
  const destinations = createNativeP4Destinations({ projects, listWorktrees: cwd => nativeGitSource.listWorktrees(cwd) })
  const sessionEffectContexts = new Map<string, NativeBusinessContext>()
  const nativeSessionSource = createNativeP4SessionSource({ connection: owner, bridge, conversation,
    currentSelection, validateDestination: (cwd, guard) => destinations.capture(cwd, guard) })
  const sessionPort = { ...nativeSessionSource,
    capture: ((operation, args, context, guard) => {
      const lease = nativeSessionSource.capture(operation, args, context, guard)
      return { invoke: async () => { const outcome = await lease.invoke()
        if (outcome.effect) sessionEffectContexts.set(outcome.effect.effectId, context)
        return outcome
      } }
    }) as typeof nativeSessionSource.capture
  }
  const commandSource = createNativeP4CommandSource({ connection: owner, bridge, clipboardAvailable: !readOnly, currentSelection })
  const commandDomain = createNativeP4CommandsDomain(commandSource)
  const drafts = createNativeDraftService({ store: draftStore, attachments, textReferences, owner,
    selectedTarget: () => conversation.selectedTarget(), canonicalTarget: target => conversation.canonicalTarget(target),
    assertSelected: target => conversation.assertSelected(target) })
  const rewind = readOnly ? undefined : createNativeSessionRewind({ bridge, conversation, store: draftStore,
    assertOwner: assertCurrent, selection: currentSelection, captureDraft: drafts.captureRewindSource,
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
        ...(!readOnly && { tools: new ExternalTools(userData) }),
        migration: readOnly ? undefined : process.env.PION_NATIVE_PROFILE_MIGRATION,
        setTheme: (themeId, guard) => nativeTheme.set(themeId, guard),
        readSessionName: async context => commandSource.sessionName?.('', context),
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
      ...(bots ? [createBotsDomain(bots, visibility,
        async () => {
          const cold = await catalog.read().catch(() => null)
          const runtime = bridge.readNativeExistingSubagentModels()
          if (!cold && !runtime) throw new Error('模型目录读取失败，请刷新智能体列表')
          return modelPairUnion(cold?.models, runtime)
        },
        async () => (await readCapabilityResources({ agentDir: sdk.agentDir, projectTrusted: false,
          preferences: await capability.get() })).extensionPaths, destinations.list)] : []),
      ...createRuntimeDomains({
        readOnly, bridge, conversation, catalog, visibility, subagents, questionSettings,
        currentAuth, getHistoryReader, documentClosed, assertCurrent
      }),
      gitDomain,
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
    clipboard.retire()
    owner.retire()
    catalog.retire()
    for (const resource of remoteOperations) resource.retire()
    generatedImages.retire()
    drafts.retire()
    draftStore.retire()
    nativeSelectionReceipt = null
    business.retire()
    commandSource.retire()
    nativeSessionSource.retire()
    nativeGitSource.retire()
    historyReader?.retire()
    nativeReading.retire()
    nativeDisplay.retire()
    attachmentPreview.retire()
    attachments.retire()
    textReferences.retire()
    references.retire()
    queue.retire()
    bridge.retire()
    bridge.unbind(surface)
    externalOpener?.retire()
    remoteOpen.retire()
    notifications?.retire()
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
    const stopped = Promise.allSettled([
      settleShared(() => bridge.stop()), business.shutdown(), commandSource.shutdown(),
      nativeSessionSource.shutdown(), nativeGitSource.shutdown(), worktreeHelper.shutdown(),
      settleShared(() => verification.shutdown()), git.shutdown(),
      Promise.resolve().then(() => plugins?.shutdown()),
      Promise.resolve().then(() => terminal?.shutdown()),
      Promise.resolve().then(() => notifications?.shutdown()),
      Promise.resolve().then(() => historyReader?.shutdown()),
      Promise.resolve().then(() => externalOpener?.shutdown()),
      Promise.resolve().then(() => remoteOpen.shutdown()),
      Promise.resolve().then(clipboard.shutdown)
    ])
    while (producers.size) await Promise.allSettled([...producers])
    const stopResults = await stopped
    await owner.drain()
    await conversation.shutdownExternalMutations()
    const stores = await Promise.allSettled([
      bots?.shutdown(), projectCatalog?.drain(), ...Array.from(remoteOperations, resource => resource.shutdown()),
      generatedImages.shutdown(), drafts.shutdown(), draftStore.shutdown(), queue.drain(),
      attachmentPreview.shutdown(), attachments.shutdown(), textReferences.shutdown(), references.shutdown(),
      nativeReading.shutdown(), nativeDisplay.shutdown(), settleShared(() => nativeTheme.shutdown()),
      settleShared(() => bridge.shutdownServices()), settleShared(() => runStore.shutdown()),
      settleShared(() => settings.shutdown()), catalog.shutdown(),
      ...[visibility, capability, questionSettings, subagents, organization, projects]
        .map(store => settleShared(() => store.shutdown())),
      settleShared(() => ledger.flush())
    ])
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
      clipboard.ownerClosed()
    },
    request(request: ParsedAgentRequest, catalogPublication?: CatalogPublication): Promise<unknown> {
      if (readOnly && !isAgentReadOnlyMethod(request.method)) return Promise.reject(new Error('Read-only method rejected'))
      // ACK alone bypasses retired owner.run: it records an already-dispatched
      // interface fact and still requires the actual connection/document objects.
      if (request.method === 'clipboard.ack') {
        try {
          clipboard.acknowledge(request.params)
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
        if (request.method === 'control.status' && request.params !== null) {
          const cwd = await projects.lastAvailableCwd() ?? homedir()
          assertCurrent()
          return { startupCwd: cwd }
        }
        if (request.method === 'control.status') return { agentEnabled: !readOnly,
          ...(readOnly ? { readOnly: true } : {}), methods: [...(readOnly ? AGENT_READ_ONLY_METHODS : AGENT_METHODS)], status: bridge.getStatus(),
          clipboard: 'unavailable', externalUrl: ordinaryOpener ? 'available' : 'unavailable',
          externalUrlBoundary: 'configured-owned-helper-request; desktop/browser/provider compatibility unverified', hardware: 'unavailable' }
        if (request.method === 'session.history.page' || request.method === 'session.history.index') return readHistory(request)
        if (request.method === 'project.delete') return deleteProject(request.params, assertProjectPicker)
        if (request.method === 'project.rename') {
          const params = request.params
          const selected = conversation.selectedTarget()
          const apply = (guard: () => void) => renameProject({
            agentDir: sdk.agentDir, projects, bridge, runner: worktreeRunner, ledger, settings, runStore, organization,
            drafts: draftStore, reading: nativeReading, display: nativeDisplay, assertIdle: assertExternalGitIdle,
            retain: resources => bridge.retainSessionFileResources(resources)
          }, params, () => { assertProjectPicker(); guard() })
          return selected && (selected.cwd === params.cwd || selected.cwd.startsWith(params.cwd + sep))
            ? conversation.withExternalMutation(selected, apply)
            : apply(assertProjectPicker)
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
        switch (request.method) {
          case 'references.list':
          case 'references.preview':
          case 'references.prepare':
          case 'references.release':
          case 'attachments.prepare':
          case 'attachments.recall':
          case 'attachments.importClipboard':
          case 'attachments.release':
          case 'attachments.preview':
            return inputMedia(request)
        }
        if (request.method === 'queue.preview') {
          const { target, queue, imageIndex } = request.params
          const guard = conversation.assertSelected(target)
          const image = bridge.queuedMessageImage(queueBridgeRequest(request.params), surface.webContents.id, imageIndex)
          const thumbnail = await deriveNativeAttachmentThumbnail(image, guard, undefined,
            jpegPreview && ((bytes, check) => jpegPreview.encode(owner, bytes, check)))
          return { target, queue, imageIndex, thumbnail }
        }
        if (request.method === 'queue.remove' || request.method === 'queue.edit' || request.method === 'queue.send' || request.method === 'queue.move') {
          const value = await queue.requestParsed(request.method, request.params)
          if (value.payload && needsTextDownload(value, value.payload.text)) {
            return { ...value, payload: { ...value.payload, text: textTransport.download({ target: value.target }, value.payload.text, 'queue.edit') } }
          }
          return value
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
          const value = await clipboard.withRequest(request, () => conversation.requestParsed(method, params))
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
        const value = await invokeAgent(request)
        assertCurrent()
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
