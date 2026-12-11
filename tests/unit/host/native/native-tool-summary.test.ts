import { describe, expect, it } from 'vitest'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { createLiveToolSummaries, historyToolSummary } from '../../../../src/host/native/conversation/tool-summary'
import { IPC_EVENTS } from '../../../../src/shared/ipc'

const target = { cwd: '/work', sessionPath: '/sessions/a.jsonl' }
const selection = { target, assertCurrent() {} }
const scoped = (revision: number, fields: Record<string, unknown>, backendId = 'backend') => ({
  toolCallId: 'call', toolName: 'read', _pionLive: { ...target, revision, backendId }, ...fields
})
const start = (revision: number, fields: Record<string, unknown> = {}) => scoped(revision, { type: 'tool_execution_start', ...fields })
const final = (revision: number, fields: Record<string, unknown> = {}) => scoped(revision, {
  type: 'tool_execution_end', isError: true, result: { content: [{ type: 'text', text: 'credential-example' }] }, ...fields
})
const wire = (value: unknown) => nativeDisplayPayload({ kind: 'event', channel: IPC_EVENTS.AgentEvent, sequence: 1, value })

describe('native live tool summaries', () => {
  it('projects a selected, source-correlated final and leaves only bounded display metadata', () => {
    const tracker = createLiveToolSummaries()
    tracker.observe(start(1, { args: { path: 'private-arg' } }), selection)
    const event = final(2)
    tracker.observe(event, selection)
    expect(wire(event)).toMatchObject({ value: { type: 'tool_execution_end', toolCallId: 'call', toolName: 'read',
      isError: true, result: { content: [] }, _pionToolSummary: '输出已省略（1 段文本）' } })
    expect(JSON.stringify(wire(event))).toContain('credential-example')
    expect(JSON.stringify(wire({ ...event, _pionToolSummary: 'forged' }))).not.toContain('_pionToolSummary')
    expect(JSON.stringify(wire(final(3)))).not.toContain('_pionToolSummary')
  })

  it('shows correlated shell text without an extra line ceiling, preserving the reported failure exit', () => {
    const tracker = createLiveToolSummaries()
    tracker.observe(start(1, { toolName: 'bash', args: { command: 'npm test' } }), selection)
    const end = final(2, { toolName: 'bash', result: { content: [{ type: 'text',
      text: '\x1b[31mbuild failed\x1b[0m\r\n' + 'details\n'.repeat(50) + '\nCommand exited with code 2' }] } })
    tracker.observe(end, selection)
    const projected = wire(end) as { value: { _pionToolOutput: { text: string; omitted: boolean } } }
    const preview = projected.value._pionToolOutput
    expect(preview.omitted).toBe(false)
    expect(preview.text).toMatch(/^build failed\n/)
    expect(preview.text).toMatch(/Command exited with code 2$/)
    expect(preview.text.split('\n').length).toBeGreaterThan(24)
    expect(JSON.stringify(projected)).not.toContain('npm test')
    expect(JSON.stringify(wire({ ...end, _pionToolOutput: preview }))).not.toContain('_pionToolOutput')
  })

  it('keeps conflicts, private widgets, special tools and retired selections on fallback', () => {
    const cases = [
      [[], final(3)],
      [[start(1)], final(3, { result: { role: 'assistant', content: [] } })],
      [[start(1)], final(3, { result: { toolName: 'write', content: [] } })],
      [[start(1)], final(3, { result: { toolCallId: 'other', content: [] } })],
      [[start(1), start(2, { toolName: 'write' })], final(3)],
      [[start(1)], final(3, { result: { content: [{ type: 'text', text: 'private', widgetKey: 'private' }] } })],
      [[start(1, { toolName: 'pion_subagents' })], final(3, { toolName: 'pion_subagents' })],
      [[start(1)], { ...final(3), _pionLive: { ...target, revision: 3, backendId: 'replacement' } }]
    ] as const
    for (const [starts, event] of cases) {
      const tracker = createLiveToolSummaries()
      for (const item of starts) tracker.observe(item, selection)
      tracker.observe(event, selection)
      expect(JSON.stringify(wire(event))).not.toContain('_pionToolSummary')
    }
    const tracker = createLiveToolSummaries()
    tracker.observe(start(1), selection)
    const end = final(2)
    tracker.observe(end, { ...selection })
    expect(JSON.stringify(wire(end))).not.toContain('_pionToolSummary')
  })

  it('distinguishes an explicit empty output from absent or incomplete results', () => {
    for (const [result, text] of [[{ content: [] }, '无输出'], [undefined, undefined],
      [{ content: [], _pionLiveTruncatedFields: ['outputText'] }, '输出已省略']] as const) {
      const tracker = createLiveToolSummaries()
      tracker.observe(start(1), selection)
      const event = final(2, { result })
      tracker.observe(event, selection)
      const projected = wire(event) as { value: Record<string, unknown> }
      expect(projected.value._pionToolSummary).toBe(text)
    }
  })
})

it('keeps correlated history text independent of path, keyword and preview-size heuristics', () => {
  const read = (path: string, text: string) => historyToolSummary({ name: 'read', call: { arguments: { path } },
    result: { role: 'toolResult', isError: false, content: [{ type: 'text', text }] } }, '/work')
  const clean = read('notes.txt', '文 '.repeat(1200))?.output
  expect(clean?.omitted).toBe(false)
  expect(Buffer.byteLength(clean?.text ?? '')).toBeGreaterThan(2048)
  expect(read('notes.txt', 'innocent line\n'.repeat(200) + 'Authorization: Bearer sample-value')?.output?.text).toContain('Authorization: Bearer sample-value')
  for (const path of ['.env.local', 'config/auth.json', 'assets/logo.svg', '../notes.txt']) {
    expect(read(path, 'plain text')?.output?.text).toBe('plain text')
  }
})
