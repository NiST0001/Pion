import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import type { BackendRecord, BackendSessionInfoSnapshot } from '../../../src/main/agent/types'
import type { LiveMessageIdentityScope } from '../../../src/main/agent/live-session-state'
import { RunStore } from '../../../src/main/run-store'
import { PION_MESSAGE_IDENTITY_TYPE } from '../../../src/shared/message-identities'

async function fixture() {
  const store = new RunStore(join(tmpdir(), `pion-identity-${randomUUID()}.json`))
  await store.load()
  const bridge = new AgentBridge(store)
  const internal = bridge as unknown as {
    backendPool: { add(backend: BackendRecord): void }
    historyRevision: number
    sessionSelectionGeneration: number
    sessionInfoSnapshots: WeakMap<BackendRecord, BackendSessionInfoSnapshot>
    attachBackendEvents(backend: BackendRecord): void
    querySessionInfo(backend: BackendRecord): Promise<unknown>
    captureLiveMessageIdentityScope(backend: BackendRecord, client: BackendRecord['client']): LiveMessageIdentityScope | undefined
    syncBackendSession(): Promise<unknown>
    refreshRunCheckpoint(): Promise<unknown>
    pushSessionInfo(): Promise<unknown>
    refreshSidebarSessions(): Promise<unknown>
    dispatchNextLocalFollowUp(): void
  }
  for (const method of ['syncBackendSession', 'refreshRunCheckpoint', 'pushSessionInfo', 'refreshSidebarSessions'] as const) {
    vi.spyOn(internal, method).mockResolvedValue(undefined)
  }
  vi.spyOn(internal, 'dispatchNextLocalFollowUp').mockImplementation(() => undefined)
  const listeners: ((event: unknown) => void)[] = []
  const getState = vi.fn(async () => ({ sessionId: 'session', sessionFile: '/session',
    isStreaming: false, isCompacting: false, messageCount: 0, pendingMessageCount: 0 }))
  const client = { onEvent: (listener: (event: unknown) => void) => listeners.push(listener), getState }
  const epoch = {}
  const backend = { key: 'identity', cwd: '/project', sessionPath: '/session', phase: 'running',
    busy: false, compacting: false, pendingRunIds: [], startPromise: Promise.resolve(), client,
    capabilityNoticeEpoch: epoch,
    capability: { epoch, noticeClient: client, notice: { runtimeId: 'runtime', cwd: '/project', sessionPath: '/session' } }
  } as unknown as BackendRecord
  internal.backendPool.add(backend)
  internal.sessionInfoSnapshots = new WeakMap()
  internal.attachBackendEvents(backend)
  // This is the ordinary positive query used by native prepare, never a scope-triggered RPC.
  await internal.querySessionInfo(backend)
  getState.mockClear()
  const emit = (event: unknown) => listeners[0](event)
  const scope = () => internal.captureLiveMessageIdentityScope(backend, backend.client)
  const message = { role: 'assistant', content: [{ type: 'text', text: 'reply' }], _pionEntryInputId: 'source' }
  const lifecycle = () => {
    emit({ type: 'message_start', message })
    emit({ type: 'message_end', message })
  }
  const receipt = () => emit({ type: 'entry_appended', entry: { type: 'custom', customType: PION_MESSAGE_IDENTITY_TYPE,
    data: { version: 1, runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session',
      inputId: 'source', entryId: 'disk', role: 'assistant' } } })
  const entryId = () => backend.liveState?.snapshot('/project', '/session').events
    .flatMap((event) => event.type === 'message_end' ? [(event.message as { _pionLiveEntryId?: string })._pionLiveEntryId] : [])
  return { internal, backend, client, getState, scope, emit, lifecycle, receipt, entryId }
}

describe('native message identity scope from existing runtime receipts', () => {
  it('feeds the positively cached runtime/session scope into actual root event projection', async () => {
    const h = await fixture()
    expect(h.scope()).toEqual({ runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session' })
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual(['disk'])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it.each(['client', 'noticeClient', 'runtime', 'epoch', 'noticeEpoch', 'selection', 'revision', 'cwd', 'noticePath',
    'backendPath', 'cachedPath', 'sessionFile', 'sessionId', 'noNotice', 'noCache', 'quarantined'])(
    'keeps %s mismatch unknown without querying or trusting the receipt', async (kind) => {
      const h = await fixture()
      const capability = h.backend.capability!
      const cached = h.internal.sessionInfoSnapshots.get(h.backend)!
      switch (kind) {
        case 'client': h.backend.client = { ...h.client } as unknown as BackendRecord['client']; break
        case 'noticeClient': capability.noticeClient = {} as BackendRecord['client']; break
        case 'runtime': capability.notice!.runtimeId = 'replacement'; break
        case 'epoch': capability.epoch = {}; h.backend.capabilityNoticeEpoch = capability.epoch; break
        case 'noticeEpoch': h.backend.capabilityNoticeEpoch = {}; break
        case 'selection': h.internal.sessionSelectionGeneration++; break
        case 'revision': h.internal.historyRevision++; break
        case 'cwd': capability.notice!.cwd = '/other'; break
        case 'noticePath': capability.notice!.sessionPath = '/other'; break
        case 'backendPath': h.backend.sessionPath = '/other'; break
        case 'cachedPath': cached.sessionPath = '/other'; break
        case 'sessionFile': cached.info.sessionFile = '/other'; break
        case 'sessionId': cached.info.sessionId = ''; break
        case 'noNotice': capability.notice = undefined; break
        case 'noCache': h.internal.sessionInfoSnapshots.delete(h.backend); break
        case 'quarantined': capability.quarantined = true; break
      }
      expect(h.scope()).toBeUndefined()
      h.lifecycle(); h.receipt()
      expect(h.entryId() ?? []).not.toContain('disk')
      expect(h.getState).not.toHaveBeenCalled()
    })

  it('rejects a prior notice and cache after a client replacement at the same path', async () => {
    const h = await fixture()
    h.backend.client = { ...h.client } as unknown as BackendRecord['client']
    h.internal.attachBackendEvents(h.backend)
    expect(h.scope()).toBeUndefined()
    // Old client packets are discarded before projection, including plausible receipts.
    h.lifecycle(); h.receipt()
    expect(h.entryId() ?? []).toEqual([])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('rejects runtime changes across a pending positive query and a later old notice', async () => {
    const h = await fixture()
    let release!: () => void
    const pending = new Promise<void>((resolve) => { release = resolve })
    h.getState.mockImplementationOnce(async () => {
      await pending
      return { sessionId: 'session', sessionFile: '/session', isStreaming: false,
        isCompacting: false, messageCount: 0, pendingMessageCount: 0 }
    })
    const query = h.internal.querySessionInfo(h.backend)
    h.backend.capability!.notice!.runtimeId = 'new-runtime'
    release(); await query
    expect(h.scope()).toBeUndefined()
    await h.internal.querySessionInfo(h.backend)
    expect(h.scope()?.runtimeId).toBe('new-runtime')
    h.backend.capability!.notice!.runtimeId = 'runtime'
    expect(h.scope()).toBeUndefined()
    h.getState.mockClear()
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual([undefined])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('does not upgrade notification-only cache or use ComputerUse source as scope', async () => {
    const h = await fixture()
    const cached = h.internal.sessionInfoSnapshots.get(h.backend)!
    h.internal.sessionInfoSnapshots.set(h.backend, { client: cached.client, cwd: cached.cwd,
      capability: cached.capability, capabilityEpoch: cached.capabilityEpoch, revision: cached.revision,
      sessionPath: cached.sessionPath, info: cached.info })
    h.backend.computerUseRuntimeId = 'runtime'
    h.backend.computerUseAgentNonce = 'source'
    expect(h.scope()).toBeUndefined()
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual([undefined])
    expect(h.getState).not.toHaveBeenCalled()
  })
})
