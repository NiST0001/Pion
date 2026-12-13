import { expect, it, vi } from 'vitest'
import { parseNativeConversationParams } from '../../../../src/shared/desktop-protocol/native-conversation'
import { parseNativeDraftParams } from '../../../../src/shared/desktop-protocol/native-drafts'
import { parseNativeTextParams } from '../../../../src/shared/desktop-protocol/native-text-transport'
import { parseNativeReadingDocument, parseNativeReadingParams } from '../../../../src/shared/desktop-protocol/native-reading'
import { parseNativeP4ModelsArgs } from '../../../../src/shared/desktop-protocol/native-p4-models'
import { parseNativeTerminalInput } from '../../../../src/shared/desktop-protocol/native-p6-terminal'
import { parseNativeReferenceParams, isNativeReferencePath } from '../../../../src/shared/desktop-protocol/native-references'
import { decodeImageBase64 } from '../../../../src/shared/tool-images'
import { DEFAULT_SUBAGENT_SETTINGS, validateSubagentSettings } from '../../../../src/shared/subagents'
import { plannedSubagentBatch, projectSubagentBatchResult } from '../../../../src/shared/subagent-batches'
import { normalizeSessionTasks } from '../../../../src/shared/task-history'
import { responsesDisplaySummary } from '../../../../src/shared/responses-display-summary'
import { createNativeP4AuthController } from '../../../../src/host/native/business/auth'

const target = { cwd: '/work', sessionPath: '/sdk/a', sessionId: 'session', selectionRevision: 1 }
const raw = (v: unknown) => JSON.stringify(v)
it('keeps original NUL and control text through send, draft, and private transfer', () => {
  const text = 'original\0\u001b\n🙂'
  expect(parseNativeConversationParams('conversation.send', raw({ target, message: text, kind: 'send', mode: 'build', future: true })).message).toBe(text)
  const key = { cwd: target.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId, localDraftId: null }
  expect(parseNativeDraftParams('drafts.save', raw({ key, expectedRevision: 0, text, attachmentIds: [], referenceIds: [], future: true })).text).toBe(text)
  expect(parseNativeTextParams('session.text.append', raw({ target, id: 'text-11111111-1111-4111-8111-111111111111', sequence: 0, text, future: true })).text).toBe(text)
})
it('keeps full reading documents and extensions without fake file or field quotas', () => {
  const position = { entryId: 'sdk'.repeat(2000), offset: 12.5, follow: false, extension: true }
  const records = Array.from({ length: 5000 }, (_, i) => ({ cwd: `/work/${i}`, sessionPath: '/sdk/a', position }))
  expect(parseNativeReadingDocument(raw({ version: 1, records, extension: true })).records).toHaveLength(5000)
  const { extension: _, ...coordinates } = position
  expect(parseNativeReadingParams('reading.set', raw({ target: { cwd: '/work', sessionPath: '/sdk/a', selectionRevision: 1 }, position, extension: true })).position).toEqual(coordinates)
})
it('uses actual timer range while retaining explicit concurrency, turns, and result settings', () => {
  const settings = { ...DEFAULT_SUBAGENT_SETTINGS, maxParallel: 200, timeoutMinutes: 35791, maxTurns: 9000, maxResultChars: 900000 }
  expect(validateSubagentSettings(settings)).toEqual(settings)
  expect(parseNativeP4ModelsArgs('setSubagentSettings', { maxParallel: 200, timeoutMinutes: 35791, maxTurns: 9000, maxResultChars: 900000, future: true })).toEqual({ maxParallel: 200, timeoutMinutes: 35791, maxTurns: 9000, maxResultChars: 900000 })
  expect(() => validateSubagentSettings({ ...settings, timeoutMinutes: 35792 })).toThrow()
})
it('keeps SDK model identity, labels and URL-supported provider values', () => {
  const result = parseNativeP4ModelsArgs('addProvider', { providerId: 'Custom Provider', baseUrl: 'https://example.test/v1?api-version=2025#sdk', api: 'openai-responses', modelIds: ['model alias\0'], contextWindow: 50000000, maxTokens: 1000000, reasoning: true, imageInput: true, authHeader: true, future: true })
  expect(result.providerId).toBe('Custom Provider')
  expect(result.modelIds).toEqual(['model alias\0'])
})
it('keeps full subagent result summaries and all planned identities', () => {
  const tasks = Array.from({ length: 120 }, (_, index) => ({ name: `child-${index}-${'x'.repeat(100)}` }))
  const plan = plannedSubagentBatch({ tasks })!
  const summary = '正文\0'.repeat(10000)
  const result = projectSubagentBatchResult({ subagentBatch: { version: 1, tasks: plan.tasks.map(task => ({ ...task, status: 'completed', summary })) } }, plan, true)!
  expect(result.tasks).toHaveLength(120)
  expect(result.tasks[119].summary).toBe(summary)
  expect(result.tasks[119].summaryTruncated).toBeUndefined()
})
it('keeps large base64, terminal text, and ordinary OS path characters', () => {
  const data = Buffer.alloc(130000, 1).toString('base64')
  expect(decodeImageBase64(data)).toHaveLength(130000)
  const input = { terminalId: 't', data: '\0\u001b🙂'.repeat(100000), future: true }
  expect(parseNativeTerminalInput('write', input).data).toBe(input.data)
  expect(isNativeReferencePath('folder/a:b\\c\n.ts')).toBe(true)
  const query = '\0\u202e\ufffd'
  expect(parseNativeReferenceParams('references.list', raw({ target, query, limit: 100, future: true })).query).toBe(query)
})
it('keeps complete task metadata and SDK public summaries with extension fields', () => {
  const subject = '任务\0'.repeat(40000)
  expect(normalizeSessionTasks(Array.from({ length: 5000 }, (_, id) => ({ id, subject, blockedBy: [] }))))!.toHaveLength(5000)
  const paragraph = ' 摘要\0\u001b '.repeat(2000)
  const item = { type: 'reasoning', id: 'r', future: true, status: 'future-status', summary: Array.from({ length: 130 }, () => ({ type: 'summary_text', text: paragraph, future: true })) }
  const summary = responsesDisplaySummary({ role: 'assistant', provider: 'openai', api: 'openai-responses', content: [{ type: 'thinking', thinkingSignature: JSON.stringify(item) }] })!
  expect(summary.text).toBe(Array(130).fill(paragraph).join('\n\n'))
  expect(summary.partial).toBe(false)
  expect(responsesDisplaySummary({ role: 'assistant', provider: 'openai', api: 'openai-responses', content: [{ type: 'thinking', thinking: 'private opaque reasoning' }] })).toBeUndefined()
})
it('auth accepted intent survives a synchronously retired display without duplicate service dispatch', async () => {
  let retired = false
  const begin = vi.fn(() => { retired = true; return { completion: Promise.resolve(), read: () => ({ receipt: {}, state: null, challenge: null }), reply() {}, cancel() {} } })
  const controller = createNativeP4AuthController({ assertOwner() { if (retired) throw new Error('display retired') }, readProviders: () => [{ id: 'p', authMethods: [{ type: 'api_key', interactive: true }] }], begin })
  expect(controller.begin('login', 'p', 'api_key')).toEqual({ operationCompleted: true })
  expect(begin).toHaveBeenCalledTimes(1)
  await controller.shutdown()
})
it('auth prepare preserves actual completed work when only publication retires', async () => {
  let retired = false
  const prepare = vi.fn(async () => { retired = true })
  const controller = createNativeP4AuthController({ assertOwner() { if (retired) throw new Error('display retired') }, prepare, readProviders: () => [], begin: () => { throw new Error('unused') } })
  await expect(controller.prepare()).resolves.toEqual({ operationCompleted: true })
  expect(prepare).toHaveBeenCalledTimes(1)
  await controller.shutdown()
})
