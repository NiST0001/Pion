import type { AgentBridge } from '../../main/agent/agent-bridge'
import { localProvider } from '../../main/bots/local-models'
import type { ProviderVisibilityStore } from '../../main/provider-visibility'
import type { QuestionSettingsStore } from '../../main/question-settings'
import type { SubagentSettingsStore } from '../../main/subagent-settings'
import type { NativeP4AuthController } from '../native/business/auth'
import { createNativeP4CapabilitiesDomain } from '../native/business/capabilities'
import type { createNativeModelCatalog } from '../native/business/model-catalog'
import { createNativeP4ModelsDomain } from '../native/business/models'
import { createNativeP4TasksDomain } from '../native/business/tasks'
import type { createNativeConversationService } from '../native/conversation/conversation'
import type { NativeHistoryReader } from '../native/conversation/history-reader'

interface RuntimePorts {
  readOnly: boolean
  bridge: AgentBridge
  conversation: ReturnType<typeof createNativeConversationService>
  catalog: ReturnType<typeof createNativeModelCatalog>
  visibility: ProviderVisibilityStore
  subagents: SubagentSettingsStore
  questionSettings: QuestionSettingsStore
  currentAuth(): NativeP4AuthController | undefined
  getHistoryReader(): NativeHistoryReader
  documentClosed(): boolean
  assertCurrent(): void
}

/** Bind controls and task history to the existing conversation, never to a new SDK instance. */
export function createRuntimeDomains({
  readOnly, bridge, conversation, catalog, visibility, subagents, questionSettings,
  currentAuth, getHistoryReader, documentClosed, assertCurrent
}: RuntimePorts) {
  const models = createNativeP4ModelsDomain({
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
    readProviders: async (metadata, runtime) => {
      if (!metadata && !runtime) return null
      await visibility.load(); assertCurrent()
      const hidden = new Set(visibility.disabledProviderIds)
      const names = new Map(metadata?.providers.map(provider => [provider.id, provider.name]))
      for (const model of runtime ?? []) if (!names.has(model.provider)) names.set(model.provider, model.provider)
      if (!readOnly) names.set(localProvider, 'LM Studio · 智能体本机模型')
      return [...names].map(([id, name]) => ({
        id, name, visible: !hidden.has(id), configured: 'unknown' as const
      }))
    },
    filterVisibleModels: rows => visibility.filterModels(rows),
    readSubagentModels: async () => bridge.readNativeExistingSubagentModels(),
    configuredProviders: async () => new Set((await bridge.getModelProviders()).filter(p => p.configured).map(p => p.id)),
    setProviderVisibility: (changes, guard) => visibility.setEnabledMany(changes, guard),
    setProviderVisible: async (provider, visible, guard) => {
      guard()
      await visibility.setEnabled(provider, visible, guard)
      guard()
    },
    subagents,
    addProvider: async (input, guard) => {
      guard()
      if (readOnly || documentClosed()) throw new Error('Native provider configuration unavailable')
      await bridge.addModelProvider({ ...input, apiKey: '' })
      guard()
    },
    setSubagentSettings: (patch, guard) => subagents.update(current => ({ ...current, ...patch }), guard),
    get auth() { return currentAuth() }
  })

  const capabilities = createNativeP4CapabilitiesDomain({
    bridge, questions: questionSettings,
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
    }
  })

  const tasks = createNativeP4TasksDomain({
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
  })
  return [models, capabilities, tasks]
}
