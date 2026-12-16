import { describe, expect, it } from 'vitest'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { createLiveToolSummaries, historyToolSummary } from '../../../../src/host/native/conversation/tool-summary'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { projectAgentDisplay } from '../../../../src/main/agent/agent-bridge/display-projection'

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
  it('skips native tool arguments and image bytes before they can displace the public tail', () => {
    const id = 'long-'.repeat(210_000)
    const message = { role: 'assistant', content: [
      { type: 'toolCall', name: 'read', id, get arguments(): never { throw new Error('private arguments') } },
      { type: 'image', mimeType: 'image/png', get data(): never { throw new Error('private bytes') } },
      { type: 'toolCall', id: 'redacted', name: 'read', redacted: true, arguments: {} },
      { type: 'text', text: 'public tail' }
    ] }
    const projected = projectAgentDisplay({ type: 'message_end', message }, true)
    expect(projected.message).not.toHaveProperty('_pionLiveTruncatedFields')
    expect(wire(projected)).toMatchObject({ value: { message: { content: [
      { type: 'toolCall', id, name: 'read' }, { type: 'image', mimeType: 'image/png' },
      { type: '_pion_omitted' }, { type: 'text', text: 'public tail' }
    ] } } })
    const append = projectAgentDisplay({ type: 'entry_appended', entry: { type: 'message', message } }, true)
    expect(append.entry.message.content).toEqual(projected.message.content)
  })

  it('marks incomplete native tool evidence without marking complete assistant text', () => {
    const content = [{ type: 'text', text: 'body' }, ...Array(2100).fill({ type: 'toolCall', name: 'read', id: 'call' })]
    const event = projectAgentDisplay({ type: 'message_end', message: { role: 'assistant', content } }, true)
    expect(event.message).toMatchObject({ _pionLiveTruncatedFields: ['toolCalls', 'error', 'diff', 'outputText', 'subagentBatch'] })
  })

  it('uses one display tree budget for long keys and wide containers', () => {
    const key = 'field'.repeat(150)
    const details = { [key]: Array(5000).fill(1), structuredContent: 'private' }
    const projected = projectAgentDisplay({ type: 'tool_execution_end', result: { details } })
    expect(projected.result.details).toEqual({ [key]: details[key] })
    expect(projected.result).not.toHaveProperty('_pionLiveTruncatedFields')
  })

  it('attaches only the selected start’s public parameters and retains genuine text alongside images', () => {
    const tracker = createLiveToolSummaries()
    const begin = start(1, { toolName: 'grep', args: { path: 'src', pattern: 'Window', glob: '*.rs', context: 2,
      env: { PRIVATE: 'drop-me' } }, _pionToolInput: { path: 'forged' } })
    tracker.observe(begin, selection)
    expect(wire(begin)).toMatchObject({ value: { _pionToolInput: { version: 1, path: 'src',
      parameters: '匹配 · Window · 文件 · *.rs · 上下文行数 2' } } })
    expect(JSON.stringify(wire(begin))).not.toMatch(/drop-me|forged|args/)
    expect(JSON.stringify(wire({ ...begin }))).not.toContain('_pionToolInput')
    const end = final(2, { toolName: 'grep', result: { content: [
      { type: 'text', text: 'line 8' }, { type: 'image', data: 'drop-me' }
    ], details: { timing: 35 } } })
    tracker.observe(end, selection)
    expect(wire(end)).toMatchObject({ value: { _pionToolOutput: { text: 'line 8', omitted: false } } })
    expect(JSON.stringify(wire(end))).not.toContain('drop-me')
    for (const [i, args] of [{ path: '.env' }, { path: 'hidden', private: true }, { path: 'redacted', redacted: true }].entries()) {
      const event = start(i + 3, { toolCallId: 'id' + i, args })
      tracker.observe(event, selection)
      expect(JSON.stringify(wire(event))).not.toContain('_pionToolInput')
    }
  })

  it('shows the selected question and only its confirmed answer, without replaying the dialog', () => {
    const tracker = createLiveToolSummaries()
    const toolName = 'oneiron_ask_user'
    const question = '要用哪个平台？'
    const answer = 'Linux\n保留 **原文** 🙂'
    const begin = start(1, { toolName, args: { question: '  ' + question, options: ['未选项', '其他'] } })
    tracker.observe(begin, selection)
    expect(wire(begin)).toMatchObject({ value: { _pionToolInput: { version: 1, parameters: question } } })
    expect(JSON.stringify(wire(begin))).not.toContain('未选项')
    const end = final(2, { toolName, isError: false, result: {
      content: [{ type: 'text', text: JSON.stringify({ question, answer, truncated: false }) }],
      details: { question, status: 'answered', answer, truncated: false, internal: 'drop-me' }
    } })
    tracker.observe(end, selection)
    expect(wire(end)).toMatchObject({ value: { _pionToolOutput: { version: 1, text: answer, omitted: false } } })
    expect(JSON.stringify(wire(end))).not.toMatch(/drop-me|details|要用哪个平台/)
    expect(JSON.stringify(wire({ ...end }))).not.toContain('_pionToolOutput')
  })

  it('keeps cancelled, failed, private and unpaired questions free of answer text', () => {
    const toolName = 'oneiron_ask_user'
    for (const status of ['cancelled', 'aborted', 'unavailable', 'failed', 'private', 'unpaired']) {
      const tracker = createLiveToolSummaries()
      if (status !== 'unpaired') tracker.observe(start(1, { toolName, args: { question: '选哪个？' } }), selection)
      const end = final(2, { toolName, isError: status === 'failed', result: {
        content: [{ type: 'text', text: 'hidden', redacted: status === 'private' }],
        details: { status: ['failed', 'private', 'unpaired'].includes(status) ? 'answered' : status, answer: 'hidden' }
      } })
      tracker.observe(end, selection)
      expect(JSON.stringify(wire(end))).not.toMatch(/hidden|_pionToolOutput/)
    }
  })

  it('accepts string results and only flags real SDK truncation', () => {
    const project = (details: object) => historyToolSummary({ name: 'edit', call: { arguments: { path: 'index.ts' } },
      result: { role: 'toolResult', isError: false, content: 'edited', details } }, '/work')?.output
    expect(project({ diff: 'private' })).toEqual({ version: 1, text: 'edited', omitted: false })
    expect(project({ truncation: { truncated: true } })?.omitted).toBe(true)
  })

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
    const begin = start(1, { toolName: 'bash', args: { command: 'npm test' } })
    tracker.observe(begin, selection)
    expect(wire(begin)).toMatchObject({ value: { _pionToolInput: { parameters: '命令 · npm test' } } })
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
      [[start(1, { toolName: 'oneiron_subagents' })], final(3, { toolName: 'oneiron_subagents' })],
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
