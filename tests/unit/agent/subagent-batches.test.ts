import { describe, expect, it } from 'vitest'
import { plannedSubagentBatch, projectSubagentBatchResult, type SubagentBatchTask } from '../../../src/shared/subagent-batches'

const args = { tasks: ['one', 'same', 'same', 'four'].map((name) => ({ name, task: 'PRIVATE INSTRUCTIONS' })) }
const planned = plannedSubagentBatch(args)!
const tasks: SubagentBatchTask[] = planned.tasks.map((task, i) => ({ ...task,
  status: (['completed', 'failed', 'aborted', 'running'] as const)[i], summary: `summary ${i}` }))
const payload = (rows = tasks) => ({ content: [{ type: 'text', text: 'same aggregate' }],
  details: { subagentBatch: { version: 1, tasks: rows } } })
describe('parent subagent display batches', () => {
  it('projects all indices in plan order, with complete summaries and no task bodies', () => {
    const tasks = Array.from({ length: 101 }, (_, index) => ({ name: `task-${index}`, task: 'private instruction' }))
    const planned = plannedSubagentBatch({ tasks })!
    expect(planned.tasks).toHaveLength(tasks.length)
    const rows = planned.tasks.map(task => ({ ...task, status: 'completed', summary: '界'.repeat(2049) }))
    const projected = projectSubagentBatchResult({ subagentBatch: { version: 1, tasks: [...rows].reverse() } }, planned, true)!
    expect(projected.tasks).toEqual(rows)
    expect(projectSubagentBatchResult({ subagentBatch: { version: 1, tasks: [...rows, rows[0]] } }, undefined, true)).toBeUndefined()
    expect(JSON.stringify(projected)).not.toContain('private instruction')
  })
  it('projects all four planned identities without instructions, even duplicate names', () => {
    expect(planned.tasks.map((task) => task.index)).toEqual([0, 1, 2, 3])
    expect(planned.tasks.every((task) => task.status === 'pending')).toBe(true)
    expect(JSON.stringify(planned)).not.toContain('PRIVATE')
    const result = projectSubagentBatchResult(payload([...tasks].reverse()).details, planned, false)!
    expect(result.tasks).toEqual(tasks)
    expect(result.tasks[1].status).toBe('failed')
    expect(result.tasks[2].status).toBe('aborted')
    expect(projectSubagentBatchResult(payload().details, result, false)).toBe(result)
  })

  it.each([
    { version: 2, tasks },
    { version: 1, tasks: [...tasks, ...tasks, tasks[0]] },
    { version: 1, tasks: tasks.slice(1) },
    { version: 1, tasks: tasks.map((task) => ({ ...task, index: 0 })) },
    { version: 1, tasks: tasks.map((task) => ({ ...task, name: 'x'.repeat(81) })) },
    { version: 1, tasks: tasks.map((task) => ({ ...task, name: 'wrong identity' })) },
    { version: 1, tasks: tasks.map((task) => ({ ...task, status: 'imaginary' })) },
    { version: 1, tasks: tasks.map((task) => ({ ...task, summary: { body: 'PRIVATE' } })) }
  ])('fails closed for malformed/mismatched metadata: %j', (subagentBatch) => {
    expect(projectSubagentBatchResult({ subagentBatch }, planned, false)).toBe(planned)
    const final = projectSubagentBatchResult({ subagentBatch }, planned, true)!
    expect(final.tasks.map((task) => task.status)).toEqual(['unknown', 'unknown', 'unknown', 'unknown'])
    expect(final.tasks.every((task) => task.summary === undefined)).toBe(true)
  })

  it('keeps SDK-valid whitespace names and long names without changing task identity', () => {
    const batch = plannedSubagentBatch({ tasks: [{ name: ' ' }, { name: 'same' }] })!
    expect(batch.tasks).toEqual([{ index: 0, name: ' ', status: 'pending' }, { index: 1, name: 'same', status: 'pending' }])
    expect(plannedSubagentBatch({ tasks: [{ name: '' }] })).toBeUndefined()
    expect(plannedSubagentBatch({ tasks: [{ name: ' '.repeat(100000) }] })?.tasks[0].name).toHaveLength(100000)
  })

  it('preserves Unicode summaries and only explicit truncation flags', () => {
    const summary = '界😀'.repeat(5000)
    const result = projectSubagentBatchResult({ subagentBatch: { version: 1,
      tasks: tasks.map((task, i) => ({ ...task, summary, summaryTruncated: i === 0, usage: { secret: true }, body: 'PRIVATE' })) } }, planned, true)!
    expect(result.tasks.map(task => task.summary)).toEqual(tasks.map(() => summary))
    expect(result.tasks.map(task => task.summaryTruncated)).toEqual([true, undefined, undefined, undefined])
    expect(JSON.stringify(result)).not.toMatch(/PRIVATE|usage|secret/)
  })

  it('uses ordered complete legacy finals, never completion-order partials', () => {
    const results = tasks.map((task) => ({ name: task.name,
      status: task.status === 'running' ? 'completed' : task.status, text: task.summary }))
    expect(projectSubagentBatchResult({ results: [...results].reverse() }, planned, false)).toBe(planned)
    const final = projectSubagentBatchResult({ results }, planned, true)!
    expect(final.tasks.map((task) => [task.index, task.status, task.summary])).toEqual([
      [0, 'completed', 'summary 0'], [1, 'failed', 'summary 1'], [2, 'aborted', 'summary 2'], [3, 'completed', 'summary 3']
    ])
    expect(projectSubagentBatchResult({ results: results.slice(1) }, planned, true)!.tasks.every((task) => task.status === 'unknown')).toBe(true)
    expect(projectSubagentBatchResult(undefined, planned, true)!.tasks.every((task) => task.status === 'unknown')).toBe(true)
  })

})
