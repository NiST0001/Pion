import { mkdir, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { emptyUsage } from '../../../../src/main/agent/subagents'
import { memoryBatch } from '../../../../src/main/bots/memory-batch'
import { createBotRuntime } from '../../../../src/main/bots/runtime'
import { botSettings, type BotOperation } from '../../../../src/shared/bots'
import { ONEIRON_TOOLS } from '../../../../src/shared/capabilities'
import { expect, it } from 'vitest'
import { SettingsManager, type ContextEvent } from '@earendil-works/pi-coding-agent'
import { botContext, botSessionSettings } from '../../../../src/main/bots/context'

const user = (content: string) => ({ role: 'user' as const, content, timestamp: 1 })

it('keeps the Bot window free of summaries without changing worker or project compaction', () => {
  const settings = SettingsManager.inMemory({ compaction: { enabled: true } })
  const bot = botSessionSettings(settings)
  expect(bot.getCompactionSettings().enabled).toBe(false)
  expect(settings.getCompactionSettings().enabled).toBe(true)
  const messages: ContextEvent['messages'] = [
    { role: 'system', content: 'rules', timestamp: 0 },
    ...Array.from({ length: 35 }, (_, i) => user(String(i))),
    { role: 'compactionSummary', summary: 'old', timestamp: 1, tokensBefore: 100 },
    { role: 'branchSummary', summary: 'branch', timestamp: 1, fromId: null }
  ]
  expect(botContext(messages)).toEqual([messages[0], ...messages.slice(4, 36)])
  expect(messages).toHaveLength(38)
  const answer: ContextEvent['messages'][number] = { role: 'assistant', api: 'openai-completions', provider: 'test',
    model: 'test', content: [], usage: emptyUsage(), timestamp: 1, stopReason: 'stop' }
  const turns = [user('old'), answer, user('keep'), answer, user('latest')]
  expect(botContext(turns, { contextTurns: 2, contextTokens: 128_000 })).toEqual(turns.slice(2))
})

it('drops an oversized previous turn but retains the current user and live tools', () => {
  const long = user('x'.repeat(80000))
  const result = { role: 'toolResult', toolCallId: 'a', toolName: 'read', content: [], isError: false, timestamp: 2 } as const
  expect(botContext([long, user('now')], { contextTurns: 32, contextTokens: 16_000 })).toEqual([user('now')])
  expect(botContext([user('before'), long, { ...result, content: [] }], { contextTurns: 32, contextTokens: 16_000 })).toEqual([long, result])
})

async function round(mode: 'direct' | 'cognition', search: boolean,
  options: { count?: number; interval?: number; budget?: number; auto?: boolean; request?: boolean; aborted?: boolean; change?: boolean; noEmbedding?: boolean } = {}) {
  const home = await mkdtemp(join(tmpdir(), 'bot-turn-'))
  try {
    await mkdir(join(home, 'runtime'))
    const model = { provider: 'fixture', id: 'example' }
    const settings = botSettings(mode)
    settings.contextTurns = options.interval ?? settings.contextTurns
    settings.contextTokens = options.budget ?? settings.contextTokens
    if (mode === 'direct') settings.memoryProfile.model = model
    if (options.auto !== undefined) settings.autoMemory = options.auto
    const bot = { model, settings, cwd: home, tools: [], embedding: options.noEmbedding ? null : {}, projects: [] }
    const calls: BotOperation[] = []
    const hooks: Record<string, (...args: any[]) => any> = {}
    const stages: Record<string, any> = {}
    const runtime = await createBotRuntime(async op => {
      calls.push(op)
      if (op.action === 'profile') return bot
      if (op.action === 'retain') return { meter: [] }
      if (op.action === 'recall') return [{ id: 'match', revision: 1 }]
    }, join(home, 'sessions', 'bot.jsonl'), () => ({ model, getActiveToolNames: () => [] } as any), () => ({ getModel: () => model } as any),
    async task => {
      stages[task.name] = JSON.parse(task.task)
      if (task.name === 'understanding' && search) {
        const tool = runtime.tools.find(t => t.name === ONEIRON_TOOLS.memorySearch)!
        await tool.execute('search', { query: 'specific' }, undefined, undefined, {} as any)
      }
      const text = task.name === 'memory' ? JSON.stringify(options.change
        ? [{ operation: 'remember', content: '喜欢蓝色', confidence: 95, weight: 80 }] : []) : 'ok'
      return { name: task.name, status: 'completed', text }
    }, home, [], () => true)
    await runtime.extension({ on: (key: string, fn: any) => { hooks[key] = fn },
      getActiveTools: () => [], setActiveTools: () => {} } as any)
    const branch: { id: string; type: string; message: unknown }[] = []
    const ctx = { abort: () => {}, sessionManager: { getBranch: () => branch, getSessionId: () => 'sid',
      getLeafId: () => branch.at(-1)?.id ?? null }, ui: { notify: () => {} } }
    let projected
    for (let i = 1; i <= (options.count ?? 1); i++) {
      await hooks.before_agent_start!({ messageType: 'user', prompt: 'hello' }, ctx)
      projected = hooks.context!({ messages: [user('hello')] })
      if (options.request) {
        const tool = runtime.tools.find(t => t.name === ONEIRON_TOOLS.memoryRequest)!
        await tool.execute('request', { task: '记下偏好' }, undefined, undefined, {} as any)
      }
      branch.push({ type: 'message', id: 'u' + i, message: user('我喜欢蓝色') },
        { type: 'message', id: 'a' + i, message: { role: 'assistant', content: [], stopReason: 'stop', usage: emptyUsage() } })
      await hooks.agent_settled!({ aborted: options.aborted }, ctx)
    }
    await hooks.session_shutdown!()
    return { calls, stages, projected }
  } finally { await rm(home, { recursive: true, force: true }) }
}

it('recalls before understanding and shares additional searches with decision and action', async () => {
  const plain = await round('cognition', false)
  expect(plain.calls.filter(c => c.action === 'recall')).toEqual([{ action: 'recall', query: 'hello' }])
  const { calls, stages, projected } = await round('cognition', true)
  expect(calls.filter(c => c.action === 'recall')).toEqual([{ action: 'recall', query: 'hello' }, { action: 'recall', query: 'specific' }])
  expect(stages.understanding.memorySearchResults).toMatchObject([{ id: 'match' }])
  expect(stages.decision.memorySearchResults).toMatchObject([{ id: 'match' }])
  expect(projected.messages[0].content).toContain('match')
  expect((await round('direct', false)).calls.filter(c => c.action === 'recall')).toEqual([{ action: 'recall', query: 'hello' }])
})

it('runs one optional post-turn review, commits only changes and keeps manual requests', async () => {
  const run = (options: Parameters<typeof round>[2]) => round('cognition', false, { interval: 1, ...options })
  expect((await run({ auto: false })).stages.memory).toBeUndefined()
  expect(botSettings('cognition').autoMemory).toBe(true)
  expect((await run({ auto: false, request: true })).stages.memory.tasks).toEqual(['记下偏好'])
  expect((await run({ auto: true, aborted: true })).stages.memory).toBeUndefined()
  expect((await run({ auto: true, noEmbedding: true })).stages.memory).toBeUndefined()
  const empty = await run({ auto: true })
  expect(empty.stages.memory.turn[0].text).toBe('我喜欢蓝色')
  expect(empty.calls.some(c => c.action === 'commit')).toBe(false)
  const saved = await run({ auto: true, change: true })
  expect(saved.calls.filter(c => c.action === 'commit')).toMatchObject([{ changes: [{ content: '喜欢蓝色' }] }])
})

it.each(['direct', 'cognition'] as const)('batches %s at the configured turn count and extracts evicted turns early', async mode => {
  const run = async (count: number, budget?: number) => {
    const { calls, stages } = await round(mode, false, { count, interval: 3, budget })
    return mode === 'direct' ? calls.filter(c => c.action === 'retain').map(c => c.entries.map(e => e.id))
      : calls.filter(c => c.action === 'activity' && c.run.role === 'memory' && c.run.status === 'completed')
        .map(() => stages.memory.turn.map((e: { id: string }) => e.id))
  }
  expect(await run(2)).toEqual([])
  expect(await run(3)).toEqual([['u1', 'a1', 'u2', 'a2', 'u3', 'a3']])
  expect(await run(2, 1)).toEqual([['u1', 'a1']])
})

it('resumes pending SDK IDs across restarts and avoids counting an early prefix twice', async () => {
  const root = await mkdtemp(join(tmpdir(), 'memory-batch-'))
  try {
    const path = join(root, 'progress.json')
    const branch = ['1', '2', '3'].map(id => ({ id, type: 'message' as const, parentId: null, timestamp: '',
      message: user(id) }))
    const seen: string[][] = []
    for (const entry of branch) {
      const turn = [{ id: entry.id, role: 'user' as const, text: entry.id, parentId: null }]
      await memoryBatch(path)('sid', branch, entry.id === '1' ? 0 : 1, 3,
        async entries => { seen.push(entries.map(e => e.id)) }, turn)
    }
    expect(seen).toEqual([['1'], ['2', '3']])
  } finally { await rm(root, { recursive: true, force: true }) }
})
