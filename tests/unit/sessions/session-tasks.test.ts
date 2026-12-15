import { expect, it } from 'vitest'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import { sessionTasks } from '../../../src/main/agent/wire'
import { taskSnapshotFromResult } from '../../../src/shared/task-history'
import type { SessionTask } from '../../../src/shared/types'

const raw = [{ id: 1, subject: '检查任务状态', status: 'in_progress' }]
const tasks: SessionTask[] = [{ id: 1, title: '检查任务状态', status: 'in_progress', activeForm: undefined, description: undefined }]
const result = { content: [], details: { tasks: raw } }
function entry(id: string, parentId: string | null, message: Record<string, unknown>): SessionEntry {
  return { id, parentId, type: 'message', timestamp: '', message } as unknown as SessionEntry
}

it('rejects malformed or failed tool results without clearing a saved task snapshot', () => {
  for (const value of [{}, { details: { tasks: null } }, { details: { tasks: [{}] } }, { ...result, isError: true }]) {
    expect(taskSnapshotFromResult('oneiron_task', value)).toBeUndefined()
  }
  expect(taskSnapshotFromResult('bash', result)).toBeUndefined()
  expect(taskSnapshotFromResult('todo', result)).toEqual(tasks)
  expect(taskSnapshotFromResult('oneiron_task', { details: { tasks: [] } })).toEqual([])
})

it('reads tasks from the selected ancestry, including before a compaction/window boundary', () => {
  const entries = [
    entry('root', null, { role: 'user' }),
    entry('task', 'root', { role: 'toolResult', toolName: 'oneiron_task', ...result }),
    entry('other', 'root', { role: 'toolResult', toolName: 'oneiron_task', details: { tasks: [] } }),
    { id: 'compact', parentId: 'task', type: 'compaction', timestamp: '' } as SessionEntry,
    entry('tail', 'compact', { role: 'assistant', content: [] })
  ]
  expect(sessionTasks(entries, 'tail')).toEqual(tasks)
  expect(sessionTasks(entries, 'other')).toEqual([])
  expect(sessionTasks(entries, 'root')).toEqual([])
  expect(sessionTasks(entries, null)).toEqual([])
})

it('reads custom and legacy snapshots by selected ancestry, not physical file tail or current page', () => {
  const custom = (id: string, parentId: string, snapshot: unknown): SessionEntry => ({
    id, parentId, type: 'custom', timestamp: '', customType: 'pion-task-state',
    data: { native: 'pion', tasks: snapshot }
  } as SessionEntry)
  const entries = [
    entry('legacy', null, { role: 'toolResult', toolName: 'todo', ...result }),
    custom('clear', 'legacy', []),
    custom('abandoned', 'legacy', raw),
    custom('bad', 'clear', [{ id: 1, subject: 'Malformed', status: 'unknown' }]),
    entry('tail', 'bad', { role: 'assistant', content: [] })
  ]
  expect(sessionTasks(entries, 'tail')).toEqual([])
  expect(sessionTasks(entries, 'abandoned')).toEqual(tasks)
  expect(sessionTasks(entries, 'legacy')).toEqual(tasks)
})

it('skips malformed snapshots without looping on damaged ancestry', () => {
  const entries = [
    entry('task', null, { role: 'toolResult', toolName: 'todo', ...result }),
    entry('bad', 'task', { role: 'toolResult', toolName: 'oneiron_task', details: { tasks: [{}] } })
  ]
  expect(sessionTasks(entries, 'bad')).toEqual(tasks)
  expect(sessionTasks([entry('cycle', 'cycle', { role: 'assistant' })], 'cycle')).toEqual([])
})
