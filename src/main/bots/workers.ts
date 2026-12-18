import { ONEIRON_TOOLS } from '../../shared/capabilities'
import { randomUUID } from 'node:crypto'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { defineTool, SessionManager, type ModelRuntime } from '@earendil-works/pi-coding-agent'
import { contentText, getSupportedThinkingLevels, type Usage } from '@earendil-works/pi-ai'
import { Type } from 'typebox'
import { SUBAGENT_THINKING_LEVELS } from '../../shared/subagents'
import type { Bot, BotRun, RoleProfile } from '../../shared/bots'
import { writeAtomicJson } from '../atomic-json-file'
import { readRuntimeSubagentSettings, type createSubagentRunner, type SubagentResult } from '../agent/subagents'
import { readJson } from './repository'
import { registerLocalModels } from './local-models'
import { botThinkingLevel } from '../../shared/bots'
import type { BotPaths } from './storage-layout'

interface Worker extends RoleProfile { path?: string; ended?: boolean; runId?: string }
interface Run { controller: AbortController; work: Promise<SubagentResult> }

export function managedSessions(paths: BotPaths, profile: () => Bot, models: () => ModelRuntime,
  run: ReturnType<typeof createSubagentRunner>, preparePlugins: () => Promise<string>,
  start: (details: Omit<BotRun, 'started' | 'status'>) => ReturnType<typeof import('./runtime').trackRun>) {
  const file = join(paths.runtime, 'work-sessions.json')
  const active = new Map<string, Run>()
  const results: { session: string; status: string; text: string }[] = []
  const latest = new Map<string, SubagentResult>()
  let saved: Record<string, Worker>
  let onUsage: (usage: { provider: string; model: string; usage: Usage }) => void
  let writing = Promise.resolve()
  const save = () => writing = writing.catch(() => {}).then(() => writeAtomicJson(file, saved))
  const result = (value: object) => ({ content: [{ type: 'text' as const, text: JSON.stringify(value) }], details: {} })
  async function beginTurn() {
    results.length = 0
    saved ??= await readJson(file, {})
  }
  const tool = defineTool({
    name: ONEIRON_TOOLS.sessions, label: '工作代理',
    // Keep the inherited coding tools callable by the worker while presenting
    // only orchestration tools to the action model.
    prepareLoadout: ({ declared }) => ({ hiddenDeclarations: declared.map(t => t.name)
      .filter(name => name !== ONEIRON_TOOLS.sessions && name !== ONEIRON_TOOLS.memoryRequest) }),
    description: 'Manage persistent coding workers. create accepts an initial message, send continues a session, result waits for its answer, stop cancels and end retires it. Collect results before replying. models lists choices in auto mode.',
    parameters: Type.Object({ operation: Type.Union(['list','models','create','send','result','stop','end'].map(s => Type.Literal(s))),
      session: Type.Optional(Type.String()), message: Type.Optional(Type.String()),
      model: Type.Optional(Type.Object({ provider: Type.String(), id: Type.String() })),
      thinkingLevel: Type.Optional(Type.Union(SUBAGENT_THINKING_LEVELS.map(level => Type.Literal(level)))) }),
    async execute(_id, input, signal) {
      const { operation: action, message } = input, bot = profile(), config = bot.settings.workerProfile
      if (action === 'list') return result({ sessions: Object.entries(saved).filter(([, w]) => !w.ended)
        .map(([session, w]) => ({ session, model: w.model, thinkingLevel: w.thinkingLevel, running: active.has(session) })) })
      if (action === 'models') return result({ models: config.mode === 'auto'
        ? models().getAvailableSnapshot().map(model => ({ provider: model.provider, id: model.id, thinkingLevels: getSupportedThinkingLevels(model) }))
        : [config.model ?? bot.model] })
      const id = action === 'create' ? randomUUID() : input.session!
      if (action === 'create') {
        saved[id] = { model: (config.mode === 'auto' ? input.model : config.model) ?? bot.model,
          thinkingLevel: config.mode === 'auto' ? input.thinkingLevel ?? null : botThinkingLevel(bot.settings, 'worker') }
        await save()
        if (!message) return result({ session: id, status: 'idle' })
      }
      const worker = saved[id]
      if (!worker || worker.ended) throw new Error('工作会话已结束或不存在')
      const pending = active.get(id)
      if (action === 'stop' || action === 'end') {
        pending?.controller.abort()
        await pending?.work
        if (action === 'end') { worker.ended = true; await save() }
        return result({ session: id, status: action === 'end' ? 'closed' : 'idle' })
      }
      if (action === 'result') {
        const abort = () => pending?.controller.abort()
        signal?.addEventListener('abort', abort, { once: true })
        try {
          const reply = pending ? await pending.work : latest.get(id)
          if (reply) return result({ session: id, status: 'settled', runId: worker.runId, state: reply.status, output: reply.text })
          const last = worker.path && SessionManager.open(worker.path).getBranch().findLast(e => e.type === 'message' && e.message.role === 'assistant')
          return result(last && last.type === 'message' && last.message.role === 'assistant'
            ? { session: id, status: 'settled', runId: worker.runId, state: last.message.stopReason === 'stop' ? 'completed' : last.message.stopReason,
                output: last.message.errorMessage || contentText(last.message.content) }
            : { session: id, status: 'idle' })
        } finally { signal?.removeEventListener('abort', abort) }
      }
      if (pending) throw new Error('工作会话正在运行')
      if (!message) throw new Error('请提供工作内容')
      const controller = new AbortController()
      worker.runId = randomUUID()
      const { done, progress } = start({ role: 'worker', task: message, session: id, runId: worker.runId, model: worker.model, thinkingLevel: worker.thinkingLevel })
      const work = (async () => {
        const dir = join(paths.sessions, 'work', id)
        await mkdir(dir, { recursive: true })
        const manager = worker.path ? SessionManager.open(worker.path, dir) : SessionManager.create(bot.cwd, dir)
        const settings = await readRuntimeSubagentSettings()
        await registerLocalModels(models(), [worker.model])
        const model = worker.model && models().getModel(worker.model.provider, worker.model.id)
        if (model) worker.thinkingLevel ??= getSupportedThinkingLevels(model)[0]
        const reply = await run({ name: id, task: message, model: worker.model, workerSession: manager,
          workerPrompt: `Bot coding workspace: ${bot.cwd}. Personal toolbox: ${join(paths.files, 'tools')}. Linked projects: ${JSON.stringify(bot.projects)}. Follow the assigned task and report the result.`,
          workerPlugins: await preparePlugins() }, controller.signal,
          progress, { ...settings, defaultThinkingLevel: worker.thinkingLevel })
        if (reply.usage && worker.model) onUsage({ provider: worker.model.provider, model: worker.model.id, usage: reply.usage })
        if (manager.getBranch().some(entry => entry.type === 'message')) worker.path = manager.getSessionFile()
        await save()
        return reply
      })().catch((error): SubagentResult => ({ name: id, status: 'failed', text: String(error) }))
      active.set(id, { controller, work })
      void work.then(reply => {
        done(reply.status, reply.usage ? [reply.usage] : [], reply.status === 'failed' ? reply.text : undefined,
          reply.status === 'completed' ? reply.text : undefined)
        active.delete(id)
        latest.set(id, reply)
        results.push({ session: id, status: reply.status, text: reply.text })
      })
      return result({ session: id, status: 'submitted', runId: worker.runId })
    }
  })
  return { tool, results, beginTurn,
    setUsageSink(sink: typeof onUsage) { onUsage = sink },
    async close() {
      const runs = [...active.values()]
      for (const entry of runs) entry.controller.abort()
      await Promise.allSettled(runs.map(entry => entry.work))
      await writing
    }
  }
}
