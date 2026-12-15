import { beforeEach, describe, expect, it, vi } from 'vitest'

const io = vi.hoisted(() => ({ raw: '{}', writes: [] as unknown[], retired: false }))
vi.mock('node:fs/promises', () => ({ readFile: vi.fn(async () => io.raw) }))
vi.mock('../../../../src/main/atomic-json-file', async importOriginal => ({
  ...await importOriginal<typeof import('../../../../src/main/atomic-json-file')>(),
  writeAtomicJson: vi.fn(async (_path: string, value: unknown, current: () => void) => {
    current(); io.writes.push(value); io.raw = JSON.stringify(value); io.retired = true
  })
}))

import { QuestionSettingsStore } from '../../../../src/main/question-settings'
import { SubagentSettingsStore } from '../../../../src/main/subagent-settings'
import { ProviderVisibilityStore } from '../../../../src/main/provider-visibility'
import { RunStore, EMPTY_TOKEN_USAGE } from '../../../../src/main/run-store'
import type { RunOperation } from '../../../../src/shared/operations'
import { collectToolImages } from '../../../../src/shared/tool-images'
import { recordPermissionIntent, takePermissionIntent } from '../../../../src/host/policy-client'
import { DEFAULT_SUBAGENT_SETTINGS, validateSubagentSettings } from '../../../../src/shared/subagents'
import { parseDesktopJson } from '../../../../src/shared/desktop-protocol/handshake'
import { parseNativeBusinessRequest } from '../../../../src/shared/desktop-protocol/native-business'
import { parseNativeP4ModelsArgs } from '../../../../src/shared/desktop-protocol/native-p4-models'
import { parseNativePluginInput } from '../../../../src/shared/desktop-protocol/native-p5-plugins'
import { parseNativeTerminalInput } from '../../../../src/shared/desktop-protocol/native-p6-terminal'
import { parseNativeP4CapabilityArgs } from '../../../../src/shared/desktop-protocol/native-p4-capabilities'
import { parseNativeConversationParams } from '../../../../src/shared/desktop-protocol/native-conversation'
import { parseNativeTextParams } from '../../../../src/shared/desktop-protocol/native-text-transport'
import { parseNativeDraftParams } from '../../../../src/shared/desktop-protocol/native-drafts'
import { parseNativeMcpStatus } from '../../../../src/shared/mcp'
import { GENERATED_IMAGE_CHUNK_BYTES, parseNativeTaskRuntimeSnapshot } from '../../../../src/shared/desktop-protocol/policy-runtime'

const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const current = () => { if (io.retired) throw new Error('retired') }
beforeEach(() => { io.raw = '{}'; io.writes = []; io.retired = false })

describe('shared protocol uses actual frames and full logical values', () => {
  it('accepts legacy-small hints within G1 and rejects an oversized UTF-8 frame', () => {
    expect(parseDesktopJson(JSON.stringify({ text: 'x'.repeat(90_000) }), 16_384).ok).toBe(true)
    expect(parseDesktopJson(JSON.stringify({ text: '界'.repeat(400_000) })).ok).toBe(false)
  })
  it('keeps nested arguments and more than 4096 nodes in the same frame', () => {
    const args = { rows: Array.from({ length: 5000 }, (_, i) => ({ name: `row-${i}` })) }
    expect(parseNativeBusinessRequest(JSON.stringify({ domain: 'models', operation: 'snapshot', target: null, intentRevision: 1, args })).args).toEqual(args)
  })
  it('retains model identity, provider lists, and explicit large page requests', () => {
    const id = 'm'.repeat(600)
    expect(parseNativeP4ModelsArgs('setModel', { backendId: 'b', provider: 'p', id, transport: 'api' }).id).toBe(id)
    expect(parseNativePluginInput('installed', { offset: 0, limit: 500 }).limit).toBe(500)
    expect(parseNativeTerminalInput('write', { terminalId: 't', data: 'x'.repeat(90_000) }).data.length).toBe(90_000)
  })
  it('preserves positive user configuration and the real timer range', () => {
    const settings = { ...DEFAULT_SUBAGENT_SETTINGS, maxParallel: 301, maxTurns: 5001, maxResultChars: 400_000, timeoutMinutes: 1000 }
    expect(validateSubagentSettings(settings)).toEqual(settings)
    expect(parseNativeP4CapabilityArgs('question.set', { timeoutMinutes: 1000 })).toEqual({ timeoutMinutes: 1000 })
    expect(() => validateSubagentSettings({ ...settings, timeoutMinutes: 40_000 })).toThrow()
  })
  it('keeps all tool image positions beyond the retired four-image cap', () => {
    const data = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j6VQAAAAASUVORK5CYII='
    const content = [{ type: 'text', text: 'before' }, ...Array.from({ length: 8 }, () => ({ type: 'image', mimeType: 'image/png', data }))]
    expect(collectToolImages(content).images.map(image => image.partIndex)).toEqual([1, 2, 3, 4, 5, 6, 7, 8])
  })
  it('lists every run by default and uses an explicit limit only as a filter', () => {
    const store = new RunStore('/fixture/runs.json')
    const fixture = store as unknown as { loaded: boolean; scheduleWrite(): void }
    fixture.loaded = true
    fixture.scheduleWrite = vi.fn()
    for (let i = 0; i < 300; i++) store.create({ id: String(i), cwd: '/fixture', kind: 'prompt', state: 'completed', createdAt: i, revision: 1, prompt: { message: '', images: [] }, promptPreview: '', usage: { ...EMPTY_TOKEN_USAGE }, tools: [], compactions: [] } as RunOperation)
    expect(store.list()).toHaveLength(300)
    expect(store.list({ limit: 200 })).toHaveLength(200)
    expect(store.list({ limit: 400 })).toHaveLength(300)
  })
  it('keeps the original permission input association after removing display clipping', () => {
    const previous = process.env.PION_POLICY_OWNER_REQUIRED
    process.env.PION_POLICY_OWNER_REQUIRED = '1'
    try {
      const input = { command: 'echo fixture' }
      const request = { toolName: 'codemode', category: 'shell', policyCategories: ['shell'], summary: 's'.repeat(1000), detail: 'd'.repeat(20_000), risks: [] } as const
      recordPermissionIntent({ toolCallId: 'call', toolName: 'codemode', input }, { cwd: '/fixture' }, { ...request, policyCategories: ['shell'], risks: [] })
      expect(() => takePermissionIntent('call', 'codemode', { ...input }, '/fixture')).toThrow()
      const permission = takePermissionIntent('call', 'codemode', input, '/fixture')
      expect(permission).toMatchObject({ summary: request.summary, detail: request.detail, canRemember: false })
      expect(() => takePermissionIntent('call', 'codemode', input, '/fixture')).toThrow()
    } finally {
      if (previous === undefined) delete process.env.PION_POLICY_OWNER_REQUIRED
      else process.env.PION_POLICY_OWNER_REQUIRED = previous
    }
  })
  it('accepts full text reconstructed by the owned upload transfer', () => {
    const text = '界'.repeat(400_000)
    expect(parseNativeConversationParams('conversation.send', JSON.stringify({ target, message: text, kind: 'send', mode: 'build' })).message).toBe(text)
    const key = { cwd: '/project', sessionPath: null, sessionId: null, localDraftId: '12345678-1234-4234-8234-123456789abc' }
    expect(parseNativeDraftParams('drafts.save', JSON.stringify({ key, expectedRevision: 0, text, attachmentIds: [], referenceIds: [] })).text).toBe(text)
    const chunk = 'x'.repeat(90_000)
    expect(parseNativeTextParams('session.text.append', JSON.stringify({ target, id: 'text-12345678-1234-4234-8234-123456789abc', sequence: 0, text: chunk })).text).toBe(chunk)
  })
  it('retains all MCP servers and complete runtime task rows', () => {
    const text = Array.from({ length: 300 }, (_, i) => `server${i}: connected, 2000000 tools (direct)`).join('\n')
    expect(parseNativeMcpStatus(text).servers).toHaveLength(300)
    const tasks = Array.from({ length: 3000 }, (_, id) => ({ id, title: `task-${id}`, status: 'pending' }))
    expect(parseNativeTaskRuntimeSnapshot({ runtimeId: 'r', revision: 1, cwd: '/p', sessionPath: '/p/s', sessionId: 's', leafId: null, tasks }).tasks).toHaveLength(3000)
    expect(Buffer.byteLength(JSON.stringify({ kind: 'request', id: Number.MAX_SAFE_INTEGER, method: 'generatedImage.chunk', params: { transferId: Number.MAX_SAFE_INTEGER, sequence: Number.MAX_SAFE_INTEGER, data: Buffer.alloc(GENERATED_IMAGE_CHUNK_BYTES).toString('base64') } }))).toBeLessThanOrEqual(1024 * 1024)
  })
})

describe('settings mock IO preserves published success and unknown fields', () => {
  it('reads full Question JSON, retries repaired sources, and preserves unknown fields', async () => {
    const store = new QuestionSettingsStore(() => '/fixture/questions.json')
    io.raw = '{broken'
    await expect(store.get()).rejects.toThrow()
    io.raw = JSON.stringify({ timeoutMinutes: 1000, future: 'x'.repeat(20_000) })
    expect((await store.get()).timeoutMinutes).toBe(1000)
    await expect(store.set({ timeoutMinutes: null }, current)).resolves.toMatchObject({ timeoutMinutes: null, future: 'x'.repeat(20_000) })
    await store.shutdown()
  })
  it('preserves subagent source fields and a successful publication after retirement', async () => {
    io.raw = JSON.stringify({ ...DEFAULT_SUBAGENT_SETTINGS, future: { enabled: true } })
    const store = new SubagentSettingsStore(() => '/fixture/subagents.json')
    await expect(store.set({ ...DEFAULT_SUBAGENT_SETTINGS, maxParallel: 300 }, current)).resolves.toMatchObject({ maxParallel: 300, future: { enabled: true } })
    await store.shutdown()
  })
  it('supports explicit visibility reread, full arrays, and successful publication', async () => {
    io.raw = JSON.stringify({ version: 1, disabledProviderIds: Array.from({ length: 500 }, (_, i) => `provider${i}`), future: 42 })
    const store = new ProviderVisibilityStore('/fixture/providers.json')
    await store.load()
    expect(store.disabledProviderIds).toHaveLength(500)
    await expect(store.setEnabled('another', false, current)).resolves.toBeUndefined()
    expect(io.writes[0]).toMatchObject({ future: 42 })
    io.raw = JSON.stringify({ version: 1, disabledProviderIds: ['replacement'], future: 43 })
    await store.load()
    expect(store.disabledProviderIds).toEqual(['replacement'])
    await store.shutdown()
  })
})
