import { SessionManager, type ExtensionAPI } from '@earendil-works/pi-coding-agent'
import type { AssistantMessage } from '@earendil-works/pi-ai'
import { expect, it, vi } from 'vitest'
import { autoNameSession } from '../../../src/main/agent/session-auto-name'

function fixture(reason = 'startup') {
  const manager = SessionManager.inMemory('/fixture')
  const model = { provider: 'fixture', id: 'current' }
  const usage = { input: 20, output: 4, cacheRead: 0, cacheWrite: 0, totalTokens: 24,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } }
  const reply: AssistantMessage = { role: 'assistant', model: model.id, provider: model.provider, api: 'openai-responses',
    timestamp: 2, stopReason: 'stop', usage, content: [{ type: 'text', text: '标题：“侧栏会话归档”' }] }
  const result = vi.fn(async () => reply)
  const streamSimple = vi.fn(() => ({ result }))
  const ctx = { sessionManager: manager, model, modelRegistry: { streamSimple } }
  const handlers = new Map<string, (event: object, context: typeof ctx) => unknown>()
  const emit = (type: string, event = {}) => handlers.get(type)!({ type, ...event }, ctx)
  const api = {
    on: (type: string, handler: (event: object, context: typeof ctx) => unknown) => { handlers.set(type, handler) },
    getSessionName: () => manager.getSessionName(),
    setSessionName: name => manager.appendSessionInfo(name),
    appendUsage: ({ kind, provider, model, usage }) => manager.appendUsage(kind, provider, model, usage)
  } satisfies Pick<ExtensionAPI, 'setSessionName' | 'getSessionName' | 'appendUsage'> & { on: unknown }
  void autoNameSession(api as unknown as ExtensionAPI)
  emit('session_start', { reason })
  manager.appendMessage({ role: 'user', timestamp: 1, content: [
    { type: 'text', text: '改进归档\n\n[文件参考 @a.txt]\n<reference-content>\nprivate\n</reference-content>' },
    { type: 'image', data: 'image-bytes', mimeType: 'image/png' }
  ] })
  manager.appendMessage({ ...reply, content: [{ type: 'thinking', thinking: 'thoughts' }, { type: 'text', text: '已更新侧栏。' }] })
  return { emit, manager, streamSimple, model, reply, result }
}

it('names the first completed turn once outside the prompt queue and records only independent usage', async () => {
  const h = fixture()
  expect(h.emit('agent_settled')).toBeUndefined()
  h.emit('agent_settled')
  expect(h.streamSimple).toHaveBeenCalledExactlyOnceWith(h.model, expect.objectContaining({
    messages: [{ role: 'user', content: JSON.stringify({ question: '改进归档', answer: '已更新侧栏。' }), timestamp: expect.any(Number) }]
  }), expect.objectContaining({ maxRetries: 0 }))
  await h.result.mock.results[0].value
  expect(h.manager.getSessionName()).toBe('侧栏会话归档')
  expect(h.manager.getBranch().map(entry => entry.type)).toEqual(['message', 'message', 'usage', 'session_info'])
  expect(h.manager.getBranch()[2]).toMatchObject({ kind: 'session_title', provider: 'fixture', model: 'current', usage: h.reply.usage })
})

it('leaves manual names intact before and during generation and skips old or aborted turns', async () => {
  for (const reason of ['resume', 'fork', 'reload', 'manual', 'aborted']) {
    const h = fixture(reason === 'manual' || reason === 'aborted' ? 'startup' : reason)
    if (reason === 'manual') h.manager.appendSessionInfo('自定')
    h.emit('agent_settled', { aborted: reason === 'aborted' })
    h.emit('agent_settled')
    expect(h.streamSimple).not.toHaveBeenCalled()
  }
  const h = fixture('new')
  h.emit('agent_settled')
  h.manager.appendSessionInfo('手动改名')
  await h.result.mock.results[0].value
  expect(h.manager.getSessionName()).toBe('手动改名')
  expect(h.manager.getLeafEntry()?.type).toBe('usage')
})

it('keeps a late completion out of a replacement SDK session', async () => {
  const h = fixture()
  h.emit('agent_settled')
  h.manager.newSession()
  await h.result.mock.results[0].value
  expect(h.manager.getSessionName()).toBeUndefined()
  expect(h.manager.getBranch()).toEqual([])
})

it('keeps the preview on failure or shutdown without retrying', async () => {
  for (const shutdown of [false, true]) {
    const h = fixture()
    if (!shutdown) h.result.mockRejectedValueOnce(new Error('offline'))
    h.emit('agent_settled')
    if (shutdown) await h.emit('session_shutdown')
    else await Promise.resolve()
    h.emit('agent_settled')
    expect(h.streamSimple).toHaveBeenCalledTimes(1)
    expect(h.manager.getSessionName()).toBeUndefined()
  }
})
