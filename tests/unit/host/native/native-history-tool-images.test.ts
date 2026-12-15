import { expect, it, vi } from 'vitest'
import { NATIVE_ATTACHMENT_IMAGE_TYPES } from '../../../../src/shared/desktop-protocol/native-attachments'
import { NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES } from '../../../../src/shared/desktop-protocol/native-attachment-preview'
import { NATIVE_USER_IMAGES } from '../../../../src/shared/desktop-protocol/native-user-images'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_TOOL_IMAGES } from '../../../../src/shared/desktop-protocol/native-tool-images'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { resolveHistoryTools } from '../../../../src/host/native/conversation/history-file-changes'
import { historyImageField } from '../../../../src/host/native/conversation/history-user-images'
import { encodeHistoryRow, registerEncodedHistoryPage } from '../../../../src/host/native/conversation/history-encoding'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'

it.each(['oneiron_generate_image', 'pion_generate_image'])('keeps %s separate and projects independent pixels only on the exact selected result page, even with its assistant on an earlier page', async generated => {
  const data = Buffer.from(await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(100, 200, 30, 255) })).toString('base64')
  const image = { type: 'image', mimeType: 'image/png', data }
  const timestamp = '2026-01-01T00:00:00.000Z'
  const message = (id: string, parentId: string | null, message: object) => ({ type: 'message', id, parentId, timestamp, message }) as SessionEntry
  const assistant = message('a', null, { role: 'assistant', content: ['read', 'mcp_images', 'codemode', generated, 'screenshot'].map(name =>
    ({ type: 'toolCall', id: name, name, arguments: {} })) })
  const tool = (name: string, parentId: string, content: unknown[], details?: object) => message(name, parentId, {
    role: 'toolResult', toolName: name, toolCallId: name, isError: false, content, details
  })
  const branch = [assistant, tool('read', 'a', [{ type: 'text', text: 'opaque text' }, image]),
    tool('mcp_images', 'read', [image]), tool('codemode', 'mcp_images', [image]),
    tool(generated, 'codemode', [image], { imageGeneration: { version: 2, provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null } }),
    tool('screenshot', generated, [image])]
  const window = branch.slice(1)
  const response: NativeHistoryPageResponse = {
    target: { cwd: '/project', sessionId: 'session', sessionPath: '/sessions/session.jsonl', selectionRevision: 1 }, sourceRevision: 'nh1:fixture',
    page: { entries: window.map(({ id, parentId }) => ({ type: 'message', id, parentId, timestamp,
      message: { role: 'toolResult', content: [], isError: false, toolCallId: id } })), toolResults: [],
    start: 1, end: branch.length, total: branch.length, leafId: branch.at(-1)!.id, mode: 'build' }
  }
  let selected = true
  const links = resolveHistoryTools(branch, window)
  const check = () => { if (!selected) throw new Error('Retired') }
  const rows = response.page.entries.map(slot => encodeHistoryRow(slot))
  for (const [i, entry] of window.entries()) {
    rows[i].imageField = await historyImageField(entry, rows[i].row, undefined, links.get(entry.id), new Set(), check)
  }
  registerEncodedHistoryPage(response, rows, check)
  const envelope = { kind: 'response', id: 1, ok: true, value: response }
  const project = (value: unknown = envelope) => JSON.parse(JSON.stringify(nativeDisplayPayload(value, 'session.history.page')))
  const projected = project()
  for (const [position, partIndex] of [1, 0, 0].entries()) {
    expect(projected.value.page.entries[position].message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1,
      kind: 'inline', assistantEntryId: 'a', omitted: 0, items: [{ partIndex,
        thumbnail: { mimeType: 'image/png', width: 1, height: 1, data: expect.any(String) } }] })
  }
  expect(projected.value.page.entries[3].message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1, assistantEntryId: 'a', kind: 'generated-unavailable' })
  expect(projected.value.page.entries[4].message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1,
    kind: 'inline', assistantEntryId: 'a', omitted: 0, items: [{ partIndex: 0,
      thumbnail: { mimeType: 'image/png', width: 1, height: 1, data: expect.any(String) } }] })
  expect(JSON.stringify(projected)).not.toContain(data)
  expect(JSON.stringify(projected)).not.toContain('opaque text')
  expect(JSON.stringify(project(projected))).not.toContain(NATIVE_TOOL_IMAGES) // serialized lookalike
  selected = false
  expect(JSON.stringify(project())).not.toContain(NATIVE_TOOL_IMAGES)
})

it.each([...new Set(Object.values(NATIVE_ATTACHMENT_IMAGE_TYPES))].flatMap(mimeType =>
  (['user', 'toolResult'] as const).map(role => ({ mimeType, role }))))(
  'keeps $role $mimeType slots and derives supported pixels through the shared helper', async ({ mimeType, role }) => {
    const original = Buffer.from('original private bytes including metadata')
    const data = original.toString('base64')
    const image = { type: 'image', mimeType, data }
    const timestamp = '2026-01-01T00:00:00.000Z'
    const assistant = { type: 'message', id: 'a', parentId: null, timestamp, message: { role: 'assistant',
      content: [{ type: 'toolCall', id: 'read', name: 'read', arguments: {} }] } } as SessionEntry
    const entry = { type: 'message', id: 'image', parentId: 'a', timestamp, message: { role, content: [image],
      ...(role === 'toolResult' ? { toolName: 'read', toolCallId: 'read', isError: false } : {}) } } as SessionEntry
    const branch = [assistant, entry]
    const response: NativeHistoryPageResponse = {
      target: { cwd: '/project', sessionId: 'session', sessionPath: '/sessions/session.jsonl', selectionRevision: 1 },
      sourceRevision: 'nh1:fixture', page: { entries: [{ type: 'message', id: 'image', parentId: 'a', timestamp,
        message: role === 'user' ? { role, content: [] } : { role, content: [], toolCallId: 'read', isError: false } }],
        toolResults: [], start: 1, end: 2, total: 2, leafId: 'image', mode: 'build' }
    }
    const png = await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(1, 2, 3, 255) })
    const helper = vi.fn(async (bytes: Uint8Array, check: () => void) => {
      check()
      expect(Buffer.from(bytes)).toEqual(original)
      return png
    })
    const row = encodeHistoryRow(response.page.entries[0])
    const link = resolveHistoryTools(branch, [entry]).get(entry.id)
    row.imageField = await historyImageField(entry, row.row, undefined, link, new Set(), () => {}, helper)
    registerEncodedHistoryPage(response, [row], () => {})
    const projected = JSON.parse(JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: response }, 'session.history.page')))
    const receipt = projected.value.page.entries[0].message[role === 'user' ? NATIVE_USER_IMAGES : NATIVE_TOOL_IMAGES]
    const supported = (NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES as readonly string[]).includes(mimeType)
    expect(receipt.items).toEqual([{ partIndex: 0, thumbnail: supported
      ? { mimeType: 'image/png', width: 1, height: 1, data: Buffer.from(png).toString('base64') } : null }])
    expect(helper).toHaveBeenCalledTimes(supported ? 1 : 0)
    expect(JSON.stringify(projected)).not.toContain(data)
  }
)
