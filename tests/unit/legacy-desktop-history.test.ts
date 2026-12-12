import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fauxAssistantMessage, fauxProvider, InMemoryCredentialStore, normalizeContext, type ImageContent, type ToolResultMessage } from '@earendil-works/pi-ai'
import { createAgentSession, DefaultResourceLoader, ModelRegistry, ModelRuntime, SessionManager, SettingsManager } from '@earendil-works/pi-coding-agent'
import { expect, it, vi } from 'vitest'
import { createLegacyDesktopHistoryBoundary, hasUnverifiedDesktopHistory } from '../../src/main/agent/legacy-desktop-history'
import { COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_TAINT_ENTRY } from '../../src/shared/legacy-desktop-history'

const image: ImageContent = { type: 'image', mimeType: 'image/png', data: 'c3ludGhldGlj' }
const screenshot: ToolResultMessage = { role: 'toolResult', toolName: COMPUTER_USE_OBSERVE_TOOL,
  toolCallId: 'legacy-observe', isError: false, content: [image], timestamp: 1 }
const context = normalizeContext({ messages: [{ role: 'user', content: 'Text-only request', timestamp: 1 }] })
const denied = /egress denied/

async function fixture(manager = SessionManager.inMemory('/fixture')) {
  const raw = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false })
  const faux = fauxProvider({ provider: 'pion-history-fixture', models: [{ id: 'fixture', input: ['text', 'image'] }] })
  raw.registerNativeProvider(faux.provider)
  const model = faux.getModel()
  const auth = vi.spyOn(raw, 'getAuth')
  const boundary = createLegacyDesktopHistoryBoundary(raw, manager)
  return { manager, raw, faux, model, auth, models: boundary.models }
}

it.each([1, 2, undefined])('rejects retained markers (version %s) off-branch before auth or summary egress', async version => {
  const f = await fixture()
  const root = f.manager.appendMessage({ role: 'user', content: 'text', timestamp: 1 })
  f.manager.appendCustomEntry(COMPUTER_USE_TAINT_ENTRY, version === undefined ? {} : {
    version, retention: 'sdk-session', runtimeId: 'formerly-approved', scopeRevision: 4,
    ...(version === 2 ? { provider: f.model.provider, modelId: f.model.id, observationRequestId: 'old-observe' } : {})
  })
  f.manager.branchWithSummary(root, 'summary without the image')
  const registry = new ModelRegistry(f.models)
  await expect(f.models.getAuth(f.model)).rejects.toThrow(denied)
  await expect(registry.getProviderAuth(f.model.provider)).rejects.toThrow(denied)
  await expect(registry.getApiKeyAndHeaders(f.model)).resolves.toMatchObject({ ok: false, error: expect.stringMatching(denied) })
  await expect(registry.complete(f.model, context)).resolves.toMatchObject({ stopReason: 'error', errorMessage: expect.stringMatching(denied) })
  expect(f.auth).not.toHaveBeenCalled()
  expect(f.faux.state.callCount).toBe(0)
})

it('rejects pending and retained unproven image results at the SDK stream boundary', async () => {
  const f = await fixture()
  const provider = f.models.getProvider(f.model.provider)!
  // The request itself can contain a result before the SDK transcript records it.
  const toolImage = { ...screenshot, toolName: 'mcp_unverified_image' }
  const result = f.models.streamSimple(f.model, { messages: [toolImage] })
  await expect(result.result()).resolves.toMatchObject({ stopReason: 'error', errorMessage: expect.stringMatching(denied) })
  await expect(f.models.resolveModel(f.model, [toolImage], { reason: 'direct', thinkingLevel: 'off' })).rejects.toThrow(denied)
  f.manager.appendMessage(screenshot)
  // A provider handle captured while clean must recheck on invocation.
  const handle = { id: 'fixture', provider: f.model.provider, modelId: f.model.id, api: f.model.api }
  const stream = provider.streamSimple(f.model, context)
  const events = []
  for await (const event of stream) events.push(event.type)
  expect(events).toEqual(['error'])
  await expect(f.models.fetchDeferred(f.model, handle)).resolves.toMatchObject({ stopReason: 'error' })
  await expect(f.models.getRegisteredNativeProvider(f.model.provider)!.fetchDeferred!(f.model, handle).result()).resolves.toMatchObject({ stopReason: 'error' })
  await expect(f.models.cancelDeferred(f.model, handle)).rejects.toThrow(denied)
  expect(f.auth).not.toHaveBeenCalled()
  expect(f.faux.state).toMatchObject({ callCount: 0, deferredFetchCount: 0, cancelledDeferred: [] })
})

it('allows ordinary attachments in non-forks and text-only forks, but blocks copied user images', async () => {
  const f = await fixture()
  const attachment = { role: 'user' as const, content: [image], timestamp: 4 }
  f.manager.appendMessage(attachment)
  f.faux.setResponses([fauxAssistantMessage('attachment OK'), fauxAssistantMessage('fork OK')])
  await expect(f.models.completeSimple(f.model, { messages: [attachment] })).resolves.toMatchObject({ stopReason: 'stop' })

  const fork = SessionManager.inMemory('/fixture', { parentSession: '/not-read/parent.jsonl' })
  const root = fork.appendMessage({ role: 'system', content: '', sections: { preamble: 'Instructions' }, timestamp: 1 })
  fork.appendMessage({ role: 'user', content: 'ordinary prior turn', timestamp: 2 })
  fork.branchWithSummary(root, 'ordinary summary')
  const user = fork.appendMessage({ role: 'user', content: 'original', timestamp: 3 })
  fork.appendContextEdit(user, { content: 'edited text' })
  fork.appendContextEdit(user, null)
  const forkModels = createLegacyDesktopHistoryBoundary(f.raw, fork).models
  await expect(forkModels.completeSimple(f.model, context)).resolves.toMatchObject({ stopReason: 'stop' })

  fork.appendMessage(structuredClone(attachment))
  // Omitting the copied image from the request still leaves it in the fork's history.
  await expect(forkModels.completeSimple(f.model, context))
    .resolves.toMatchObject({ stopReason: 'error', errorMessage: expect.stringMatching(denied) })
  expect(f.auth).toHaveBeenCalledTimes(2)
  expect(f.faux.state.callCount).toBe(2)
})

it('keeps off-branch and omitted context image replacements private', () => {
  const manager = SessionManager.inMemory('/fixture')
  const root = manager.appendMessage({ role: 'user', content: 'original', timestamp: 1 })
  manager.appendContextEdit(root, { content: [image] })
  expect(hasUnverifiedDesktopHistory(manager)).toBe(false)
  const tool = manager.appendMessage({ ...screenshot, content: [{ type: 'text', text: 'plain tool output' }] })
  manager.appendContextEdit(tool, { content: [image] })
  manager.appendContextEdit(tool, null)
  manager.branch(root)
  expect(hasUnverifiedDesktopHistory(manager)).toBe(true)
  const entries = manager.getEntries()
  const edit = entries.findLast(entry => entry.type === 'context_edit' && entry.targetId === tool && entry.replacement !== null)!
  expect(hasUnverifiedDesktopHistory({ getEntries: () => [edit], getHeader: () => manager.getHeader() })).toBe(true)
})

it('blocks actual SDK manual compaction, branch summaries and model-generated bug report summaries', async () => {
  const cwd = await mkdtemp(join(tmpdir(), 'pion-legacy-history-'))
  try {
    const f = await fixture(SessionManager.inMemory(cwd))
    const root = f.manager.appendMessage({ role: 'user', content: 'earlier turn'.repeat(300), timestamp: 1 })
    f.manager.appendCustomEntry(COMPUTER_USE_TAINT_ENTRY, { version: 1, retention: 'sdk-session' })
    f.manager.appendMessage({ role: 'user', content: 'last turn', timestamp: 2 })
    const settingsManager = SettingsManager.inMemory({ compaction: { keepRecentTokens: 1, reserveTokens: 1024 },
      branchSummary: { reserveTokens: 1024 } })
    const agentDir = join(cwd, 'agent')
    const resourceLoader = new DefaultResourceLoader({ cwd, agentDir, settingsManager, noExtensions: true, noSkills: true,
      noPromptTemplates: true, noThemes: true, noContextFiles: true })
    await resourceLoader.reload()
    const { session } = await createAgentSession({ cwd, agentDir, resourceLoader, settingsManager,
      sessionManager: f.manager, model: f.model, modelRuntime: f.models, noTools: 'builtin' })
    try {
      await expect(session.compact()).rejects.toThrow(denied)
      await expect(session.navigateTree(root, { summarize: true })).rejects.toThrow(denied)
      await expect(session.summarizeForBugReport({ signal: new AbortController().signal })).rejects.toThrow(denied)
      expect(f.auth).not.toHaveBeenCalled()
      expect(f.faux.state.callCount).toBe(0)
    } finally { session.dispose() }
  } finally { await rm(cwd, { recursive: true, force: true }) }
})
