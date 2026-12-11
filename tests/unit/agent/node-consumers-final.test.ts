import { expect, it, vi } from 'vitest'
import type { ExtensionAPI, ExtensionToolContext } from '@earendil-works/pi-coding-agent'

vi.mock('@earendil-works/pi-coding-agent', () => ({
  defineTool: (tool: unknown) => tool,
  createAgentSession: vi.fn(() => { throw new Error('No SDK runtime in consumer tests') }),
  DefaultResourceLoader: class {}, SessionManager: {}, SettingsManager: {}
}))

import { createSubagentControl } from '../../../src/main/agent/subagents'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../../src/shared/subagents'

it('executes the explicit user concurrency above the old cap with complete batch summaries', async () => {
  const text = '完整摘要'.repeat(700)
  const run = vi.fn(async (task: { name: string }) => ({ name: task.name, status: 'completed' as const, text }))
  const control = createSubagentControl(run, () => ({ ...DEFAULT_SUBAGENT_SETTINGS, maxParallel: 102 }))
  const tasks = Array.from({ length: 102 }, (_, index) => ({ name: `worker-${index}`, task: 'mock work' }))
  const ctx = {} as ExtensionToolContext
  const result = await control.tool.execute('mock-batch', { tasks }, undefined, undefined, ctx)
  expect(run).toHaveBeenCalledTimes(102)
  expect(result.details).toMatchObject({ subagentBatch: { tasks: tasks.map((task, index) => ({
    index, name: task.name, status: 'completed', summary: text, summaryTruncated: false
  })) } })
  await expect(control.tool.execute('above-user-limit', { tasks: [...tasks, tasks[0]] }, undefined, undefined, ctx))
    .rejects.toThrow('每批最多 102')
  expect(run).toHaveBeenCalledTimes(102)
})

it('keeps the complete available model guidance without starting a child runtime', async () => {
  const catalog = Array.from({ length: 4100 }, (_, index) => ({ provider: 'fixture', id: `model-${index}` }))
  const control = createSubagentControl(vi.fn(), () => ({ ...DEFAULT_SUBAGENT_SETTINGS }), undefined, () => catalog)
  const handlers = new Map<string, (...args: any[]) => any>()
  let active = ['read', 'bash']
  control.extension({
    on: (event: string, handler: (...args: any[]) => any) => handlers.set(event, handler),
    getActiveTools: () => active, setActiveTools: (tools: string[]) => { active = tools },
    registerCommand: vi.fn(), appendEntry: vi.fn()
  } as unknown as ExtensionAPI)
  handlers.get('session_start')!()
  const result = await handlers.get('before_agent_start')!({ systemPrompt: 'fixture' }, { sessionManager: { getBranch: () => [] } })
  expect(result.systemPrompt).toContain(JSON.stringify(catalog.at(-1)))
  expect(result.systemPrompt).toContain('only for an explicit user choice')
})
