import { constants, existsSync, linkSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  readMessageRevertTarget, readNativeMessageRevert, revertSessionMessage, type MessageRevertTarget
} from '../../../src/main/agent/message-revert'
import type { ImageContent } from '../../../src/shared/types'

vi.mock('node:fs', async importOriginal => {
  const actual = await importOriginal<typeof import('node:fs')>()
  return { ...actual, openSync: vi.fn(actual.openSync) }
})

const roots: string[] = []
const images: ImageContent[] = [
  { type: 'image', data: 'aW1hZ2U=', mimeType: 'image/png' },
  { type: 'image', data: 'c2Vjb25k', mimeType: 'image/webp' }
]

function createSession(metadata = false) {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), 'pion-message-revert-')))
  roots.push(root)
  const project = join(root, 'project')
  mkdirSync(project)
  const manager = SessionManager.create(project, join(root, 'sessions'))
  if (metadata) {
    manager.appendModelChange('anthropic', 'fixture-model')
    manager.appendThinkingLevelChange('high')
    manager.appendCustomEntry('pion-mode', { mode: 'plan' })
    manager.appendSessionInfo('Keep this name')
  }
  return { manager, project }
}

function user(manager: SessionManager, content: string | ({ type: 'text'; text: string } | ImageContent)[] = 'selected') {
  return manager.appendMessage({ role: 'user', content, timestamp: 1 })
}

// SDK 1.0 persists from the first user/assistant; retain assistant fixtures for complete turns.
function assistant(manager: SessionManager) {
  return manager.appendMessage({
    role: 'assistant', content: [{ type: 'text', text: 'reply' }], timestamp: 2,
    api: 'anthropic-messages', provider: 'anthropic', model: 'fixture-model', stopReason: 'stop',
    usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } }
  })
}

function targetFor(manager: SessionManager, entryId: string): MessageRevertTarget {
  return { sessionPath: manager.getSessionFile()!, sessionId: manager.getSessionId(), entryId, expectedLeafId: manager.getLeafId() }
}

function expectRejectedUnchanged(target: MessageRevertTarget) {
  const before = readFileSync(target.sessionPath)
  for (const operation of [readMessageRevertTarget, revertSessionMessage]) {
    expect(() => operation(target)).toThrow()
    expect(readFileSync(target.sessionPath)).toEqual(before)
  }
}

function damageEntries(source: string, mutate: (entries: Record<string, unknown>[]) => void): string {
  const entries = source.trimEnd().split('\n').map((line) => JSON.parse(line) as Record<string, unknown>)
  mutate(entries)
  return entries.map((entry) => JSON.stringify(entry)).join('\n') + '\n'
}

describe('SDK-only message revert', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
  })

  it('prepares without mutation, restores exact text/images, and durably preserves the old branch in the same file', () => {
    const { manager, project } = createSession()
    const first = user(manager, 'earlier')
    const reply = assistant(manager)
    const parentId = manager.appendThinkingLevelChange('high')
    const prefix = '  请修改 @src/a.ts\r\n<file path="src/a.ts">\n原文\n</file>\n'
    const suffix = '\n尾部\t  '
    const selected = user(manager, [{ type: 'text', text: prefix }, images[0], { type: 'text', text: suffix }, images[1]])
    assistant(manager)
    user(manager, 'subsequent prompt')
    assistant(manager)
    const target = targetFor(manager, selected)
    const oldEntries = manager.getEntries()
    const before = readFileSync(target.sessionPath, 'utf8')
    const projectFile = join(project, 'keep.txt')
    writeFileSync(projectFile, 'changes made after the selected prompt')

    const preview = readMessageRevertTarget(target)
    expect(preview).toEqual({ sessionPath: target.sessionPath, sessionId: target.sessionId,
      entryId: selected, previousLeafId: target.expectedLeafId, text: prefix + suffix, images })
    expect(preview).not.toHaveProperty('leafId')
    expect(readFileSync(target.sessionPath, 'utf8')).toBe(before)
    preview.images[0].data = 'mutated preview must not be reused'

    const result = revertSessionMessage(target)
    expect(result).toMatchObject({ text: prefix + suffix, images, sessionPath: target.sessionPath, sessionId: target.sessionId })
    const appended = readFileSync(target.sessionPath, 'utf8')
    expect(appended.startsWith(before)).toBe(true)
    expect(appended.slice(before.length).trim().split('\n')).toHaveLength(1)
    const reopened = SessionManager.open(target.sessionPath)
    expect(reopened.getSessionId()).toBe(target.sessionId)
    expect(reopened.getLeafId()).toBe(result.leafId)
    expect(reopened.getEntries().slice(0, -1)).toEqual(oldEntries)
    expect(reopened.getBranch(target.expectedLeafId!)).toEqual(oldEntries)
    expect(reopened.getBranch().map((entry) => entry.id)).toEqual([first, reply, parentId, result.leafId])
    expect(reopened.getEntry(result.leafId)).toMatchObject({ type: 'custom', customType: 'pion-message-revert', parentId,
      data: { version: 1, entryId: selected, previousLeafId: target.expectedLeafId } })
    expect(reopened.buildSessionContext().messages.map((message) => message.role)).toEqual(['user', 'assistant'])
    expect(readFileSync(projectFile, 'utf8')).toBe('changes made after the selected prompt')

    const replacement = user(reopened, 'edited prompt')
    assistant(reopened)
    const resumed = SessionManager.open(target.sessionPath)
    expect(resumed.getBranch().map((entry) => entry.id)).toContain(replacement)
    expect(resumed.getBranch().map((entry) => entry.id)).not.toContain(selected)
    expect(resumed.getEntry(selected)).toEqual(manager.getEntry(selected))
  })

  it.each([false, true])('reverts the first user message with preceding metadata=%s', (metadata) => {
    const { manager } = createSession(metadata)
    const parentId = manager.getLeafId()
    const selected = user(manager, ' \n原始首条消息\n ')
    assistant(manager)
    const target = targetFor(manager, selected)
    const result = revertSessionMessage(target)
    const reopened = SessionManager.open(target.sessionPath)
    expect(result.text).toBe(' \n原始首条消息\n ')
    expect(result.images).toEqual([])
    expect(reopened.getLeafId()).toBe(result.leafId)
    expect(reopened.getEntry(result.leafId)?.parentId).toBe(parentId)
    expect(reopened.getEntry(selected)).toBeDefined()
    expect(reopened.buildSessionContext().messages).toEqual([])
    if (metadata) {
      expect(reopened.buildSessionContext()).toMatchObject({ thinkingLevel: 'high', model: { provider: 'anthropic', modelId: 'fixture-model' } })
      expect(reopened.getSessionName()).toBe('Keep this name')
      expect(reopened.getBranch().some((entry) => entry.type === 'custom' && entry.customType === 'pion-mode')).toBe(true)
    } else {
      expect(reopened.getBranch().map((entry) => entry.id)).toEqual([result.leafId])
      expect(reopened.getTree()).toHaveLength(2)
    }
  })

  it('joins leading native text blocks, retains the source prefix and commits just one marker', () => {
    const { manager, project: cwd } = createSession()
    const id = user(manager, [{ type: 'text', text: 'first\n' }, { type: 'text', text: '🙂' }, ...images])
    assistant(manager)
    const target = { ...targetFor(manager, id), cwd }
    const before = readFileSync(target.sessionPath)
    const prepared = readNativeMessageRevert(target, JSON.parse(before.toString().split('\n')[1]))
    expect(prepared).toMatchObject({ text: 'first\n🙂', images })
    const result = revertSessionMessage(target, { cwd, prepared, beforeAppend() {} })
    const after = readFileSync(target.sessionPath)
    expect(after.subarray(0, before.length)).toEqual(before)
    expect(JSON.parse(after.subarray(before.length).toString())).toMatchObject({ id: result.leafId, parentId: null })
  })

  it('uses read-only Windows previews and a writable existing FD to flush the exact new marker', () => {
    const { manager, project: cwd } = createSession()
    const selected = user(manager)
    assistant(manager)
    const target = { ...targetFor(manager, selected), cwd }
    const before = readFileSync(target.sessionPath)
    const live = JSON.parse(before.toString().split('\n')[1])
    vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
    const prepared = readNativeMessageRevert(target, live)
    const result = revertSessionMessage(target, { cwd, prepared, beforeAppend() {} })
    expect(vi.mocked(openSync).mock.calls.filter(([path]) => path === target.sessionPath).map(([, flags]) => flags))
      .toEqual([constants.O_RDONLY, constants.O_RDONLY, constants.O_RDWR])
    const after = readFileSync(target.sessionPath)
    expect(after.subarray(0, before.length)).toEqual(before)
    expect(JSON.parse(after.subarray(before.length).toString())).toMatchObject({ id: result.leafId, parentId: null })
    linkSync(target.sessionPath, `${target.sessionPath}.linked`)
    expect(() => readNativeMessageRevert({ ...target, expectedLeafId: result.leafId }, live)).toThrow('Rewind source identity changed')
  })

  it('keeps native rewind tied to exact preview bytes, even for changes outside the selected message', () => {
    const { manager, project: cwd } = createSession()
    const id = user(manager)
    assistant(manager)
    const target = { ...targetFor(manager, id), cwd }
    const before = readFileSync(target.sessionPath, 'utf8')
    const prepared = readNativeMessageRevert(target, JSON.parse(before.split('\n')[1]))
    const changed = before.replace('reply', 'other')
    writeFileSync(target.sessionPath, changed)
    expect(() => revertSessionMessage(target, { cwd, prepared, beforeAppend() {} })).toThrow('Prepared rewind source changed')
    expect(readFileSync(target.sessionPath, 'utf8')).toBe(changed)
    writeFileSync(target.sessionPath, before)
    expect(() => revertSessionMessage(target, { cwd, prepared, beforeAppend() {
      writeFileSync(target.sessionPath, changed)
    } })).toThrow('Rewind marker persistence unconfirmed')
  })

  it('keeps text after an image out of native rewind when the composer would reorder it', () => {
    const { manager, project: cwd } = createSession()
    const id = user(manager, [images[0], { type: 'text', text: 'after' }])
    const target = { ...targetFor(manager, id), cwd }
    const live = JSON.parse(readFileSync(target.sessionPath, 'utf8').split('\n')[1])
    expect(() => readNativeMessageRevert(target, live)).toThrow('ordering')
  })

  it('accepts an image-only user at the current leaf', () => {
    const { manager } = createSession()
    user(manager, 'earlier')
    const parentId = assistant(manager)
    const selected = user(manager, images)
    const target = targetFor(manager, selected)
    expect(target.expectedLeafId).toBe(selected)
    const result = revertSessionMessage(target)
    const reopened = SessionManager.open(target.sessionPath)
    expect(result).toMatchObject({ text: '', images, previousLeafId: selected })
    expect(reopened.getEntry(result.leafId)?.parentId).toBe(parentId)
    expect(reopened.getEntry(selected)).toBeDefined()
    expect(reopened.getBranch().some((entry) => entry.id === selected)).toBe(false)
  })

  it.each(['before', 'after'] as const)('follows ancestry %s a compaction boundary, not the compacted projection', (position) => {
    const { manager } = createSession()
    const old = user(manager, 'summarized prompt')
    assistant(manager)
    const kept = user(manager, 'kept prompt')
    assistant(manager)
    const compact = manager.appendCompaction('summary', kept, 100)
    const recent = user(manager, 'recent prompt')
    assistant(manager)
    expect(manager.buildContextEntries().some((entry) => entry.id === old)).toBe(false)
    const selected = position === 'before' ? old : recent
    const result = revertSessionMessage(targetFor(manager, selected))
    const reopened = SessionManager.open(result.sessionPath)
    expect(result.text).toBe(position === 'before' ? 'summarized prompt' : 'recent prompt')
    expect(reopened.getEntry(compact)).toBeDefined()
    expect(reopened.getBranch().some((entry) => entry.id === compact)).toBe(position === 'after')
    expect(reopened.getBranch().some((entry) => entry.id === selected)).toBe(false)
    expect(reopened.buildSessionContext().messages.map((message) => message.role))
      .toEqual(position === 'before' ? [] : ['compactionSummary', 'user', 'assistant'])
  })

  it.each([null, { content: 'model-only replacement' },
    { content: [{ type: 'text' as const, text: 'model-only block' }] },
    { content: [{ type: 'text' as const, text: ' original\n' }, images[0]] }])(
    'preserves raw user content and the old tree across usage/context edits: %j', (replacement) => {
      const { manager } = createSession()
      const system = manager.appendMessage({ role: 'system', content: '', sections: { preamble: 'fixture' },
        toolsAdded: [], timestamp: 0 })
      const selected = user(manager, [{ type: 'text', text: ' original\n' }, images[0]])
      const reply = assistant(manager)
      const tool = manager.appendMessage({ role: 'toolResult', toolCallId: 'call', toolName: 'fixture',
        content: [{ type: 'text', text: 'result' }], isError: false, timestamp: 3 })
      const custom = manager.appendCustomMessageEntry('fixture', 'custom', false)
      const usage = { input: 1, output: 2, cacheRead: 3, cacheWrite: 4, cacheWrite1h: 1, reasoning: 1,
        totalTokens: 10, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } }
      manager.appendUsage('future_category', 'fixture-provider', 'fixture-model', usage, 'note')
      manager.appendContextEdit(reply, { content: [
        { type: 'thinking', thinking: '', thinkingSignature: 'opaque', redacted: true },
        { type: 'toolCall', id: 'fixture-call', name: 'fixture', arguments: {}, namespace: 'fixture' }
      ] })
      manager.appendContextEdit(reply, { content: 'assistant replacement' })
      manager.appendContextEdit(tool, { content: 'tool replacement' })
      manager.appendContextEdit(custom, { content: [images[1]] })
      manager.appendContextEdit(selected, replacement)
      const target = targetFor(manager, selected)
      const before = readFileSync(target.sessionPath, 'utf8')
      const oldBranch = manager.getBranch()
      expect(readMessageRevertTarget(target)).toMatchObject({ text: ' original\n', images: [images[0]] })
      expect(readFileSync(target.sessionPath, 'utf8')).toBe(before)
      const result = revertSessionMessage(target)
      const reopened = SessionManager.open(target.sessionPath)
      expect(result).toMatchObject({ text: ' original\n', images: [images[0]] })
      expect(readFileSync(target.sessionPath, 'utf8').startsWith(before)).toBe(true)
      expect(reopened.getEntries().slice(0, -1)).toEqual(oldBranch)
      expect(reopened.getBranch(target.expectedLeafId!)).toEqual(oldBranch)
      expect(reopened.getBranch().map((entry) => entry.id)).toEqual([system, result.leafId])
      expect(reopened.buildSessionContext().messages.map((message) => message.role)).toEqual(['system'])
      expectRejectedUnchanged({ ...target, entryId: system, expectedLeafId: result.leafId })
    }
  )

  it('accepts retain-none compaction with a system checkpoint and preserves its old tree', () => {
    const { manager } = createSession()
    manager.appendMessage({ role: 'system', content: 'fixture instructions', timestamp: 0 })
    user(manager, 'summarized')
    assistant(manager)
    const compact = manager.appendCompaction('retain none', null, 100)
    expect(manager.getEntry(compact)).toMatchObject({ firstKeptEntryId: compact, systemMessage: { role: 'system' } })
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    const oldBranch = manager.getBranch()
    const result = revertSessionMessage(target)
    const reopened = SessionManager.open(target.sessionPath)
    expect(reopened.getBranch(target.expectedLeafId!)).toEqual(oldBranch)
    expect(reopened.getEntry(result.leafId)?.parentId).toBe(compact)
    expect(reopened.buildSessionContext().messages.map((message) => message.role)).toEqual(['system', 'compactionSummary'])
  })

  it.each([
    ['missing kind', (entry: Record<string, unknown>) => { delete entry.kind }],
    ['invalid kind', (entry: Record<string, unknown>) => { entry.kind = 12 }],
    ['invalid provider', (entry: Record<string, unknown>) => { entry.provider = null }],
    ['invalid model', (entry: Record<string, unknown>) => { entry.model = {} }],
    ['missing usage', (entry: Record<string, unknown>) => { delete entry.usage }],
    ['missing counters', (entry: Record<string, unknown>) => { entry.usage = { cost: {} } }],
    ['negative counter', (entry: Record<string, unknown>) => { (entry.usage as Record<string, unknown>).input = -1 }],
    ['invalid optional counter', (entry: Record<string, unknown>) => { (entry.usage as Record<string, unknown>).reasoning = '1' }],
    ['invalid cost', (entry: Record<string, unknown>) => { (entry.usage as Record<string, unknown>).cost = null }],
    ['invalid note', (entry: Record<string, unknown>) => { entry.note = false }]
  ] as const)('rejects damaged usage: %s', (_name, mutate) => {
    const { manager } = createSession()
    const selected = user(manager)
    assistant(manager)
    manager.appendUsage('cache_warm', 'fixture', 'fixture', { input: 0, output: 0, cacheRead: 1, cacheWrite: 0,
      totalTokens: 1, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } })
    const target = targetFor(manager, selected)
    writeFileSync(target.sessionPath, damageEntries(readFileSync(target.sessionPath, 'utf8'), (entries) => {
      mutate(entries.find((entry) => entry.type === 'usage')!)
    }))
    expectRejectedUnchanged(target)
  })

  it.each([
    'missing target', 'forward target', 'other branch', 'system target', 'custom state target', 'edit target',
    'missing replacement', 'bare string', 'bare array', 'missing content', 'invalid block', 'invalid text', 'extra replacement field'
  ])('rejects damaged context edit: %s', (damage) => {
    const { manager } = createSession()
    const system = manager.appendMessage({ role: 'system', content: 'fixture', timestamp: 0 })
    const selected = user(manager)
    assistant(manager)
    const other = user(manager, 'other branch')
    manager.branch(selected)
    const custom = manager.appendCustomEntry('state', {})
    const previousEdit = manager.appendContextEdit(selected, null)
    const edit = manager.appendContextEdit(selected, { content: 'replacement' })
    const later = user(manager, 'later')
    const target = targetFor(manager, selected)
    writeFileSync(target.sessionPath, damageEntries(readFileSync(target.sessionPath, 'utf8'), (entries) => {
      const entry = entries.find((candidate) => candidate.id === edit)!
      switch (damage) {
        case 'missing target': entry.targetId = 'missing'; break
        case 'forward target': entry.targetId = later; break
        case 'other branch': entry.targetId = other; break
        case 'system target': entry.targetId = system; break
        case 'custom state target': entry.targetId = custom; break
        case 'edit target': entry.targetId = previousEdit; break
        case 'missing replacement': delete entry.replacement; break
        case 'bare string': entry.replacement = 'replacement'; break
        case 'bare array': entry.replacement = []; break
        case 'missing content': entry.replacement = {}; break
        case 'invalid block': entry.replacement = { content: [{ type: 'future' }] }; break
        case 'invalid text': entry.replacement = { content: [{ type: 'text', text: 42 }] }; break
        case 'extra replacement field': entry.replacement = { content: 'valid', role: 'user' }; break
      }
    }))
    expectRejectedUnchanged(target)
  })

  it('accepts a prior SDK fork whose branch summary refers to history in the source file', () => {
    const { manager } = createSession()
    user(manager, 'ancestor')
    const parentId = assistant(manager)
    user(manager, 'abandoned')
    const fromId = assistant(manager)
    const summaryId = manager.branchWithSummary(parentId, 'existing branch context')
    const selected = user(manager)
    assistant(manager)
    manager.createBranchedSession(manager.getLeafId()!)
    expect(manager.getEntry(fromId)).toBeUndefined()
    const result = revertSessionMessage(targetFor(manager, selected))
    const reopened = SessionManager.open(result.sessionPath)
    expect(reopened.getEntry(result.leafId)?.parentId).toBe(summaryId)
    expect(reopened.getEntry(summaryId)).toMatchObject({ type: 'branch_summary', fromId })
    expect(reopened.getEntry(selected)).toBeDefined()
  })

  it('revalidates fresh disk state after a preview and rejects wrong session/leaf identities', () => {
    const { manager } = createSession()
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    readMessageRevertTarget(target)
    expectRejectedUnchanged({ ...target, sessionId: 'other-session' })
    expectRejectedUnchanged({ ...target, expectedLeafId: null })
    // Sequential change between calls, not a competing live writer.
    SessionManager.open(target.sessionPath).appendSessionInfo('changed after preview')
    expectRejectedUnchanged(target)
  })

  it('rejects repeat, old-branch, missing, and non-user targets without appending another marker', () => {
    const { manager } = createSession()
    user(manager, 'ancestor')
    const reply = assistant(manager)
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    const result = revertSessionMessage(target)
    expectRejectedUnchanged(target)
    for (const entryId of [selected, 'missing', reply, result.leafId]) {
      expectRejectedUnchanged({ ...target, entryId, expectedLeafId: result.leafId })
    }
  })

  it('rejects an unpersisted setup-only SDK session without creating its assigned path', () => {
    const { manager } = createSession(true)
    const target = targetFor(manager, manager.getLeafId()!)
    expect(existsSync(target.sessionPath)).toBe(false)
    for (const operation of [readMessageRevertTarget, revertSessionMessage]) expect(() => operation(target)).toThrow()
    expect(existsSync(target.sessionPath)).toBe(false)
  })

  it('reverts a persisted first user message before any assistant has been appended', () => {
    const { manager } = createSession()
    const selected = user(manager, 'first persisted prompt')
    const target = targetFor(manager, selected)
    expect(existsSync(target.sessionPath)).toBe(true)
    const original = readFileSync(target.sessionPath, 'utf8')
    expect(readMessageRevertTarget(target).text).toBe('first persisted prompt')
    expect(readFileSync(target.sessionPath, 'utf8')).toBe(original)
    const result = revertSessionMessage(target)
    const reopened = SessionManager.open(target.sessionPath)
    expect(reopened.getLeafId()).toBe(result.leafId)
    expect(reopened.getEntries().some((entry) => entry.id === selected)).toBe(true)
    expect(reopened.buildSessionContext().messages).toEqual([])
  })

  it.each([
    ['empty', () => ''],
    ['missing final LF', (source: string) => source.trimEnd()],
    ['partial tail', (source: string) => source + '{"type":'],
    ['bad JSON line', (source: string) => source + '{broken}\n'],
    ['invalid UTF-8', (source: string) => Buffer.concat([Buffer.from(source), Buffer.from([0xff, 10])])],
    ['null record', (source: string) => source + 'null\n'],
    ['legacy migration', (source: string) => source.replace('"version":3', '"version":2')],
    ['future version', (source: string) => source.replace('"version":3', '"version":999')],
    ['duplicate header', (source: string) => source + source.split('\n')[0] + '\n'],
    ['duplicate ID', (source: string) => source + source.split('\n')[1] + '\n'],
    ['missing parent', (source: string) => source.replace('"parentId":null', '"parentId":"missing"')],
    ['self-cycle', (source: string) => damageEntries(source, (entries) => { entries[1].parentId = entries[1].id })],
    ['forward parent', (source: string) => damageEntries(source, (entries) => { entries[1].parentId = entries[2].id })],
    ['null message', (source: string) => damageEntries(source, (entries) => { entries[2].message = null })],
    ['unknown entry', (source: string) => damageEntries(source, (entries) => { entries[2].type = 'future_record' })],
    ['missing header', (source: string) => source.slice(source.indexOf('\n') + 1)]
  ] satisfies [string, (source: string) => string | Buffer][])('rejects %s before SDK writes and leaves corrupt bytes unchanged', (_name, damage) => {
    const { manager } = createSession()
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    writeFileSync(target.sessionPath, damage(readFileSync(target.sessionPath, 'utf8')))
    expectRejectedUnchanged(target)
  })

  it.each([
    null,
    [{ type: 'text', text: 12 }],
    [{ type: 'file', path: '/document.pdf' }],
    [{ type: 'audio', data: 'audio' }],
    [{ type: 'image', data: images[0].data }],
    [{ type: 'image', data: 12, mimeType: 'image/png' }],
    [{ type: 'image', data: images[0].data, mimeType: 'application/pdf' }],
    [{ type: 'text', text: 'visible', attachment: 'hidden' }]
  ].map((content) => ({ content })))('refuses unsupported or malformed selected content %# rather than losing attachments', ({ content }) => {
    const { manager } = createSession()
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    readMessageRevertTarget(target)
    const changed = damageEntries(readFileSync(target.sessionPath, 'utf8'), (entries) => {
      (entries[1].message as Record<string, unknown>).content = content
    })
    writeFileSync(target.sessionPath, changed)
    expectRejectedUnchanged(target)
  })

  it('refuses attachment fields outside content instead of restoring only visible text', () => {
    const { manager } = createSession()
    const selected = user(manager)
    assistant(manager)
    const target = targetFor(manager, selected)
    writeFileSync(target.sessionPath, damageEntries(readFileSync(target.sessionPath, 'utf8'), (entries) => {
      (entries[1].message as Record<string, unknown>).attachments = [{ path: 'document.pdf' }]
    }))
    expectRejectedUnchanged(target)
  })
})
