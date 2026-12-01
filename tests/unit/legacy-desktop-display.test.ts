import { expect, it } from 'vitest'
import { COMPUTER_USE_ACT_TOOL, COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_TAINT_ENTRY, stripComputerUseAgentImages } from '../../src/shared/legacy-desktop-history'

it('omits private legacy bodies and metadata from live and paged root results without mutating history', () => {
  const result = { role: 'toolResult', toolName: COMPUTER_USE_OBSERVE_TOOL, toolCallId: 'observe', timestamp: 1, isError: false,
    content: [{ type: 'image', mimeType: 'image/png', data: 'synthetic-image' }], details: { frameId: 'private-frame' },
    __pionComputerUseSource: { runtimeNonce: 'private-nonce' } }
  const entry = { type: 'message', id: 'entry', parentId: 'parent', timestamp: '2025-01-01', message: result }
  const taint = { type: 'custom', id: 'marker', customType: COMPUTER_USE_TAINT_ENTRY, data: { runtimeId: 'private-runtime' } }
  const ordinary = { role: 'user', content: result.content }
  const events = [
    { type: 'tool_execution_update', toolName: COMPUTER_USE_ACT_TOOL, partialResult: result, __pionComputerUseSource: 'private-nonce' },
    { type: 'tool_execution_end', toolName: COMPUTER_USE_OBSERVE_TOOL, result },
    { type: 'message_end', message: result }, { type: 'entry_appended', entry: taint },
    { type: 'turn_end', toolResults: [result] }, { type: 'agent_end', messages: [ordinary, result] },
    { type: 'entry_appended', entry: { type: 'context_edit', id: 'edit', targetId: 'entry', replacement: { content: result.content } } },
    entry, { type: 'page', entries: [taint, entry], toolResults: [entry] }
  ]
  for (const event of events) {
    const display = JSON.stringify(stripComputerUseAgentImages(event))
    expect(display).not.toMatch(/private-(frame|nonce|runtime)|__pionComputerUseSource/)
    if (event.type !== 'agent_end') expect(display).not.toContain('synthetic-image')
  }
  expect(stripComputerUseAgentImages(entry)).toMatchObject({ id: 'entry', parentId: 'parent', timestamp: entry.timestamp,
    message: { toolCallId: 'observe', toolName: COMPUTER_USE_OBSERVE_TOOL, timestamp: 1, isError: false } })
  expect(stripComputerUseAgentImages(ordinary)).toBe(ordinary)
  expect(entry.message).toBe(result)
  expect(entry.message.content[0].data).toBe('synthetic-image')
  expect(taint.data.runtimeId).toBe('private-runtime')
})
