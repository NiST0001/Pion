import { expect, it, vi } from 'vitest'
import type { AgentSession, AgentSessionEvent, SessionMessageEntry } from '@earendil-works/pi-coding-agent'
import { NATIVE_USER_APPEND_ENTRY, NATIVE_USER_APPEND_ENV, nativeUserAppendEvent, nativeUserAppendStart } from '../../../../src/host/native/conversation/history-live-evidence'
import { LiveSessionProjection } from '../../../../src/main/agent/live-session-state'
import { createMessageIdentities } from '../../../../src/main/agent/message-identities'

it('hands each successful SDK user append to native STATE by object identity before any assistant event', async () => {
  vi.stubEnv(NATIVE_USER_APPEND_ENV, '1')
  try {
    const scope = { cwd: '/project', sessionPath: '/sdk/session.jsonl', sessionId: 'session', runtimeId: 'runtime' }
    const entries: SessionMessageEntry[] = []
    const actualAppend = vi.fn((message: SessionMessageEntry['message']) => {
      const id = `e${entries.length}`
      entries.push({ type: 'message', id, message, parentId: entries.at(-1)?.id ?? null, timestamp: 'entry-clock' })
      return id
    })
    const manager = { appendMessage: actualAppend, getEntry: (id: string) => entries.find(entry => entry.id === id),
      getBranch: () => entries, getLeafId: () => entries.at(-1)?.id ?? null, getCwd: () => scope.cwd,
      getSessionFile: () => scope.sessionPath, getSessionId: () => scope.sessionId }
    let sdkListener!: (event: AgentSessionEvent) => void
    const session = { sessionManager: manager, subscribe: (f: typeof sdkListener) => { sdkListener = f; return () => {} },
      dispose: () => {} } as unknown as AgentSession
    createMessageIdentities(scope.runtimeId).attach(session)
    const backend = new LiveSessionProjection()
    const lifecycle: unknown[] = []
    const receipts: Record<string, unknown>[] = []
    session.subscribe(event => {
      const packet = event as unknown as Record<string, unknown>
      if (Object.hasOwn(packet, '_pionSdkUserAppend')) receipts.push(packet)
      else lifecycle.push(packet._pionSdkUserAppendSource)
    })
    const snapshot = () => backend.snapshot(scope.cwd, scope.sessionPath).events
    for (const index of [0, 1]) {
      const message = { role: 'user' as const, timestamp: 7, content: [
        { type: 'text' as const, text: 'same' }, { type: 'image' as const, mimeType: 'image/png', data: 'original-image' }
      ] }
      sdkListener({ type: 'message_start', message }); sdkListener({ type: 'message_end', message })
      expect(receipts).toHaveLength(index)
      const entryId = manager.appendMessage(message)
      await Promise.resolve()
      expect(actualAppend).toHaveBeenCalledTimes(index + 1)
      expect(entries.at(-1)?.message).toBe(message)
      expect(message.content[1].data).toBe('original-image')
      expect(receipts).toHaveLength(index + 1)
      expect(JSON.stringify(receipts[index])).not.toContain('original-image')
      expect(nativeUserAppendStart(receipts[index], { ...scope, sessionPath: '/retired' })).toBeUndefined()
      const observed = nativeUserAppendStart(receipts[index], scope)!
      expect(observed[NATIVE_USER_APPEND_ENTRY]).toBe(entryId)
      backend.record(observed, scope, true)
      expect(backend.annotateEvent(observed).message).toMatchObject({ _pionNativeEntryId: entryId })
      backend.record(nativeUserAppendStart(receipts[index], scope)!, scope, true)
      expect(snapshot()).toHaveLength(index + 1)
    }
    expect(lifecycle).toEqual([true, true, true, true])
    expect(snapshot()).toMatchObject([
      { message: { _pionNativeEntryId: 'e0' } }, { message: { _pionNativeEntryId: 'e1' } }
    ])
  } finally { vi.unstubAllEnvs() }
})

const scope = { cwd: '/project', sessionPath: '/sdk/session.jsonl', sessionId: 'session', runtimeId: 'runtime' }
const inputId = `${scope.runtimeId}:message:1`
const append = (message: SessionMessageEntry['message']) => nativeUserAppendEvent({ type: 'message', id: 'entry',
  parentId: null, timestamp: 'entry-clock', message }, message, inputId, scope)

it.each([
  ['redacted', { redacted: true }], ['private', { private: null }],
  ['widget key', { widgetKey: 'internal' }], ['widget lines', { widgetLines: [] }]
] as const)('keeps %s data out of append display at the message and content-block boundaries', (_kind, marker) => {
  const block = { type: 'text' as const, text: 'hidden body' }
  const visible = { role: 'user' as const, timestamp: 7, content: [block] }
  const packet = append(visible)!
  const hiddenMessage = Object.freeze({ ...visible, ...marker })
  const hiddenBlock = Object.freeze({ ...block, ...marker })
  const hiddenContent = Object.freeze({ ...visible, content: [hiddenBlock] })
  expect(append(hiddenMessage)).toBeUndefined()
  expect(append(hiddenContent)).toBeUndefined()
  // The receiving display boundary also refuses markers if present on a packet.
  expect(nativeUserAppendStart({ ...packet, message: { ...hiddenMessage, _pionEntryInputId: inputId } }, scope)).toBeUndefined()
  expect(nativeUserAppendStart({ ...packet, message: { ...hiddenContent, _pionEntryInputId: inputId } }, scope)).toBeUndefined()
  expect(hiddenMessage.content).toBe(visible.content)
  expect(hiddenContent.content[0]).toEqual({ ...block, ...marker })
})

it('omits redacted parts while retaining the public text and byte-free image slot', () => {
  const parts = [
    { type: 'text' as const, text: 'hidden body', redacted: true },
    { type: 'text' as const, text: 'public body', redacted: false },
    { type: 'image' as const, mimeType: 'image/png', data: 'hidden pixels', redacted: true },
    { type: 'image' as const, mimeType: 'image/png', data: 'public original pixels' }
  ]
  const message = { role: 'user' as const, timestamp: 7, content: parts }
  const packet = append(message)!
  const display = JSON.parse(JSON.stringify(packet)) as typeof packet
  const expected = [{ type: 'text', text: 'public body' }, { type: 'image', mimeType: 'image/png', data: '' }]
  expect(display.message.content).toEqual(expected)
  const start = nativeUserAppendStart(display, scope)!
  expect(start.message.content).toEqual(expected)
  const live = new LiveSessionProjection()
  live.record(start, scope, true)
  expect(live.snapshot(scope.cwd, scope.sessionPath).events).toMatchObject([
    { message: { content: [{ type: 'text', text: 'public body' }], _pionNativeEntryId: 'entry' } }
  ])
  expect(message.content).toBe(parts)
  expect(message.content[0]).toMatchObject({ text: 'hidden body', redacted: true })
  expect(message.content[3]).toMatchObject({ data: 'public original pixels' })
})
