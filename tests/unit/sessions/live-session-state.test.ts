import { describe, expect, it } from 'vitest'
import { LIVE_MAX_BYTES, LIVE_MAX_ROWS, LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { WireEntry, WireEvent, WireEventInput, WireMessage } from '../../../src/shared/types'
import { PION_MESSAGE_IDENTITY_TYPE } from '../../../src/shared/message-identities'

function messageOf(event: WireEventInput | undefined): WireMessage {
  if (event?.type !== 'message_start' && event?.type !== 'message_end') throw new Error('Expected a message lifecycle event')
  return (event as Extract<WireEvent, { type: 'message_start' | 'message_end' }>).message
}

function entryOf(event: WireEventInput | undefined): WireEntry {
  if (event?.type !== 'entry_appended') throw new Error('Expected an appended entry event')
  return (event as Extract<WireEvent, { type: 'entry_appended' }>).entry
}

const start = (state: LiveSessionProjection, timestamp = 1) => state.record({ type: 'message_start', message: { role: 'assistant', timestamp, content: [] } })
const delta = (state: LiveSessionProjection, text: string) => state.record({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: text } })

describe('bounded backend live projection', () => {
  it('reports only the current root action, including parallel tools and actual delegation stages', () => {
    const state = new LiveSessionProjection()
    const push = (event: unknown) => {
      state.record(event, undefined, true)
      return state.metadata('/project').activity
    }
    const block = (type: string) => push({ type: 'message_update', assistantMessageEvent: { type, delta: 'x' } })
    expect(push({ type: 'agent_start' })).toBeUndefined()
    push({ type: 'message_start', message: { role: 'assistant', content: [] } })
    expect(block('thinking_start')).toEqual({ kind: 'thinking' })
    expect(block('thinking_end')).toBeUndefined()
    expect(block('text_delta')).toEqual({ kind: 'replying' })
    expect(block('toolcall_start')).toEqual({ kind: 'preparingTool' })
    const tool = { toolName: 'oneiron_subagents', toolCallId: 'a' }
    const tasks = [{ name: 'private-task', index: 0 }]
    expect(push({ type: 'message_update', assistantMessageEvent: { type: 'toolcall_delta', contentIndex: 0,
      partial: { content: [{ type: 'toolCall', name: tool.toolName }] } } })).toEqual({ kind: 'briefing' })
    expect(push({ type: 'message_end', message: { role: 'assistant', content: [] } })).toBeUndefined()
    expect(push({ ...tool, type: 'tool_execution_start', args: { tasks } })).toEqual({ kind: 'dispatching' })
    const update = (status: string) => push({ ...tool, type: 'tool_execution_update', partialResult: {
      details: { subagentBatch: { version: 1, tasks: [{ ...tasks[0], status }] } } } })
    expect(update('running')).toEqual({ kind: 'delegated' })
    expect(push({ type: 'tool_execution_start', parentToolCallId: 'a', toolName: 'edit', toolCallId: 'b' }))
      .toEqual({ kind: 'delegated' })
    expect(update('completed')).toEqual({ kind: 'collecting' })
    expect(push({ ...tool, type: 'tool_execution_end' })).toBeUndefined()
    push({ type: 'tool_execution_start', toolName: 'read', toolCallId: 'r' })
    expect(push({ type: 'tool_execution_start', toolName: 'ls', toolCallId: 'l' }))
      .toEqual({ kind: 'tool', name: 'ls', count: 2 })
    expect(push({ type: 'tool_execution_end', toolCallId: 'l' })).toEqual({ kind: 'tool', name: 'read', count: 1 })
    expect(push({ type: 'agent_settled' })).toBeUndefined()
  })

  it('compacts background tokens and advances revisions even for ignored root lifecycle events', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'agent_start' }); start(state)
    delta(state, 'one'); delta(state, 'two')
    state.record({ type: 'queue_update', followUp: ['next'] })
    const snapshot = state.snapshot('/project', '/session')
    expect(snapshot.revision).toBe(5)
    expect(snapshot.events).toEqual([
      { type: 'message_start', message: { role: 'assistant', timestamp: 1, content: [], _pionLiveMessageId: `${state.backendId}:1` } },
      { type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: 'onetwo' } }
    ])
    delta(state, 'later')
    expect(JSON.stringify(snapshot)).not.toContain('later')
    state.record({ type: 'agent_settled' })
    expect(state.snapshot('/project').events).toHaveLength(2)
    state.record({ type: 'agent_start' })
    expect(state.snapshot('/project').events).toEqual([])
  })

  it('keeps sequential assistants distinct, associates disk identity and respects empty final messages', () => {
    const state = new LiveSessionProjection(); start(state, 10); delta(state, 'discard draft')
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'persisted', timestamp: 'date', message: { role: 'assistant', timestamp: 10, content: [] } } })
    state.record({ type: 'message_end', message: { role: 'assistant', timestamp: 10, content: [] } })
    start(state, 11); delta(state, 'new draft')
    const events = state.snapshot('/project').events
    expect(events.map((e) => e.type)).toEqual(['message_start', 'message_end', 'entry_appended', 'message_start', 'message_update'])
    expect(JSON.stringify(events)).not.toContain('discard draft')
    expect(JSON.stringify(events)).toContain('persisted')
  })

  it('does not replay nested rows, raw model objects or arbitrary result details', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', parentToolCallId: 'parent', message: { role: 'assistant' } })
    state.record({ type: 'tool_execution_start', toolCallId: 't', toolName: 'read', args: { path: 'file' } })
    state.record({ type: 'tool_execution_end', toolCallId: 't', result: { content: [{ type: 'text', text: 'done' }], details: { secret: 'not retained' }, model: { apiKey: 'private' } } })
    state.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: 't', content: [{ type: 'text', text: 'authoritative' }] } })
    state.record({ type: 'tool_execution_end', toolCallId: 't', result: { content: [{ type: 'text', text: 'late' }] } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.revision).toBe(4)
    expect(snapshot.events.map((e) => e.type)).toEqual(['tool_execution_start', 'message_end'])
    expect(JSON.stringify(snapshot)).toContain('authoritative')
    expect(JSON.stringify(snapshot)).not.toMatch(/late|private|not retained/)
  })

  it('rejects original/oversized images while retaining validated static previews only', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'tool_execution_start', toolCallId: 'image', toolName: 'oneiron_generate_image', args: {} })
    state.record({ type: 'tool_execution_end', toolCallId: 'image', result: { content: [
      { type: 'image', mimeType: 'image/png', data: 'a'.repeat(200_000) },
      { type: 'image', mimeType: 'image/svg+xml', data: 'unsafe' },
      { type: 'text', text: 'saved image.png' }
    ] } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.truncated).toBeUndefined()
    expect(JSON.stringify(snapshot.events)).not.toContain('"type":"image"')
    expect(JSON.stringify(snapshot.events)).toContain('saved image.png')
  })

  it('charges joined deltas once regardless of token boundaries', () => {
    const state = new LiveSessionProjection(); start(state)
    delta(state, 'x'.repeat(LIVE_MAX_BYTES - 40 * 1024))
    for (let i = 0; i < 4000; i++) delta(state, 'a')
    const snapshot = state.snapshot('/project')
    expect(snapshot.truncated).toBeUndefined()
    expect(snapshot.events[1]).toMatchObject({ assistantMessageEvent: { delta: expect.stringMatching(/a{4000}$/) } })
  })

  it('keeps native tool status without walking arguments or replaying private result bytes', () => {
    const state = new LiveSessionProjection()
    const tool = { toolName: 'read', toolCallId: 'actual' }
    state.record({ type: 'tool_execution_start', ...tool, args: { get path() { throw new Error('unexpected materialization') } } }, undefined, true)
    const image = { type: 'image', mimeType: 'image/png', get data() { throw new Error('unexpected decode') } }
    const result = { ...tool, isError: false, content: [image] }
    const event = { type: 'tool_execution_end', ...tool, result, isError: false }
    state.record(event, undefined, true)
    const snapshot = state.snapshot('/project')
    expect(snapshot.events).toEqual([{ type: 'tool_execution_start', ...tool },
      { ...event, result: { ...tool, role: 'toolResult', isError: false, content: [] } }])
    expect(snapshot.truncated).toBeUndefined()
    expect(state.annotateEvent(event).result).toBe(result)
  })

  it('bounds row count and serialized bytes, preserves current stream and signals every overflow', () => {
    const state = new LiveSessionProjection()
    for (let index = 0; index < LIVE_MAX_ROWS + 10; index++) {
      state.record({ type: 'tool_execution_start', toolCallId: `tool-${index}`, toolName: 'read', args: { text: 'x'.repeat(100_000) } })
    }
    start(state); delta(state, 'current')
    let snapshot = state.snapshot('/project')
    expect(snapshot.truncated).toBe(true)
    expect(snapshot.events.filter((e) => e.type === 'tool_execution_start').length).toBeLessThan(LIVE_MAX_ROWS)
    expect(JSON.stringify(snapshot)).toContain('current')
    delta(state, 'x'.repeat(LIVE_MAX_BYTES * 2))
    snapshot = state.snapshot('/project')
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
    expect(JSON.stringify(snapshot)).toContain('current')
    state.record({ type: 'message_end', message: { role: 'assistant', content: [{ type: 'text', text: 'x'.repeat(LIVE_MAX_BYTES * 2) }] } })
    expect(Buffer.byteLength(JSON.stringify(state.snapshot('/project')))).toBeLessThan(LIVE_MAX_BYTES)
  })

  it('does not mark intentional attachment/secret redaction as budget overflow or freeze later text', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: { role: 'user', timestamp: 1, content: [
      { type: 'text', text: 'question' }, { type: 'image', data: 'original', mimeType: 'image/png' }
    ] } })
    state.record({ type: 'tool_execution_start', toolCallId: 't', toolName: 'oneiron_generate_image', args: {
      path: 'images/output.png', apiKey: 'private', referenced_image_paths: ['images/source.png']
    } })
    start(state, 2); delta(state, 'first'); delta(state, ' later')
    const snapshot = state.snapshot('/project')
    expect(snapshot.truncated).toBeUndefined()
    expect(JSON.stringify(snapshot)).toContain('first later')
    expect(JSON.stringify(snapshot)).toContain('question')
    expect(JSON.stringify(snapshot)).not.toMatch(/original|private|source.png/)
  })

  it('charges escaped tool arguments by their actual size across long keys and lists', () => {
    const state = new LiveSessionProjection()
    const args = { ['k'.repeat(200)]: '界'.repeat(8000), list: Array.from({ length: 64 }, (_, i) => i),
      ...Object.fromEntries(Array.from({ length: 50 }, (_, i) => ['field' + i, i])) }
    state.record({ type: 'tool_execution_start', toolCallId: 't', toolName: 'read', args })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events[0]).toMatchObject({ args })
    expect(snapshot.truncated).toBeUndefined()
    state.record({ type: 'tool_execution_start', toolCallId: 'over', toolName: 'read',
      args: { huge: '\0'.repeat(8000), path: 'actual', apiKey: 'private' } })
    const over = state.snapshot('/project')
    expect(over.truncated).toBe(true)
    expect(over.events[1]).toHaveProperty('args', { path: 'actual' })
  })

  it('keeps same-prefix long tool calls distinct through result and append', () => {
    const state = new LiveSessionProjection()
    const prefix = 'id'.repeat(300)
    const toolName = 'tool'.repeat(150)
    for (const toolCallId of [prefix + 'a', prefix + 'b']) {
      state.record({ type: 'tool_execution_start', toolCallId, toolName, args: {} })
      const message = { role: 'toolResult', toolCallId, toolName, content: 'done' }
      state.record({ type: 'message_end', message })
      state.record({ type: 'entry_appended', entry: { type: 'message', id: toolCallId, parentId: prefix, message } })
    }
    const events = state.snapshot('/project').events
    expect(events).toHaveLength(6)
    for (const [index, toolCallId] of [prefix + 'a', prefix + 'b'].entries()) {
      expect(events[index * 3]).toMatchObject({ toolCallId, toolName })
      expect(messageOf(events[index * 3 + 1])).toMatchObject({ toolCallId, toolName, _pionLiveEntryId: toolCallId })
      expect(entryOf(events[index * 3 + 2])).toMatchObject({ id: toolCallId, parentId: prefix })
    }
  })

  it('preserves only safe final image metadata and validated previews, including the disk result name and identity', () => {
    const state = new LiveSessionProjection()
    const preview = { type: 'image', mimeType: 'image/png', data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=' }
    const imageGeneration = {
      provider: 'openai-codex', version: 2, requestedModel: 'gpt-image-2.5-flare', resolvedModel: 'untrusted echo',
      path: 'images/output.png', operation: 'edit', requestedSize: '2048x3072', requestedQuality: 'high',
      referenceCount: 1, width: 1024, height: 1536, byteLength: 100_000,
      referenced_image_paths: ['images/secret-input.png'], metadata: { exif: 'private' }
    }
    state.record({ type: 'tool_execution_start', toolCallId: 'image', toolName: 'oneiron_generate_image', args: {} })
    state.record({ type: 'tool_execution_end', toolCallId: 'image', result: { content: [preview], details: { imageGeneration } } })
    state.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: 'image', toolName: 'oneiron_generate_image',
      timestamp: 12, content: [preview], details: { imageGeneration, arbitrary: 'not retained' } } })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'disk-tool', timestamp: 'date',
      message: { role: 'toolResult', toolCallId: 'image', timestamp: 12 } } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events.map((event) => event.type)).toEqual(['tool_execution_start', 'message_end', 'entry_appended'])
    expect(snapshot.events[1]).toMatchObject({ message: { role: 'toolResult', toolName: 'oneiron_generate_image', content: [preview], details: {
      imageGeneration: { provider: 'openai-codex', version: 2, requestedModel: 'gpt-image-2.5-flare', resolvedModel: null,
        path: 'images/output.png', operation: 'edit', requestedSize: '2048x3072', requestedQuality: 'high',
        referenceCount: 1, width: 1024, height: 1536, byteLength: 100_000 }
    } } })
    expect(JSON.stringify(snapshot)).not.toMatch(/secret-input|private|untrusted echo|not retained/)
    expect(snapshot.truncated).toBeUndefined()
  })

  it('preserves preview part positions for renderer final-result identity comparisons', () => {
    const state = new LiveSessionProjection()
    const preview = { type: 'image', mimeType: 'image/png', data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=' }
    state.record({ type: 'tool_execution_start', toolCallId: 'image', toolName: 'oneiron_generate_image', args: {} })
    state.record({ type: 'tool_execution_end', toolCallId: 'image', result: { content: [preview, { type: 'text', text: 'saved' }] } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ result: { content: [
      { ...preview, partIndex: 0 }, { type: 'text', text: 'saved' }
    ] } })
  })

  it('keeps old image history settings unknown and rejects invalid model/dimension echoes', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'tool_execution_start', toolCallId: 'old-image', toolName: 'oneiron_generate_image', args: {} })
    state.record({ type: 'tool_execution_end', toolCallId: 'old-image', result: { content: [], details: { imageGeneration: {
      version: 1, provider: 'openai-codex', model: 'gpt-image-2', resolvedModel: 'echo', path: 'images/old.png',
      width: 10_000, height: 10_000, referenceCount: 999, requestedSize: 'bogus'
    } } } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events[1]).toMatchObject({ result: { details: { imageGeneration: {
      version: 1, provider: 'openai-codex', model: 'gpt-image-2', resolvedModel: null, path: 'images/old.png'
    } } } })
    expect(JSON.stringify(snapshot)).not.toMatch(/requestedSize|requestedQuality|operation|referenceCount|width|height|echo/)
  })

  it('retains a bounded provisional error until an authoritative successful final clears it', () => {
    const state = new LiveSessionProjection(); start(state); delta(state, 'draft')
    state.record({ type: 'message_update', assistantMessageEvent: { type: 'error', error: {
      role: 'assistant', stopReason: 'error', errorMessage: 'stream failed', content: [{ type: 'text', text: 'private draft' }], model: { apiKey: 'private' }
    } } })
    expect(state.snapshot('/project').events.at(-1)).toMatchObject({ assistantMessageEvent: {
      type: 'error', error: { role: 'assistant', stopReason: 'error', errorMessage: 'stream failed' }
    } })
    expect(JSON.stringify(state.snapshot('/project'))).not.toContain('private')
    state.record({ type: 'message_end', message: { role: 'assistant', content: [], stopReason: 'stop' } })
    expect(JSON.stringify(state.snapshot('/project'))).not.toMatch(/stream failed|draft/)
  })

  it('keeps start/final replay events and accounts wrappers even for worst-case escaped final fields', () => {
    const state = new LiveSessionProjection(); start(state)
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'x'.repeat(512), timestamp: 'd'.repeat(128),
      message: { role: 'assistant', timestamp: 1, content: [] } } })
    state.record({ type: 'message_end', message: { role: 'assistant', content: Array.from({ length: 128 }, () => ({
      type: 'text', text: '\u0000'.repeat(64_000)
    })), errorMessage: '\u0000'.repeat(LIVE_MAX_BYTES), stopReason: 'error' } })
    const snapshot = state.snapshot('/project', '/session')
    expect(snapshot.events.every(Boolean)).toBe(true)
    expect(snapshot.events[0].type).toBe('message_start')
    expect(snapshot.events[1].type).toBe('message_end')
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
    expect(snapshot.truncated).toBe(true)
  })

  it('retains the current nearly-full stream start when a bounded late provisional error arrives', () => {
    const state = new LiveSessionProjection(); start(state)
    delta(state, 'x'.repeat(LIVE_MAX_BYTES - 40 * 1024))
    state.record({ type: 'message_update', assistantMessageEvent: { type: 'error', error: {
      role: 'assistant', errorMessage: 'e'.repeat(32 * 1024), stopReason: 'error'
    } } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events.every(Boolean)).toBe(true)
    expect(snapshot.events[0].type).toBe('message_start')
    expect(snapshot.events.at(-1)).toMatchObject({ assistantMessageEvent: { type: 'error' } })
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
  })

  it('stops a field after the first dropped delta without stopping unrelated thinking', () => {
    const state = new LiveSessionProjection(); start(state); delta(state, 'prefix')
    delta(state, 'x'.repeat(LIVE_MAX_BYTES))
    delta(state, 'wrong suffix')
    state.record({ type: 'message_update', assistantMessageEvent: { type: 'thinking_delta', delta: 'reasoning' } })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events[0]).toMatchObject({ message: { _pionLiveTruncatedFields: ['text'] } })
    expect(snapshot.events[1]).toMatchObject({ assistantMessageEvent: { delta: 'prefix' } })
    expect(JSON.stringify(snapshot)).toContain('reasoning')
    expect(JSON.stringify(snapshot)).not.toContain('wrong suffix')
    state.record({ type: 'message_end', message: { role: 'assistant', content: 'short final' } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ message: { content: 'short final' } })
    expect(JSON.stringify(state.snapshot('/project'))).not.toContain('_pionLiveTruncatedFields')
  })

  it('marks actual final thinking emptied by the preceding text budget, not empty final fields', () => {
    const state = new LiveSessionProjection(); start(state)
    // These escaped characters consume exactly the available message string budget.
    const budget = LIVE_MAX_BYTES - 32 * 1024 - 16 * 1024
    const text = '\u0000'.repeat(Math.floor((budget - 2) / 6)) + 'x'.repeat((budget - 2) % 6)
    state.record({ type: 'message_end', message: { role: 'assistant', content: [
      { type: 'text', text }, { type: 'thinking', thinking: 'nonempty original' }
    ] } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ message: {
      _pionLiveTruncatedFields: ['thinking'], content: [{ type: 'text', text }, { type: 'thinking', thinking: '' }]
    } })
    state.record({ type: 'agent_start' }); start(state)
    state.record({ type: 'message_end', message: { role: 'assistant', content: [] } })
    expect(JSON.stringify(state.snapshot('/project'))).not.toContain('_pionLiveTruncatedFields')
  })

  it('marks bounded diff separately from complete tool output and unlabelled redacted args', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'tool_execution_start', toolCallId: 'diff', toolName: 'edit', args: { huge: 'x'.repeat(LIVE_MAX_BYTES) } })
    state.record({ type: 'tool_execution_end', toolCallId: 'diff', toolName: 'edit', result: {
      content: [{ type: 'text', text: 'done' }], details: { diff: 'x'.repeat(LIVE_MAX_BYTES) }
    } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ result: {
      _pionLiveTruncatedFields: ['diff'], content: [{ type: 'text', text: 'done' }]
    } })
  })

  it('annotates forwarded originals and snapshots with the same stable lifecycle identity without mutating SDK events', () => {
    const state = new LiveSessionProjection()
    const message = { role: 'user', timestamp: '1700000000000', content: 'question' }
    const startEvent = { type: 'message_start', message, other: 'preserved' }
    state.record(startEvent)
    const id = `${state.backendId}:1`
    expect(state.annotateEvent(startEvent)).toMatchObject({ other: 'preserved', message: { _pionLiveMessageId: id } })
    expect(message).not.toHaveProperty('_pionLiveMessageId')
    const endEvent = { type: 'message_end', message }
    state.record(endEvent)
    expect(state.annotateEvent(endEvent)).toMatchObject({ message: { _pionLiveMessageId: id } })
    expect(state.snapshot('/project').events.every((event) => messageOf(event)._pionLiveMessageId === id)).toBe(true)
    state.record({ type: 'agent_start' })
    state.record(startEvent)
    expect(state.annotateEvent(startEvent)).toMatchObject({ message: { _pionLiveMessageId: `${state.backendId}:2` } })
  })

  it('keeps missing/invalid timestamps unknown and learns a real late user timestamp', () => {
    const state = new LiveSessionProjection()
    const message = { role: 'user', content: 'question' }
    state.record({ type: 'message_start', message })
    expect(messageOf(state.snapshot('/project').events[0])).not.toHaveProperty('timestamp')
    const orphan = { type: 'entry_appended', entry: { type: 'message', id: 'unknown', message: { ...message } } }
    state.record(orphan)
    expect(state.annotateEvent(orphan)).toBe(orphan)
    const end = { type: 'message_end', message: { ...message, timestamp: '1700000000000' } }
    state.record(end)
    expect(state.annotateEvent(end)).toMatchObject({ message: { _pionLiveMessageId: `${state.backendId}:1`, timestamp: '1700000000000' } })
    expect(state.snapshot('/project').events[0]).toMatchObject({ message: { timestamp: '1700000000000' } })
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: { role: 'assistant', timestamp: Number.NaN } })
    expect(messageOf(state.snapshot('/project').events[0])).not.toHaveProperty('timestamp')
  })

  it('associates only unique timestamp/content proof, normalizes numeric strings, and preserves the actual parent', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: { role: 'user', timestamp: 1700000000000, content: 'question' } })
    const entry = { type: 'entry_appended', entry: { type: 'message', id: 'disk', parentId: 'real-parent', timestamp: 'date',
      message: { role: 'user', timestamp: '1700000000000', content: 'question' } } }
    state.record(entry)
    expect(state.annotateEvent(entry)).toMatchObject({ entry: { parentId: 'real-parent', message: {
      _pionLiveMessageId: `${state.backendId}:1`, _pionLiveEntryId: 'disk'
    } } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ entry: { parentId: 'real-parent' } })
    expect(state.snapshot('/project').events[0]).toMatchObject({ message: { _pionLiveEntryId: 'disk' } })
  })

  it('keeps every small part and associates a legacy append beyond the old part counts', () => {
    const state = new LiveSessionProjection()
    const message = { role: 'user', timestamp: 10, content: Array.from({ length: 320 }, (_, i) => ({ type: 'text', text: String(i) })) }
    state.record({ type: 'message_start', message })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'all-parts', message: { ...message } } })
    const snapshot = state.snapshot('/project')
    expect(messageOf(snapshot.events[0])).toMatchObject({ content: message.content, _pionLiveEntryId: 'all-parts' })
    expect(snapshot.truncated).toBeUndefined()
  })

  it('retains the owner of an early append after many unrelated entry receipts', () => {
    const state = new LiveSessionProjection()
    for (let i = 0; i < 80; i++) {
      const message = { role: 'user', timestamp: i + 1, content: String(i) }
      state.record({ type: 'message_start', message })
      state.record({ type: 'entry_appended', entry: { type: 'message', id: String(i), message } })
    }
    const message = { role: 'user', timestamp: 100, content: 'other' }
    state.record({ type: 'message_start', message })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: '0', message } })
    expect(messageOf(state.snapshot('/project').events.at(-1))).not.toHaveProperty('_pionLiveEntryId')
  })

  it('gives identical real starts different identities and never transfers a first entry onto the second', () => {
    const state = new LiveSessionProjection()
    const first = { role: 'user', timestamp: 1, content: 'same' }
    const second = { ...first }
    const firstStart = { type: 'message_start', message: first }
    const secondStart = { type: 'message_start', message: second }
    state.record(firstStart)
    state.record({ type: 'message_end', message: first })
    state.record(secondStart)
    state.record({ type: 'message_end', message: second })
    expect(state.annotateEvent(firstStart)).toMatchObject({ message: { _pionLiveMessageId: `${state.backendId}:1` } })
    expect(state.annotateEvent(secondStart)).toMatchObject({ message: { _pionLiveMessageId: `${state.backendId}:2` } })
    const ambiguous = { type: 'entry_appended', entry: { type: 'message', id: 'ambiguous', message: { ...first } } }
    state.record(ambiguous)
    expect(state.annotateEvent(ambiguous)).toBe(ambiguous)
    const late = { type: 'entry_appended', entry: { type: 'message', id: 'first-disk', parentId: null, message: first } }
    state.record(late)
    expect(state.annotateEvent(late)).toMatchObject({ entry: { message: { _pionLiveMessageId: `${state.backendId}:1` } } })
    expect(state.annotateEvent(secondStart).message).not.toHaveProperty('_pionLiveEntryId')
    state.record(ambiguous)
    expect(state.annotateEvent(ambiguous)).toBe(ambiguous)
  })

  it('does not transfer a previous turn entry to a new identical start and accepts a known generated identity without a timestamp', () => {
    const state = new LiveSessionProjection()
    const message = { role: 'user', timestamp: 1, content: 'same' }
    state.record({ type: 'message_start', message })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'old-entry', message } })
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: { ...message } })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'old-entry', message: { ...message } } })
    expect(state.snapshot('/project').events).toHaveLength(1)
    expect(messageOf(state.snapshot('/project').events[0])).not.toHaveProperty('_pionLiveEntryId')
    const known = { type: 'entry_appended', entry: { type: 'message', id: 'new-entry', message: {
      role: 'user', _pionLiveMessageId: `${state.backendId}:2`
    } } }
    state.record(known)
    expect(state.annotateEvent(known)).toMatchObject({ entry: { message: { _pionLiveEntryId: 'new-entry' } } })
    expect(entryOf(state.snapshot('/project').events.at(-1))).not.toHaveProperty('parentId')
  })

  it('normalizes ISO timestamps only for proof and preserves original wire values', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: { role: 'user', timestamp: 1700000000000, content: 'question' } })
    const event = { type: 'entry_appended', entry: { type: 'message', id: 'iso-entry', message: {
      role: 'user', timestamp: '2023-11-14T22:13:20.000Z', content: [{ type: 'text', text: 'question' }]
    } } }
    state.record(event)
    expect(state.annotateEvent(event)).toMatchObject({ entry: { message: {
      timestamp: '2023-11-14T22:13:20.000Z', _pionLiveMessageId: `${state.backendId}:1`
    } } })
    expect(state.snapshot('/project').events[0]).toMatchObject({ message: { timestamp: 1700000000000 } })
  })

  it('does not invent an entry mapping for entry-before-start or missing content/time', () => {
    const state = new LiveSessionProjection()
    const orphan = { type: 'entry_appended', entry: { type: 'message', id: 'orphan', message: { role: 'user', timestamp: 1, content: 'same' } } }
    state.record(orphan)
    state.record({ type: 'message_start', message: { role: 'user', timestamp: 1, content: 'same' } })
    expect(state.annotateEvent(orphan)).toBe(orphan)
    expect(state.snapshot('/project').events).toHaveLength(1)
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'no-content', message: { role: 'user', timestamp: 1 } } })
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'no-time', message: { role: 'user', content: 'same' } } })
    expect(state.snapshot('/project').events).toHaveLength(1)
  })

  it('preserves all four planned names and partial/final batch rows across background snapshots', () => {
    const state = new LiveSessionProjection()
    const tasks = Array.from({ length: 4 }, (_, index) => ({ name: `child-${index}`, task: 'private instruction'.repeat(10000) }))
    state.record({ type: 'tool_execution_start', toolCallId: 'batch', toolName: 'oneiron_subagents', args: { tasks, secret: 'private arg' } })
    const planned = state.snapshot('/project').events[0] as Extract<WireEvent, { type: 'tool_execution_start' }>
    expect(planned.args).toEqual({ tasks: tasks.map(({ name }) => ({ name })) })
    const rows = tasks.map(({ name }, index) => ({ index, name, status: index === 2 ? 'completed' : 'running', summary: `summary-${index}` }))
    const details = { subagentBatch: { version: 1, tasks: rows }, usage: { secret: 'usage' }, privateChildRecords: 'child body' }
    state.record({ type: 'tool_execution_update', toolCallId: 'batch', partialResult: { content: [], details } })
    const update = state.snapshot('/project').events[1] as Extract<WireEvent, { type: 'tool_execution_update' }>
    expect((update.partialResult as WireMessage).details).toEqual({ subagentBatch: details.subagentBatch })
    const final = { version: 1, tasks: rows.map((row) => ({ ...row, status: 'completed' })) }
    state.record({ type: 'tool_execution_end', toolCallId: 'batch', result: { content: [], details: { ...details, subagentBatch: final } } })
    state.record({ type: 'tool_execution_update', toolCallId: 'batch', partialResult: { details } })
    const end = state.snapshot('/project').events[1] as Extract<WireEvent, { type: 'tool_execution_end' }>
    expect((end.result as WireMessage).details).toEqual({ subagentBatch: final })
    state.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: 'batch', content: [], details: { subagentBatch: final } } })
    expect(messageOf(state.snapshot('/project').events[1]).details).toEqual({ subagentBatch: final })
    expect(JSON.stringify(state.snapshot('/project'))).not.toMatch(/private instruction|private arg|privateChildRecords|child body|usage/)
  })

  it('keeps four independent batch results in their own rows during partial and final STATE recovery', () => {
    const state = new LiveSessionProjection()
    const batches = Array.from({ length: 4 }, (_, batchIndex) => ({ version: 1,
      tasks: Array.from({ length: 4 }, (_, index) => ({ index, name: `batch-${batchIndex}-child-${index}`, status: 'running' })) }))
    batches.forEach((batch, index) => {
      state.record({ type: 'tool_execution_start', toolCallId: `batch-${index}`, toolName: 'oneiron_subagents', args: { tasks: batch.tasks } })
      state.record({ type: 'tool_execution_update', toolCallId: `batch-${index}`, partialResult: { details: { subagentBatch: batch } } })
    })
    expect(state.snapshot('/project').events.filter((event) => event.type === 'tool_execution_update')
      .map((event) => ((event as Extract<WireEvent, { type: 'tool_execution_update' }>).partialResult as WireMessage).details)).toEqual(batches.map((subagentBatch) => ({ subagentBatch })))
    const finals = batches.map((batch) => ({ ...batch, tasks: batch.tasks.map((task) => ({ ...task, status: 'completed' })) }))
    finals.forEach((batch, index) => state.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: `batch-${index}`, details: { subagentBatch: batch } } }))
    expect(state.snapshot('/project').events.filter((event) => event.type === 'message_end')
      .map((event) => messageOf(event).details)).toEqual(finals.map((subagentBatch) => ({ subagentBatch })))
  })

  it('keeps only names in native assistant tool-call arguments even with huge task bodies', () => {
    const state = new LiveSessionProjection(); start(state)
    const tasks = Array.from({ length: 4 }, (_, index) => ({ task: 'body'.repeat(100000), name: `worker-${index}` }))
    state.record({ type: 'message_end', message: { role: 'assistant', content: [{ type: 'toolCall', name: 'oneiron_subagents', id: 'batch', arguments: { tasks, other: 'private' } }] } })
    expect(messageOf(state.snapshot('/project').events[1]).content).toEqual([
      { type: 'toolCall', name: 'oneiron_subagents', id: 'batch', arguments: { tasks: tasks.map(({ name }) => ({ name })) } }
    ])
    expect(JSON.stringify(state.snapshot('/project'))).not.toMatch(/body|private/)
  })

  it('requires scoped native provenance, not arbitrary details or another same-id backend', () => {
    const native = new LiveSessionProjection(), other = new LiveSessionProjection()
    const batch = { version: 1, tasks: [{ index: 0, name: 'worker', status: 'completed' }] }
    native.record({ type: 'tool_execution_start', toolCallId: 'same', toolName: 'oneiron_subagents', args: { tasks: [{ name: 'worker' }] } })
    other.record({ type: 'tool_execution_start', toolCallId: 'same', toolName: 'read', args: {} })
    for (const state of [native, other]) state.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: 'same', content: [], details: { subagentBatch: batch } } })
    expect(messageOf(native.snapshot('/project').events[1]).details).toEqual({ subagentBatch: batch })
    expect(messageOf(other.snapshot('/project').events[1]).details).toBeUndefined()
    const standalone = new LiveSessionProjection()
    standalone.record({ type: 'message_end', message: { role: 'toolResult', toolName: 'oneiron_subagents', toolCallId: 'standalone', details: { subagentBatch: batch } } })
    expect(messageOf(standalone.snapshot('/project').events[0]).details).toEqual({ subagentBatch: batch })
    const unnamed = new LiveSessionProjection()
    unnamed.record({ type: 'message_end', message: { role: 'toolResult', toolCallId: 'standalone', details: { subagentBatch: batch } } })
    expect(unnamed.snapshot('/project').events).toEqual([])
  })

  it('keeps complete escaped batch summaries within the live snapshot', () => {
    const state = new LiveSessionProjection()
    const tasks = Array.from({ length: 100 }, () => ({ name: '\u0000'.repeat(80), task: 'private task body' }))
    state.record({ type: 'tool_execution_start', toolCallId: 'hundred', toolName: 'oneiron_subagents', args: { tasks } })
    const batch = { version: 1, tasks: tasks.map(({ name }, index) => ({ index, name, status: 'running', summary: '\u0000'.repeat(2048) })) }
    state.record({ type: 'tool_execution_update', toolCallId: 'hundred', partialResult: { details: { subagentBatch: batch, privateBody: 'private child body' } } })
    const snapshot = state.snapshot('/project')
    const event = snapshot.events[1] as Extract<WireEvent, { type: 'tool_execution_update' }>
    const details = (event.partialResult as WireMessage).details as { subagentBatch: { tasks: { index: number; summary: string }[] } }
    expect(details.subagentBatch.tasks).toHaveLength(100)
    expect(details.subagentBatch.tasks.map((task) => task.index)).toEqual(Array.from({ length: 100 }, (_, i) => i))
    expect(details.subagentBatch).toEqual(batch)
    expect((event.partialResult as WireMessage)._pionLiveTruncatedFields).toBeUndefined()
    state.record({ type: 'tool_execution_end', toolCallId: 'hundred', result: { details: { subagentBatch: batch } } })
    expect(state.snapshot('/project').events[1]).toMatchObject({ result: { details: { subagentBatch: batch } } })
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
    expect(JSON.stringify(snapshot)).not.toContain('private')
  })

  it('preserves statuses when escaped summaries exceed the entire live cache', () => {
    const state = new LiveSessionProjection()
    const tasks = Array.from({ length: 8 }, (_, index) => ({ name: `worker-${index}` }))
    state.record({ type: 'tool_execution_start', toolCallId: 'batch', toolName: 'oneiron_subagents', args: { tasks } })
    const batch = { version: 1, tasks: tasks.map(({ name }, index) => ({ index, name, status: 'running', summary: '\u0000'.repeat(100_000) })) }
    state.record({ type: 'tool_execution_update', toolCallId: 'batch', partialResult: { content: [{ type: 'text', text: 'x'.repeat(100000) }], details: { subagentBatch: batch }, usage: { input: 123 } } })
    const event = state.snapshot('/project').events[1] as Extract<WireEvent, { type: 'tool_execution_update' }>
    expect((event.partialResult as WireMessage).details).toEqual({ subagentBatch: { version: 1, tasks: tasks.map(({ name }, index) => ({ index, name, status: 'running', summaryTruncated: true })) } })
    expect(Buffer.byteLength(JSON.stringify(event.partialResult))).toBeLessThan(32 * 1024)
    expect(state.snapshot('/project').truncated).toBe(true)
    expect((event.partialResult as WireMessage)._pionLiveTruncatedFields).toContain('subagentBatch')
    expect(JSON.stringify(event)).not.toContain('usage')
    state.record({ type: 'tool_execution_end', toolCallId: 'batch', result: { content: [] } })
    const final = state.snapshot('/project').events[1] as Extract<WireEvent, { type: 'tool_execution_end' }>
    expect((final.result as WireMessage).details).toEqual({ subagentBatch: { version: 1, tasks: tasks.map(({ name }, index) => ({ index, name, status: 'unknown' })) } })
    expect((final.result as WireMessage)._pionLiveTruncatedFields).toBeUndefined()
    state.record({ type: 'tool_execution_update', toolCallId: 'batch', partialResult: { details: { subagentBatch: batch } } })
    expect(state.snapshot('/project').events[1]).toEqual(final)
    expect(Buffer.byteLength(JSON.stringify(state.snapshot('/project')))).toBeLessThan(LIVE_MAX_BYTES)
  })

  it('marks entire batch budget omission, not native missing/invalid metadata', () => {
    const state = new LiveSessionProjection()
    // Exercise the serializer's smaller remaining-budget boundary directly.
    const serialize = (state as unknown as { message(raw: Record<string, unknown>, budget: number, images: boolean): WireMessage }).message.bind(state)
    const tasks = Array.from({ length: 4 }, (_, index) => ({ index, name: `worker-${index}`, status: 'completed', summary: `done-${index}` }))
    const raw = { role: 'toolResult', toolName: 'oneiron_subagents', details: { subagentBatch: { version: 1, tasks } } }
    const omitted = serialize(raw, 16 * 1024 + 1, true)
    expect(omitted.details).toBeUndefined()
    expect(omitted._pionLiveTruncatedFields).toEqual(['subagentBatch'])
    for (const details of [undefined, { subagentBatch: { version: 2, tasks } }]) {
      const native = serialize({ ...raw, details }, 16 * 1024 + 1, true)
      expect(native._pionLiveTruncatedFields).toBeUndefined()
    }
  })

  it('uses unique backend identities instead of nullable usage ids', () => {
    expect(new LiveSessionProjection().backendId).not.toBe(new LiveSessionProjection().backendId)
  })
})

const timing = { startedAt: 10, finishedAt: 30, durationMs: 20, outcome: 'completed' }
const timedUser = (inputId: string, role = 'user') => ({ role, timestamp: 10, content: 'same', _pionTurnInputId: inputId })
const timingReceipt = (inputId: string, userEntryId = 'disk-user', patch: Record<string, unknown> = {}) => ({
  type: 'entry_appended', entry: { type: 'custom', id: `receipt-${inputId}`, customType: 'pion-turn-timing',
    data: { version: 1, inputId, userEntryId, ...timing, ...patch } }
})

describe('root user timing receipt projection', () => {
  it('preserves a full run across internal starts and restores its settled receipt until the next complete run', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: timedUser('before-first-start') })
    state.record({ type: 'agent_start' })
    expect(state.snapshot('/project').events).toEqual([])
    const user = timedUser('continued')
    state.record({ type: 'message_start', message: user })
    state.record({ type: 'message_end', message: user })
    start(state, 11); delta(state, 'retry draft')
    state.record({ type: 'message_end', message: { role: 'assistant', timestamp: 11, content: 'failed attempt', stopReason: 'error' } })
    state.record({ type: 'tool_execution_start', toolCallId: 'tool', toolName: 'read', args: { path: 'file' } })
    state.record({ type: 'tool_execution_end', toolCallId: 'tool', isError: true, result: { content: 'tool failure' } })
    const beforeContinuation = state.snapshot('/project').events
    state.record({ type: 'agent_end' })
    state.record({ type: 'agent_start' })
    expect(state.snapshot('/project').events).toEqual(beforeContinuation)
    start(state, 20); delta(state, 'continued answer')
    state.record({ type: 'message_end', message: { role: 'assistant', timestamp: 20, content: 'continued answer', stopReason: 'stop' } })
    state.record({ type: 'agent_end' })
    state.record({ type: 'agent_settled' })
    const receipt = timingReceipt('continued')
    state.record(receipt)
    const recovered = state.snapshot('/project', '/session')
    expect(recovered.events.slice(0, 2).map(messageOf)).toEqual([
      expect.objectContaining({ role: 'user', _pionTurnTiming: timing }),
      expect.objectContaining({ role: 'user', _pionTurnTiming: timing })
    ])
    expect(JSON.stringify(recovered)).toContain('failed attempt')
    expect(JSON.stringify(recovered)).toContain('tool failure')
    expect(JSON.stringify(recovered)).toContain('continued answer')
    expect(JSON.stringify(recovered)).not.toContain('retry draft')
    state.record({ type: 'agent_start' })
    expect(state.snapshot('/project').events).toEqual([])
    state.record({ type: 'message_start', message: timedUser('next') })
    state.record(receipt)
    expect(state.annotateEvent(receipt)).toBe(receipt)
    expect(messageOf(state.snapshot('/project').events[0])._pionTurnTiming).toBeUndefined()
    state.record(timingReceipt('next', 'next-user'))
    expect(messageOf(state.snapshot('/project').events[0])._pionTurnTiming).toEqual(timing)
    expect(messageOf(recovered.events[0])._pionTurnTiming).toEqual(timing)
  })

  it('retires clock and user-entry conflicts before or after an accepted receipt, including replay of that receipt object', () => {
    for (const acceptedFirst of [false, true]) for (const patch of [
      { startedAt: 11, durationMs: 19 }, { userEntryId: 'conflicting-user' }
    ]) {
      const state = new LiveSessionProjection(), user = timedUser('source')
      const startEvent = { type: 'message_start', message: user }
      const endEvent = { type: 'message_end', message: user }
      state.record(startEvent)
      state.record(endEvent)
      const appended = { type: 'entry_appended', entry: { type: 'message', id: 'disk-user', message: user } }
      state.record(appended)
      const receipt = timingReceipt('source')
      if (acceptedFirst) {
        state.record(receipt)
        expect(messageOf(state.snapshot('/project').events[0])._pionTurnTiming).toEqual(timing)
      }
      const conflict = timingReceipt('source', 'disk-user', patch)
      state.record(conflict)
      const rejectedEntry = { _pionLiveMessageId: `${state.backendId}:1`, _pionTurnTimingRejected: true }
      const annotated = state.annotateEvent(conflict)
      expect(annotated).not.toBe(conflict)
      expect(annotated.entry).toEqual({ ...conflict.entry, ...rejectedEntry })
      expect(annotated.entry).not.toHaveProperty('message')
      expect(conflict.entry).not.toHaveProperty('_pionTurnTimingRejected')
      state.record(receipt)
      expect(state.annotateEvent(receipt).entry).toEqual({ ...receipt.entry, ...rejectedEntry })
      const snapshot = state.snapshot('/project')
      expect(snapshot.events.map((event) => event.type)).toEqual(['message_start', 'message_end', 'entry_appended'])
      for (const event of snapshot.events.slice(0, 2)) expect(messageOf(event)).toMatchObject({
        _pionLiveMessageId: `${state.backendId}:1`, _pionLiveEntryId: 'disk-user', _pionTurnTiming: null
      })
      expect(state.annotateEvent(startEvent).message).toMatchObject({ _pionTurnTiming: null })
      expect(state.annotateEvent(endEvent).message).toMatchObject({ _pionTurnTiming: null })
      expect(state.annotateEvent(appended).entry.message).toMatchObject({ _pionTurnTiming: null })
      expect(user).not.toHaveProperty('_pionTurnTiming')
      expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
    }
  })

  it('retires every row sharing a duplicate input id and withdraws any previously accepted timing', () => {
    const state = new LiveSessionProjection(), receipt = timingReceipt('duplicate')
    state.record({ type: 'message_start', message: timedUser('duplicate') })
    state.record(receipt)
    expect(messageOf(state.snapshot('/project').events[0])._pionTurnTiming).toEqual(timing)
    const previouslyDisplayed = state.snapshot('/project')
    const duplicateStart = { type: 'message_start', message: timedUser('duplicate') }
    state.record(duplicateStart)
    state.record({ type: 'message_start', message: timedUser('duplicate') })
    state.record(receipt)
    const ambiguous = timingReceipt('duplicate', 'other-user')
    state.record(ambiguous)
    // A prior genuine unique binding may withdraw its own row; a new ambiguous receipt stays untouched.
    expect(state.annotateEvent(receipt).entry).toMatchObject({
      _pionLiveMessageId: `${state.backendId}:1`, _pionTurnTimingRejected: true
    })
    expect(state.annotateEvent(ambiguous)).toBe(ambiguous)
    expect(state.annotateEvent(duplicateStart).message).toMatchObject({
      _pionLiveMessageId: `${state.backendId}:2`, _pionTurnTiming: null
    })
    const snapshot = state.snapshot('/project')
    expect(snapshot.events).toHaveLength(3)
    expect(snapshot.events.map((event) => messageOf(event)._pionTurnTiming)).toEqual([null, null, null])
    expect(snapshot.events.map((event) => messageOf(event)._pionLiveMessageId)).toEqual([
      `${state.backendId}:1`, `${state.backendId}:2`, `${state.backendId}:3`
    ])
    expect(messageOf(snapshot.events[0])._pionLiveEntryId).toBe('disk-user')
    expect(messageOf(previouslyDisplayed.events[0])._pionTurnTiming).toEqual(timing)
    expect(snapshot.events.every((event) => event.type === 'message_start')).toBe(true)
  })

  it('uses the real input receipt to backfill only its user start/end and annotates custom entries without a message', () => {
    const state = new LiveSessionProjection()
    const first = timedUser('first'), second = timedUser('second')
    state.record({ type: 'message_start', message: first })
    state.record({ type: 'message_start', message: second })
    state.record({ type: 'message_end', message: { ...first } })
    state.record({ type: 'message_end', message: { ...second } })
    const receipt = timingReceipt('second', 'real-user', { privateField: 'omit' })
    state.record(receipt)
    const events = state.snapshot('/project').events
    expect(events.map((event) => event.type)).toEqual(['message_start', 'message_end', 'message_start', 'message_end'])
    expect(events.slice(0, 2).map(messageOf).every((message) => message._pionTurnTiming === undefined)).toBe(true)
    for (const event of events.slice(2)) expect(messageOf(event)).toMatchObject({
      _pionLiveMessageId: `${state.backendId}:2`, _pionLiveEntryId: 'real-user', _pionTurnTiming: timing
    })
    const annotated = state.annotateEvent(receipt)
    expect(annotated.entry).toMatchObject({ type: 'custom', _pionLiveMessageId: `${state.backendId}:2` })
    expect(annotated.entry).not.toHaveProperty('message')
    expect(receipt.entry).not.toHaveProperty('_pionLiveMessageId')
    expect(second).not.toHaveProperty('_pionTurnTiming')
    expect(JSON.stringify(events)).not.toContain('privateField')
    expect(state.annotateEvent({ type: 'unrelated' })).toEqual({ type: 'unrelated' })
  })

  it('keeps a long timing source and SDK entry ID intact', () => {
    const state = new LiveSessionProjection()
    const source = 'x'.repeat(513)
    const entry = 'y'.repeat(513)
    state.record({ type: 'message_start', message: timedUser(source) })
    state.record(timingReceipt(source, entry))
    expect(messageOf(state.snapshot('/project').events[0])).toMatchObject({
      _pionLiveEntryId: entry, _pionTurnTiming: timing
    })
  })

  it('rejects empty, NUL and reused live source ids, including already retired sources', () => {
    for (const source of ['', 'x\0y', 'duplicate', 'retired']) {
      const state = new LiveSessionProjection()
      state.record({ type: 'message_start', message: timedUser(source) })
      if (source === 'retired') state.record({ type: 'agent_start' })
      if (source === 'duplicate' || source === 'retired') state.record({ type: 'message_start', message: timedUser(source) })
      const receipt = timingReceipt(source)
      state.record(receipt)
      if (source === 'retired') expect(state.annotateEvent(receipt).entry).toEqual({ ...receipt.entry,
        _pionLiveMessageId: `${state.backendId}:2`, _pionTurnTimingRejected: true })
      else expect(state.annotateEvent(receipt)).toBe(receipt)
      const expected = source === 'duplicate' || source === 'retired' ? null : undefined
      for (const event of state.snapshot('/project').events) expect(messageOf(event)._pionTurnTiming).toBe(expected)
    }
  })

  it('rejects entry-owner and clock conflicts, ignores nested receipts and non-user sources', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: timedUser('first') })
    state.record(timingReceipt('first'))
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: timedUser('next') })
    state.record(timingReceipt('next')) // disk-user still belongs to the previous live row.
    state.record(timingReceipt('next', 'other-user', { startedAt: 11, durationMs: 19 }))
    state.record(timingReceipt('next', 'other-user')) // The rejected source stays retired after a valid identity arrives.
    state.record({ ...timingReceipt('next', 'other-user'), parentToolCallId: 'parent' })
    state.record({ type: 'message_start', parentToolCallId: 'parent', message: timedUser('nested') })
    state.record(timingReceipt('nested', 'nested-user'))
    state.record({ type: 'message_start', message: timedUser('assistant', 'assistant') })
    state.record(timingReceipt('assistant', 'other-user'))
    const events = state.snapshot('/project').events
    expect(events.map((event) => messageOf(event)._pionTurnTiming)).toEqual([null, undefined])
    const external = timingReceipt('external', 'other-user')
    state.record(external)
    expect(state.annotateEvent(external)).toBe(external)
    const nested = { ...timingReceipt('next', 'other-user'), parentToolCallId: 'parent' }
    state.record(nested)
    expect(state.annotateEvent(nested)).toBe(nested)
  })

  it('leaves conflicting receipts retired and retains the existing row/byte budget across internal starts', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: timedUser('conflict') })
    state.record(timingReceipt('conflict'))
    state.record(timingReceipt('conflict', 'disk-user', { finishedAt: 31, durationMs: 21 }))
    expect(messageOf(state.snapshot('/project').events[0])._pionTurnTiming).toBeNull()
    for (let index = 0; index < LIVE_MAX_ROWS + 10; index++) {
      state.record({ type: 'message_start', message: timedUser(`bounded-${index}`) })
      state.record(timingReceipt(`bounded-${index}`, `user-${index}`))
    }
    state.record({ type: 'agent_end' })
    state.record({ type: 'agent_start' })
    state.record({ type: 'agent_settled' })
    const trimmedReceipt = timingReceipt('bounded-0', 'user-0')
    state.record(trimmedReceipt)
    expect(state.annotateEvent(trimmedReceipt)).toBe(trimmedReceipt)
    const snapshot = state.snapshot('/project')
    expect(snapshot.events).toHaveLength(LIVE_MAX_ROWS)
    expect(snapshot.events.every((event) => event.type === 'message_start')).toBe(true)
    expect(snapshot.truncated).toBe(true)
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
    state.record({ type: 'message_start', message: timedUser('bounded-0') })
    state.record(timingReceipt('bounded-0', 'reused-after-trim'))
    expect(messageOf(state.snapshot('/project').events.at(-1))._pionTurnTiming).toBeNull()
  })
})

const identityScope = { runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session' }
const identityMessage = (token: string, role = 'assistant') => ({ role, timestamp: 10,
  content: [{ type: 'text', text: 'identical' }], _pionEntryInputId: token })
const identityReceipt = (token: string, entryId = `disk-${token}`, overrides: Record<string, unknown> = {}) => ({
  type: 'entry_appended', entry: { type: 'custom', customType: PION_MESSAGE_IDENTITY_TYPE, id: `custom-${token}`,
    data: { version: 1, ...identityScope, inputId: token, entryId, role: 'assistant', ...overrides } }
})
const identityRows = (state: LiveSessionProjection) => state.snapshot('/project', '/session').events
  .filter((event) => event.type === 'message_end').map(messageOf)

describe('actual append message identity receipts', () => {
  it('adopts scoped input and entry receipts beyond 4096 lifetime owners across run boundaries', () => {
    const state = new LiveSessionProjection()
    for (let index = 0; index < 4100; index++) {
      state.record({ type: 'agent_start' })
      const message = identityMessage(`lifetime-${index}`)
      const end = { type: 'message_end', message }
      state.record({ type: 'message_start', message }, identityScope)
      state.record(end, identityScope)
      state.record(identityReceipt(`lifetime-${index}`), identityScope)
      expect(state.annotateEvent(end)).toMatchObject({ message: { _pionLiveEntryId: `disk-lifetime-${index}` } })
      state.record({ type: 'agent_settled' })
    }
    expect(identityRows(state)).toEqual([expect.objectContaining({ _pionLiveEntryId: 'disk-lifetime-4099' })])
    // Earlier ownership still rejects a conflicting entry after replay rows retire.
    state.record({ type: 'agent_start' })
    const message = identityMessage('fresh-source')
    state.record({ type: 'message_start', message }, identityScope)
    state.record({ type: 'message_end', message }, identityScope)
    state.record(identityReceipt('fresh-source', 'disk-lifetime-0'), identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBeUndefined()
  })

  it('binds identical assistant rows solely by their source tokens without replay or accounting', () => {
    const state = new LiveSessionProjection()
    const ends: object[] = []
    for (const token of ['one', 'two']) {
      state.record({ type: 'message_start', message: identityMessage(`${token}-start`) }, identityScope)
      const end = { type: 'message_end', message: identityMessage(token) }
      state.record(end, identityScope)
      ends.push(end)
    }
    expect(identityRows(state).map((row) => row._pionLiveEntryId)).toEqual([undefined, undefined])
    const before = state.snapshot('/project', '/session').events
    state.record(identityReceipt('two'), identityScope)
    state.record(identityReceipt('one-start', 'disk-one'), identityScope)
    state.record(identityReceipt('one', 'disk-one'), identityScope)
    const receipt = identityReceipt('one')
    state.record(receipt, identityScope)
    expect(state.annotateEvent(receipt)).toBe(receipt)
    const snapshot = state.snapshot('/project', '/session')
    expect(snapshot.events.map((event) => event.type)).toEqual(before.map((event) => event.type))
    expect(identityRows(state).map((row) => row._pionLiveEntryId)).toEqual(['disk-one', 'disk-two'])
    expect(identityRows(state).map((row) => row.content)).toEqual(before.filter((event) => event.type === 'message_end').map((event) => messageOf(event).content))
    expect(messageOf(state.annotateEvent(ends[0]) as WireEventInput)._pionLiveEntryId).toBe('disk-one')
    expect((ends[0] as { message: Record<string, unknown> }).message._pionLiveEntryId).toBeUndefined()
    expect(snapshot.events.some((event) => event.type === 'entry_appended' || event.type === 'message_update')).toBe(false)
  })

  it('keeps missing receipts and unowned source tokens unknown, including matching content/timestamps', () => {
    const state = new LiveSessionProjection()
    const message = identityMessage('source')
    state.record({ type: 'message_start', message }, identityScope)
    state.record({ type: 'message_end', message }, identityScope)
    state.record({ type: 'entry_appended', entry: { type: 'message', id: 'guessed', message } })
    state.record(identityReceipt('unknown'), identityScope)
    state.record(identityReceipt('source'))
    state.record(identityReceipt('source', 'disk-source', { extra: 'invalid' }), identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBeUndefined()
    state.record(identityReceipt('source'), identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBe('disk-source')
  })

  it('leaves an unknown end source unbound when multiple same-role lifecycles remain open', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'message_start', message: identityMessage('first') }, identityScope)
    state.record({ type: 'message_start', message: identityMessage('second') }, identityScope)
    state.record({ type: 'message_end', message: identityMessage('unknown-end') }, identityScope)
    state.record(identityReceipt('unknown-end'), identityScope)
    expect(identityRows(state)).toEqual([])
    const snapshot = state.snapshot('/project', '/session')
    expect(snapshot.events.map((event) => messageOf(event)._pionLiveEntryId)).toEqual([undefined, undefined])
  })

  it('rejects foreign runtime/cwd/session/path/backend and nested receipts', () => {
    const state = new LiveSessionProjection(), other = new LiveSessionProjection()
    for (const projection of [state, other]) {
      projection.record({ type: 'message_start', message: identityMessage('source') }, identityScope)
      projection.record({ type: 'message_end', message: identityMessage('source') }, identityScope)
    }
    for (const field of ['runtimeId', 'cwd', 'sessionId', 'sessionPath']) {
      state.record(identityReceipt('source', 'foreign', { [field]: 'foreign' }), identityScope)
    }
    state.record({ ...identityReceipt('source'), parentToolCallId: 'nested' }, identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBeUndefined()
    other.record(identityReceipt('source'), { ...identityScope, runtimeId: 'other' })
    expect(identityRows(other)[0]._pionLiveEntryId).toBeUndefined()
    state.record(identityReceipt('source'), identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBe('disk-source')
  })

  it('permanently retires cross-row tokens and conflicting role/entry receipts', () => {
    for (const conflict of ['token', 'role', 'entry', 'owner']) {
      const state = new LiveSessionProjection()
      const end = (token: string) => {
        state.record({ type: 'message_start', message: identityMessage(token) }, identityScope)
        state.record({ type: 'message_end', message: identityMessage(token) }, identityScope)
      }
      end('first')
      state.record(identityReceipt('first', 'owned'), identityScope)
      if (conflict === 'token') end('first')
      else if (conflict === 'role') state.record(identityReceipt('first', 'owned', { role: 'user' }), identityScope)
      else if (conflict === 'entry') state.record(identityReceipt('first', 'different'), identityScope)
      else {
        end('second')
        state.record(identityReceipt('second', 'owned'), identityScope)
        state.record(identityReceipt('second', 'fresh'), identityScope)
      }
      state.record(identityReceipt('first', 'owned'), identityScope)
      expect(identityRows(state).map((row) => row._pionLiveEntryId)).toEqual(conflict === 'owner'
        ? ['owned', undefined] : conflict === 'token' ? [undefined, undefined] : [undefined])
    }
  })

  it('projects user/toolResult identities without changing tool execution events or using source as identity', () => {
    const state = new LiveSessionProjection()
    const user = identityMessage('user', 'user')
    state.record({ type: 'message_start', message: user }, identityScope)
    state.record({ type: 'message_end', message: user }, identityScope)
    state.record({ type: 'tool_execution_start', toolCallId: 'call', toolName: 'read', args: {} })
    state.record({ type: 'tool_execution_end', toolCallId: 'call', result: { content: [{ type: 'text', text: 'tool output' }] } })
    const result = { ...identityMessage('tool', 'toolResult'), toolCallId: 'call', toolName: 'read' }
    state.record({ type: 'message_end', message: result }, identityScope)
    const before = state.snapshot('/project', '/session').events
    expect(identityRows(state).every((row) => row._pionLiveEntryId === undefined)).toBe(true)
    state.record(identityReceipt('user', 'sdk-user', { role: 'user' }), identityScope)
    state.record(identityReceipt('tool', 'sdk-tool', { role: 'toolResult' }), identityScope)
    expect(identityRows(state).map((row) => row._pionLiveEntryId)).toEqual(['sdk-user', 'sdk-tool'])
    expect(state.snapshot('/project', '/session').events.filter((event) => event.type.startsWith('tool_execution')))
      .toEqual(before.filter((event) => event.type.startsWith('tool_execution')))
  })

  it('retires tool/assistant source collisions while keeping distinct tool sources bound', () => {
    const state = new LiveSessionProjection()
    for (const [call, token] of [['first', 'shared'], ['second', 'tool-only']]) {
      state.record({ type: 'tool_execution_start', toolCallId: call, toolName: 'read', args: {} })
      state.record({ type: 'message_end', message: { ...identityMessage(token, 'toolResult'), toolCallId: call } }, identityScope)
      state.record(identityReceipt(token, `disk-${call}`, { role: 'toolResult' }), identityScope)
    }
    state.record({ type: 'message_start', message: identityMessage('shared') }, identityScope)
    state.record({ type: 'message_end', message: identityMessage('shared') }, identityScope)
    state.record(identityReceipt('shared'), identityScope)
    state.record(identityReceipt('tool-only', 'disk-second', { role: 'toolResult' }), identityScope)
    expect(identityRows(state).map((row) => row._pionLiveEntryId)).toEqual([undefined, 'disk-second', undefined])
    expect(new Set(identityRows(state).map((row) => row._pionLiveMessageId)).size).toBe(3)
  })

  it('keeps retired sources rejected across row trimming and the next run', () => {
    const state = new LiveSessionProjection()
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: identityMessage('retired') }, identityScope)
    state.record({ type: 'message_end', message: identityMessage('retired') }, identityScope)
    state.record(identityReceipt('retired'), identityScope)
    for (let i = 0; i < LIVE_MAX_ROWS + 2; i++) {
      state.record({ type: 'message_start', message: identityMessage(`new-${i}`) }, identityScope)
    }
    state.record(identityReceipt('retired'), identityScope)
    state.record({ type: 'agent_settled' })
    state.record({ type: 'agent_start' })
    state.record({ type: 'message_start', message: identityMessage('retired') }, identityScope)
    state.record({ type: 'message_end', message: identityMessage('retired') }, identityScope)
    state.record(identityReceipt('retired'), identityScope)
    expect(identityRows(state)[0]._pionLiveEntryId).toBeUndefined()
    const snapshot = state.snapshot('/project', '/session')
    expect(snapshot.events).toHaveLength(2)
    expect(Buffer.byteLength(JSON.stringify(snapshot))).toBeLessThan(LIVE_MAX_BYTES)
  })
})
