import { expect, it } from 'vitest'
import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_TOOL_IMAGES } from '../../../../src/shared/desktop-protocol/native-tool-images'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { resolveHistoryTools } from '../../../../src/host/native/conversation/history-file-changes'
import { attachHistoryUserImages } from '../../../../src/host/native/conversation/history-user-images'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'

it('projects independent pixels only on the exact selected result page, even with its assistant on an earlier page', async () => {
  const data = Buffer.from(await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(100, 200, 30, 255) })).toString('base64')
  const image = { type: 'image', mimeType: 'image/png', data }
  const timestamp = '2026-01-01T00:00:00.000Z'
  const message = (id: string, parentId: string | null, message: object) => ({ type: 'message', id, parentId, timestamp, message }) as SessionEntry
  const assistant = message('a', null, { role: 'assistant', content: ['read', 'mcp_images', 'codemode', 'pion_generate_image', 'screenshot'].map(name =>
    ({ type: 'toolCall', id: name, name, arguments: {} })) })
  const tool = (name: string, parentId: string, content: unknown[], details?: object) => message(name, parentId, {
    role: 'toolResult', toolName: name, toolCallId: name, isError: false, content, details
  })
  const branch = [assistant, tool('read', 'a', [{ type: 'text', text: 'opaque text' }, image]),
    tool('mcp_images', 'read', [image]), tool('codemode', 'mcp_images', [image]),
    tool('pion_generate_image', 'codemode', [image], { imageGeneration: { version: 2, provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null } }),
    tool('screenshot', 'pion_generate_image', [image])]
  const window = branch.slice(1)
  const source = [{ type: 'session' }, ...branch] as FileEntry[]
  const response: NativeHistoryPageResponse = {
    target: { cwd: '/project', sessionId: 'session', sessionPath: '/sessions/session.jsonl', selectionRevision: 1 }, sourceRevision: 'nh1:fixture',
    page: { entries: window.map(({ id, parentId }) => ({ type: 'message', id, parentId, timestamp,
      message: { role: 'toolResult', content: [], isError: false, toolCallId: id } })), toolResults: [],
    start: 1, end: branch.length, total: branch.length, leafId: branch.at(-1)!.id, mode: 'build' }
  }
  let selected = true
  const links = resolveHistoryTools(branch, window)
  await attachHistoryUserImages(response, source, branch, window, new Map(), () => {
    if (!selected) throw new Error('Retired')
  }, undefined, links)
  const envelope = { kind: 'response', id: 1, ok: true, value: response }
  const project = (value: unknown = envelope) => JSON.parse(JSON.stringify(nativeDisplayPayload(value, 'session.history.page')))
  const projected = project()
  for (const [position, partIndex] of [1, 0, 0].entries()) {
    expect(projected.value.page.entries[position].message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1,
      kind: 'inline', assistantEntryId: 'a', omitted: 0, items: [{ partIndex,
        thumbnail: { mimeType: 'image/png', width: 1, height: 1, data: expect.any(String) } }] })
  }
  expect(projected.value.page.entries[3].message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1, assistantEntryId: 'a', kind: 'generated-unavailable' })
  expect(projected.value.page.entries[4].message).not.toHaveProperty(NATIVE_TOOL_IMAGES)
  expect(JSON.stringify(projected)).not.toContain(data)
  expect(JSON.stringify(projected)).not.toContain('opaque text')
  expect(JSON.stringify(project(projected))).not.toContain(NATIVE_TOOL_IMAGES) // serialized lookalike
  selected = false
  expect(JSON.stringify(project())).not.toContain(NATIVE_TOOL_IMAGES)
})
