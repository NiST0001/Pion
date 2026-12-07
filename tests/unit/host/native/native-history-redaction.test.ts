import { expect, it, vi } from 'vitest'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_FILE_CHANGE } from '../../../../src/shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../../src/shared/desktop-protocol/native-tool-summary'
import { NATIVE_TOOL_IMAGES } from '../../../../src/shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../../src/shared/desktop-protocol/native-user-images'
import { COMPUTER_USE_OBSERVE_TOOL } from '../../../../src/shared/computer-use-agent'
import { resolveHistoryTools } from '../../../../src/host/native/conversation/history-file-changes'
import { NativeHistoryReader, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodedHistoryPages } from '../../../../src/host/native/conversation/history-transfer'
import { historyToolSummary } from '../../../../src/host/native/conversation/tool-summary'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'

const target = { cwd: '/workspace', sessionPath: '/sdk-owned/session.jsonl', sessionId: 'session', selectionRevision: 1 }
const timestamp = '2026-01-01T00:00:00.000Z'
const row = (id: string, parentId: string | null, message: object) => ({ type: 'message' as const, id, parentId, timestamp, message })
const text = (text: string) => ({ type: 'text', text })
const call = (id: string, name: string, args: object) => ({ type: 'toolCall', id, name, arguments: args })
const result = (toolCallId: string, toolName: string, content: unknown[], details?: object) => ({
  role: 'toolResult', toolCallId, toolName, content, isError: false, details
})
const slot = ({ type, id, parentId, timestamp }: SessionEntry) => ({ type, id, parentId, timestamp })
const check = () => {}

it.each([false, true])('keeps redactions across context and full wire projections (off-branch ComputerUse: %s)', async blocked => {
  const raster = { width: 1, height: 1, rgba: Uint8Array.of(11, 23, 33, 255) }
  const data = Buffer.from(await encodeNativePreviewPng(raster, 0)).toString('base64')
  const png = await encodeNativePreviewPng(raster)
  const image = { type: 'image', data, mimeType: 'image/png' }
  const unlistedImage = { type: 'image', data: 'Ymx1ZQ==', mimeType: 'image/jpeg' }
  const raw = [
    row('older', null, { role: 'user', content: 'outside context' }),
    row('hidden-user', 'older', { role: 'user', redacted: true, content: [unlistedImage, text('MASKED user')] }),
    row('public-user', 'hidden-user', { role: 'user', content: [{ ...unlistedImage, redacted: true }, image, text('shown user')] }),
    row('hidden-assistant', 'public-user', { role: 'assistant', redacted: true, content: [call('c0', 'edit', { path: 'note.txt' })] }),
    row('r0', 'hidden-assistant', result('c0', 'edit', [text('MASKED edit response')], { diff: '+1 MASKED edit diff' })),
    row('assistant', 'r0', { role: 'assistant', content: [
      { ...call('c1', 'write', { path: 'note.txt', content: 'MASKED write args' }), redacted: true },
      { ...call('c2', 'read', { path: 'note.txt' }), redacted: true },
      call('c3', 'edit', { path: 'note.txt' }), call('c4', 'read', { path: 'note.txt' }),
      call('c5', 'read', { path: 'note.txt' }), call('c6', 'read', { path: 'note.txt' }),
      call('c7', 'write', { path: 'visible.txt', content: 'shown write' }), call('c8', 'read', { path: 'note.txt' }),
      { ...call('c8', 'read', { path: 'note.txt' }), redacted: true }, call('c9', 'read', { path: 'note.txt' })
    ] }),
    row('r1', 'assistant', result('c1', 'write', [text('MASKED write response')])),
    row('r2', 'r1', result('c2', 'read', [image])),
    row('r3', 'r2', result('c3', 'edit', [{ ...text('MASKED edit text'), redacted: true }], { diff: '+1 MASKED partial result diff' })),
    row('r4', 'r3', { ...result('c4', 'read', [text('MASKED result envelope')]), redacted: true }),
    row('r5', 'r4', result('c5', 'read', [{ ...text('MASKED companion text'), redacted: true }, image])),
    row('r6', 'r5', result('c6', 'read', [text('shown preview')])),
    row('r7', 'r6', result('c7', 'write', [text('written')])),
    row('r8', 'r7', result('c8', 'read', [text('MASKED ambiguous result')])),
    row('r9', 'r8', result('c9', 'read', [image]))
  ]
  const branch = raw as SessionEntry[]
  const offBranch = row('other-branch', 'older', { role: 'assistant', redacted: true,
    content: [{ ...call('observe', COMPUTER_USE_OBSERVE_TOOL, {}), redacted: true }] }) as SessionEntry
  const header = { type: 'session' as const, id: target.sessionId, cwd: target.cwd, version: 3, timestamp }
  const snapshot: NativeHistorySourceSnapshot = { sessionId: target.sessionId, entries: [header, ...branch, ...(blocked ? [offBranch] : [])],
    branch, contextEntries: branch.slice(1), leafId: branch.at(-1)!.id, sourceRevision: 'redaction-fixture' }
  const bytesBefore = JSON.stringify(snapshot)
  const reader = new NativeHistoryReader('/unused-injected-sdk-root', async () => snapshot)
  const jpeg = vi.fn(async (bytes: Uint8Array) => {
    expect(Buffer.from(bytes).toString('base64')).toBe(data)
    return png
  })
  const selected = { assertSelected: check, jpeg }
  const request = { target, before: null, sourceRevision: null, limit: null } as const
  const wire = (page: NativeHistoryPageResponse): NativeHistoryPageResponse => {
    const encoded = encodedHistoryPages.get(page)!
    return JSON.parse(encoded.withImages ?? encoded.plain)
  }
  try {
    const first = await reader.page({ ...request, context: true,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }, check, selected)
    if (!('page' in first) || !first.transfer) throw new Error('Missing context')
    expect(first).toMatchObject({ context: true, transfer: { next: 0, done: false } })
    const full = await reader.page({ ...request, sourceRevision: first.sourceRevision,
      transfer: { snapshotId: first.transfer.snapshotId, offset: first.transfer.next, baseRevision: first.transfer.baseRevision } }, check, selected)
    if (!('page' in full)) throw new Error('Missing full branch')
    expect(full.transfer).toMatchObject({ snapshotId: first.transfer.snapshotId, done: true })
    for (const [page, expected] of [[first, branch.slice(1)], [full, branch]] as const) {
      const projected = wire(page).page
      expect([projected.start, projected.end, projected.total]).toEqual([0, expected.length, expected.length])
      expect(projected.entries.map(({ type, id, parentId, timestamp }) => ({ type, id, parentId, timestamp }))).toEqual(expected.map(slot))
      const find = (id: string) => projected.entries.find(entry => entry.id === id)!
      for (const id of ['hidden-user', 'hidden-assistant', 'r4']) expect(find(id)).not.toHaveProperty('message')
      for (const id of ['r0', 'r1', 'r2', 'r3', 'r5', 'r8']) {
        const entry = find(id)
        if (page === first) expect(entry).not.toHaveProperty('message')
        for (const key of [NATIVE_TOOL_IMAGES, NATIVE_TOOL_SUMMARY, NATIVE_TOOL_OUTPUT, NATIVE_FILE_CHANGE]) {
          expect(entry).not.toHaveProperty(`message.${key}`)
        }
      }
      expect(find('public-user').message?.content).toEqual([text('shown user')])
      expect(find('r6').message).toHaveProperty(NATIVE_TOOL_OUTPUT, { version: 1, omitted: false, text: 'shown preview' })
      expect(JSON.stringify(projected)).not.toMatch(/MASKED|Ymx1ZQ==/)
      if (page === full) {
        expect(find('r7').message).toHaveProperty(NATIVE_FILE_CHANGE, expect.objectContaining({ diff: '+1 shown write' }))
        if (!blocked) {
          const thumbnail = { mimeType: 'image/png', width: 1, height: 1, data: Buffer.from(png).toString('base64') }
          expect(find('public-user').message).toHaveProperty(NATIVE_USER_IMAGES, { version: 1, omitted: 0, items: [{ partIndex: 1, thumbnail }] })
          expect(find('r9').message).toHaveProperty(NATIVE_TOOL_IMAGES, { version: 1, kind: 'inline', assistantEntryId: 'assistant', omitted: 0,
            items: [{ partIndex: 0, thumbnail }] })
        } else {
          expect(find('public-user').message).not.toHaveProperty(NATIVE_USER_IMAGES)
          expect(find('r9').message).not.toHaveProperty(NATIVE_TOOL_IMAGES)
        }
      }
    }
    expect(jpeg).toHaveBeenCalledTimes(blocked ? 0 : 2)
    expect(JSON.stringify(snapshot)).toBe(bytesBefore)
  } finally { await reader.shutdown() }
})

it('keeps hidden identities in the ambiguity check even outside the result window', () => {
  const hidden = row('hidden', null, { role: 'assistant', redacted: true, content: [call('dup-call', 'read', {})] })
  const assistant = row('assistant', hidden.id, { role: 'assistant', content: ['dup-call', 'dup-result', 'unique'].map(id => call(id, 'read', {})) })
  const hiddenResult = row('hidden-result', assistant.id, { ...result('dup-result', 'read', [text('hidden')]), redacted: true })
  const branch = [hidden, assistant, hiddenResult, row('r1', hiddenResult.id, result('dup-call', 'read', [text('ambiguous')])),
    row('r2', 'r1', result('dup-result', 'read', [text('ambiguous')])), row('r3', 'r2', result('unique', 'read', [text('valid')]))] as SessionEntry[]
  expect([...resolveHistoryTools(branch, branch.slice(3)).keys()]).toEqual(['r3'])
})

it('skips redacted output text before deriving a summary or preview', () => {
  const part = Object.defineProperty(text('MASKED output'), 'redacted', { value: true, enumerable: false })
  const link = { name: 'read', call: call('read', 'read', { path: 'note.txt' }), result: result('read', 'read', [part]) }
  expect(historyToolSummary(link, target.cwd)).toEqual({ toolName: 'read', text: '输出已省略', output: undefined })
  expect(historyToolSummary({ ...link, result: { ...link.result, redacted: true } }, target.cwd)).toBeUndefined()
})
