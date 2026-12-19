import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import type { BridgeRuntime } from '../../../../src/main/agent/agent-bridge/runtime'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import { LiveSessionProjection } from '../../../../src/main/agent/live-session-state'
import type { BackendRecord } from '../../../../src/main/agent/types'
import { CapabilitySettingsStore } from '../../../../src/main/capability-settings'
import { RunStore } from '../../../../src/main/run-store'
import { CREATION_TOOL_NAME } from '../../../../src/shared/capabilities'
import { CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE } from '../../../../src/shared/capability-settings'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { ImageContent } from '../../../../src/shared/types'

function signal() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}

/** Real Start, application and dispatch with an in-memory SDK client and isolated stores. */
async function fixture() {
  const cwd = await mkdtemp(join(tmpdir(), 'oneiron-draft-refresh-'))
  const store = new CapabilitySettingsStore(join(cwd, 'capabilities.json'))
  const runs = new RunStore(join(cwd, 'runs.json'))
  onTestFinished(async () => { await store.shutdown(); await runs.flush(); await rm(cwd, { recursive: true, force: true }) })
  await Promise.all([store.get(), runs.load()])
  const intent = { cwd, sessionId: null, sessionPath: null, selectionRevision: 1 }
  const actual = (n: number) => ({ ...intent, sessionId: `sdk-${n}`, sessionPath: join(cwd, `${n}.jsonl`) })
  const replacing = signal(), replace = signal(), invoked = signal(), accept = signal()
  const plan = join(cwd, 'pion-plan-mode-extension.ts')
  const command = (name: string, path: string, description = '') => ({ name, description, source: 'extension',
    sourceInfo: { path, source: path.startsWith('<inline:') ? 'inline' : 'cli', scope: 'temporary', origin: 'top-level' } })
  let n = 0
  const client = {
    getState: async () => ({ sessionId: actual(n).sessionId, sessionFile: actual(n).sessionPath, messageCount: 0,
      model: { provider: 'fixture', id: 'exact' }, thinkingLevel: 'high', isStreaming: false, isCompacting: false, pendingMessageCount: 0 }),
    getCommands: async () => [command('plan', plan), command(CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE,
      JSON.stringify({ version: 1, runtimeId: `runtime-${n}`, cwd, sessionPath: actual(n).sessionPath,
        revision: store.getSnapshot()!.revision, subagentsEnabled: false, items: [], notices: [] }))],
    newSession: vi.fn(async () => { replacing.resolve(); await replace.promise; n++; return { cancelled: false } }),
    prompt: vi.fn(async (text: string, _images?: ImageContent[]) => {
      if (text.startsWith('/')) return 'handled'
      invoked.resolve(); await accept.promise; return 'started'
    })
  }
  const liveState = new LiveSessionProjection()
  const capability = newBackendCapabilityState(0)
  Object.assign(capability, { state: 'applied', appliedRevision: 0, planCommandPath: plan })
  const backend: BackendRecord = { key: 'draft', cwd, liveState, capability, client: client as unknown as BackendRecord['client'],
    phase: 'running', pendingRunIds: [], busy: false, compacting: false, startPromise: Promise.resolve() }
  const bridge = new AgentBridge(runs) as BridgeRuntime
  const stop = vi.fn(async () => { await capability.applyPromise?.catch(() => {}) })
  Object.assign(bridge, { newSessionKey: () => backend.key, getProjectTrust: () => ({ decision: 'trusted' }),
    win: { webContents: { mainFrame: {}, send: vi.fn() } }, listSessions: async () => [], stopHistoryWriter: stop,
    pushSessionInfo: vi.fn(), pushRunningSessionPaths: vi.fn(), refreshSidebarSessions: vi.fn(), setActiveBackendStatus: vi.fn() })
  bridge.backendPool.add(backend)
  bridge.configureCapabilitySettings(store)
  const preparedTarget = vi.fn(), attachmentsAccepted = vi.fn(), consumeReferences = vi.fn()
  const images: ImageContent[] = [{ type: 'image', mimeType: 'image/png', data: 'eA==' }]
  const media = { attachmentIds: ['attachment'], referenceIds: ['reference'] }
  const conversation = createNativeConversationService({
    assertCurrent() {}, tracksSendInvocation: true, preparedTarget, attachmentsAccepted, consumeReferences,
    resolveAttachments: () => images, resolveReferences: (_ids, _logical, _actual, _guard, message) => `${message}+reference`,
    prepareNew: (target, mode, guard) => bridge.prepareNativeNewConversation(target, mode, guard),
    prepare: (target, guard, expectedBackendId) => bridge.prepareNativeConversation(target, guard, { expectedBackendId }),
    invoke: async (method, params, accepted, called) => {
      const p = params as { target: NativeConversationTarget; expectedBackendId: string; message: string; mode: 'plan'; images: ImageContent[] }
      if (method === 'project.trust.get') return { decision: 'trusted' }
      if (method === 'agent.mode.set') return bridge.setMode(p.mode)
      if (method === 'session.state') return bridge.getNativeConversationState(p.target)
      if (method === 'agent.send' || method === 'agent.queue') return bridge.dispatchNativePrepared(p.target, p.expectedBackendId,
        method === 'agent.send' ? 'send' : 'queue', p.message, p.images, accepted, called)
      throw new Error(`Unexpected ${method}`)
    }
  })
  await conversation.requestParsed('conversation.select', { target: intent })
  expect(await conversation.requestParsed('conversation.start', { target: intent, mode: 'plan' })).toMatchObject({ phase: 'accepted' })
  bridge.yoloSessions.add(backend.key)
  conversation.setBackendYoloApproval(liveState.backendId, true)
  const send = (kind: 'send' | 'queue') => conversation.requestParsed('conversation.send', {
    target: intent, mode: 'plan', kind, message: 'draft', ...media })
  return { bridge, conversation, client, backend, capability, intent, actual, store, replacing, replace, invoked, accept, send,
    preparedTarget, attachmentsAccepted, consumeReferences, media, images, stop, runs }
}

it.each(['send', 'queue'] as const)('joins the real draft reload before first %s and binds only the accepted allocation', async kind => {
  const h = await fixture()
  const id = `tool:${CREATION_TOOL_NAME}`
  await h.store.update(0, { type: 'toggle', id, enabled: false }, [{ id, kind: 'tool', name: CREATION_TOOL_NAME,
    label: '创作', origin: 'pion', description: '', enabled: true, available: true }])
  await h.replacing.promise
  const sending = h.send(kind)
  h.bridge.notifyPluginResourcesChanged('creation')
  await new Promise<void>(resolve => setImmediate(resolve))
  expect(h.client.newSession).toHaveBeenCalledOnce()
  expect(h.client.prompt).not.toHaveBeenCalled()
  h.replace.resolve()
  await Promise.race([h.invoked.promise, sending])
  expect(h.capability).toMatchObject({ state: 'applied', appliedRevision: 1, appliedResourceGeneration: 1 })
  expect(h.client.newSession).toHaveBeenCalledTimes(2)
  expect(h.conversation.selectedTarget()).toEqual(h.intent)
  expect(h.conversation.modelTarget(h.intent)).toEqual(h.actual(2))
  expect(h.preparedTarget).not.toHaveBeenCalled()
  expect(h.client.prompt.mock.calls.filter(([text]) => !text.startsWith('/'))).toEqual([['draft+reference', h.images]])
  h.bridge.notifyPluginResourcesChanged()
  h.accept.resolve()
  expect(await sending).toMatchObject({ phase: 'accepted', target: h.actual(2), info: { yolo: true,
    sessionId: 'sdk-2', sessionFile: h.actual(2).sessionPath, liveState: { backendId: h.backend.liveState!.backendId } } })
  expect(h.capability).toMatchObject({ state: 'pending', resourceGeneration: 2, appliedResourceGeneration: 1 })
  expect(h.runs.get(h.backend.activeRunId!)).toMatchObject({ sessionId: 'sdk-2', sessionPath: h.actual(2).sessionPath })
  expect(h.preparedTarget).toHaveBeenCalledExactlyOnceWith(h.intent, h.actual(2), expect.any(Function), h.media)
  expect(h.attachmentsAccepted).toHaveBeenCalledExactlyOnceWith(h.media.attachmentIds, h.actual(2))
  expect(h.consumeReferences).toHaveBeenCalledExactlyOnceWith(h.media.referenceIds)
  h.conversation.retire()
  await h.conversation.shutdownExternalMutations()
  expect(h.stop).not.toHaveBeenCalled()
})

it('discards an unused draft during plugin refresh without publishing its replacement to the next selection', async () => {
  const h = await fixture()
  h.bridge.notifyPluginResourcesChanged()
  await h.replacing.promise
  const target = { ...h.intent, selectionRevision: 2 }
  await h.conversation.requestParsed('conversation.select', { target })
  h.replace.resolve()
  await h.conversation.shutdownExternalMutations()
  expect(h.stop).toHaveBeenCalledOnce()
  expect(h.client.prompt).not.toHaveBeenCalled()
  expect(h.conversation.selectedTarget()).toEqual(target)
  expect(h.conversation.modelTarget(target)).toBeUndefined()
})
