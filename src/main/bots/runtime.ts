import { ONEIRON_TOOLS } from '../../shared/capabilities'
import { dirname, join } from 'node:path'
import { contentText, clampThinkingLevel, getSupportedThinkingLevels, type AssistantMessage, type ImageContent, type Usage } from '@earendil-works/pi-ai'
import { defineTool, type AgentSession, type ExtensionContext, type ExtensionFactory, type ModelRuntime } from '@earendil-works/pi-coding-agent'
import { Type } from 'typebox'
import { botThinkingLevel } from '../../shared/bots'
import type { Bot, BotChannel, BotModel, BotRun, BotTurnEntry, Fact, MemoryChange, Stage } from '../../shared/bots'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../shared/subagents'
import { writeAtomicJson } from '../atomic-json-file'
import { emptyUsage, type createSubagentRunner, type SubagentResult } from '../agent/subagents'
import { sessionMode } from '../agent/wire'
import { dailyDelay, localDay } from '../memory/maintenance'
import { botContext, windowStart } from './context'
import { memoryBatch } from './memory-batch'
import { dialogueEntry } from './dialogue'
import { botStoragePaths } from './storage-layout'
import { AUTO_MEMORY_INSTRUCTIONS, BOT_COGNITION_MEMORY_RESPONSIBILITY, responsibilities } from './prompts'
import { botReflectionIdleDelay } from './cognition-reflection-schedule'
import { botState, structured } from './reflection'
import { managedSessions } from './workers'
import { registerLocalModels } from './local-models'
import { pluginDispatcher } from './plugins'

const coding = new Set(['read', 'grep', 'find', 'ls', 'write', 'edit', 'bash', 'powershell'])
function turnEntries(ctx: ExtensionContext, after?: string | null) {
  const branch = ctx.sessionManager.getBranch()
  return after ? branch.slice(branch.findIndex(e => e.id === after) + 1) : branch
}
function dialogue(entries: ReturnType<typeof turnEntries>) {
  return entries.flatMap(entry => {
    const turn = dialogueEntry(entry)
    return turn && entry.type === 'message' ? [{ ...turn, time: entry.message.timestamp }] : []
  })
}

export function trackRun(call: BotChannel, details: Omit<BotRun, 'started' | 'status'>) {
  const run: BotRun = { ...details, started: Date.now(), status: 'running' }
  const publish = () => { void call({ action: 'activity', run: { ...run } }).catch(() => {}) }
  publish()
  return {
    progress(label: string) {
      run.tools = [...(run.tools ?? []), { at: Date.now(), label }]
      publish()
    },
    done(status: BotRun['status'], samples: Usage[] = [], error?: string, output?: string) {
      if (samples.length) {
        const usage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }
        let tokens = 0
        for (const item of samples) {
          usage.input += item.input
          usage.output += item.output
          usage.cacheRead += item.cacheRead
          usage.cacheWrite += item.cacheWrite
          tokens += item.totalTokens
        }
        Object.assign(run, { tokens, usage })
      }
      Object.assign(run, { status, ended: Date.now(), error, output })
      publish()
    }
  }
}

export async function createBotRuntime(call: BotChannel, sessionPath: string, session: () => AgentSession, models: () => ModelRuntime,
  runChild: ReturnType<typeof createSubagentRunner>, agentDir: string, extensions: string[], enabled: (name: string) => boolean) {
  const paths = botStoragePaths(dirname(dirname(sessionPath)))
  const file = (name: string) => join(paths.runtime, name + '.json')
  const profile = async () => await call({ action: 'profile' }) as Bot
  let bot = await profile()
  const cognitive = bot.settings.mode === 'cognition'
  const state = botState(paths.runtime, call)
  const actionModel = () => bot.settings.models.action ?? bot.model
  const register = (runtime: ModelRuntime) => registerLocalModels(runtime, [bot.model, ...Object.values(bot.settings.models),
    bot.settings.memoryProfile.model, bot.settings.workerProfile.model])
  const select = (runtime: ModelRuntime, { provider, id }: BotModel) => {
    const model = runtime.getModel(provider, id)
    if (!model) throw new Error(`找不到模型 ${provider}/${id}`)
    return model
  }
  const plugins = pluginDispatcher(bot.cwd, agentDir, extensions, enabled)
  const preparePlugins = () => session().getActiveToolNames().includes(plugins.tool.name)
    ? plugins.prepare(bot.pluginIds) : Promise.resolve('')
  const start = (details: Omit<BotRun, 'started' | 'status'>) => trackRun(call, details)
  const workers = managedSessions(paths, () => bot, models, runChild, preparePlugins, start)
  const tasks: string[] = [], memories: Fact[] = []
  const recall = async (query: string) => {
    const found = await call({ action: 'recall', query }) as Fact[]
    for (const item of found) if (!memories.some(m => m.id === item.id)) memories.push(item)
    return found
  }
  const search = defineTool({ name: ONEIRON_TOOLS.memorySearch, label: '查找心智记忆',
    description: '查找与问题相关的长期记忆，返回内容、权重、置信度和记忆 ID。',
    parameters: Type.Object({ query: Type.String() }), async execute(_id, { query }) {
      const items = bot.embedding ? await recall(query) : []
      return { content: [{ type: 'text' as const, text: JSON.stringify(items) }], details: {} }
    } })
  const memoryTool = defineTool({ name: ONEIRON_TOOLS.memoryRequest, label: '整理心智记忆',
    prepareLoadout: () => bot.settings.autoMemory ? { hiddenDeclarations: [ONEIRON_TOOLS.memoryRequest] } : {},
    description: 'Request an independent memory task after the current response. Describe the facts to remember, refine or forget.',
    parameters: Type.Object({ task: Type.String() }), async execute(_id, { task }) {
      if (!bot.embedding) throw new Error('请先配置嵌入模型')
      tasks.push(task)
      return { content: [{ type: 'text' as const, text: '已登记本轮记忆任务。' }], details: {} }
    } })
  const extension: ExtensionFactory = pi => {
    let timer: NodeJS.Timeout | undefined
    let daily: Promise<void> | undefined, lastDay: number | undefined
    let review: Promise<void> | undefined, background: Promise<void> | undefined
    let controller = new AbortController()
    let input = ''
    let priorLeaf: string | null
    let foreground: AbortSignal | undefined
    let source: { understanding: string; decision: string } | undefined
    let codingTools: string[] | undefined
    let actionDone: ReturnType<typeof start> | undefined
    let answeredBy: SubagentResult['answeredBy']
    let previousModel = actionModel(), previousLevel = botThinkingLevel(bot.settings, 'action')

    // Each private stage has its own in-memory SDK session. Only the ordinary
    // understanding stage gets the parent's read tools; action keeps its SID.
    const stage = async (role: Stage | 'memory', systemPrompt: string, payload: object, read = false, images?: ImageContent[]) => {
      const settings = bot.settings, memory = settings.memoryProfile
      const model = (role === 'memory' ? memory.model : settings.models[role]) ?? bot.model
      const selected = select(models(), model)
      const requested = botThinkingLevel(settings, role)
      const level = requested ? clampThinkingLevel(selected, requested) : getSupportedThinkingLevels(selected)[0]
      const { done, progress } = start({ role, model, thinkingLevel: level, reflection: !foreground && role !== 'memory' })
      const result = await runChild({ name: role, model, task: JSON.stringify(payload), botStage: { systemPrompt, read, memory: role === 'memory', images } },
        foreground ?? controller.signal, progress, { ...DEFAULT_SUBAGENT_SETTINGS, defaultThinkingLevel: level }).catch(error => {
          done('failed', undefined, String(error))
          throw error
        })
      done(result.status, result.usage ? [result.usage] : [], result.status === 'failed' ? result.text : undefined,
        result.status === 'completed' ? result.text : undefined)
      if (role === 'action') answeredBy = result.answeredBy
      if (result.usage) pi.appendUsage({ kind: `bot_${role}`, provider: result.answeredBy?.provider ?? model.provider,
        model: result.answeredBy?.model ?? model.id, usage: result.usage })
      if (result.status !== 'completed') throw new Error(result.text)
      return result.text
    }
    const report = (ctx: ExtensionContext, e: unknown) => {
      const text = e instanceof Error ? e.message : String(e)
      ctx.ui.notify(text, 'error')
      return writeAtomicJson(file('last-error'), { text, time: Date.now() })
    }
    async function collect(entries?: BotTurnEntry[]) {
      const { done } = start({ role: entries ? 'retain' : 'daily', model: bot.settings.memoryProfile.model })
      const result = await call(entries ? { action: 'retain', entries } : { action: 'daily' }).catch(error => {
        done('failed', undefined, String(error))
        throw error
      }) as {
        meter: { provider: string; model: string; usage: Usage; kind?: string }[]; error?: string }
      done(result.error ? 'failed' : 'completed', result.meter.map(item => item.usage), result.error)
      for (const usage of result.meter) pi.appendUsage({ kind: entries ? 'bot_retain' : 'bot_daily', ...usage })
      if (result.error) throw new Error(result.error)
    }
    const batch = memoryBatch(file('memory-batch'))
    const automatic = () => bot.embedding && (cognitive ? bot.settings.autoMemory : bot.settings.memoryProfile.model)
    async function refine(turn: BotTurnEntry[], auto: boolean) {
      const instructions = auto ? BOT_COGNITION_MEMORY_RESPONSIBILITY + '\n' + AUTO_MEMORY_INSTRUCTIONS
        : BOT_COGNITION_MEMORY_RESPONSIBILITY
      const evidence = auto ? { turn } : { tasks, turn, source, memories, work: workers.results }
      const raw = await stage('memory', instructions, { ...evidence,
        outputFormat: 'JSON 数组，每项为 {operation: remember | update | forget, id: 已有记忆ID, content: 正文, weight: 0到100整数（forget 时降低权重）, confidence: 0到100整数}。' })
      const changes = structured<MemoryChange[]>(raw)
      if (!Array.isArray(changes)) throw new Error('记忆代理未给出可用的修改列表')
      if (changes.length) await call({ action: 'commit', changes })
    }
    const extract = (entries: BotTurnEntry[]) => cognitive ? refine(entries, true) : collect(entries)
    function scheduleDaily(ctx: ExtensionContext) {
      clearTimeout(timer)
      const delay = dailyDelay(bot, lastDay)
      if (delay === undefined || !ctx.sessionManager.getBranch().some(e => e.type === 'message' && e.message.role === 'user')) return
      timer = setTimeout(() => {
        if (!ctx.isIdle() || controller.signal.aborted) return
        lastDay = localDay()
        daily = collect().catch(error => report(ctx, error)).finally(() => { daily = undefined })
        scheduleDaily(ctx)
      }, delay)
      timer.unref()
    }
    if (!cognitive) pi.on('session_start', (_, ctx) => scheduleDaily(ctx))

    async function reflect(ctx: ExtensionContext) {
      bot = await profile()
      if (!bot.settings.reflection || !bot.embedding) { clearTimeout(timer); return }
      await register(models())
      await state.review(stage, bot.settings.reflection === 'proactive', text => {
        // The private action already reported its usage. Publish only its final
        // words in the permanent SDK branch, then notify the mounted reader.
        const action = session()
        const message: AssistantMessage = { role: 'assistant', ...answeredBy!, timestamp: Date.now(),
          content: [{ type: 'text', text }], stopReason: 'stop', usage: emptyUsage() }
        const entryId = action.sessionManager.appendMessage(message)
        action.agent.state.messages = [...action.agent.state.messages, message]
        pi.appendEntry('pion-bot-reflection', { entryId })
      }, () => ctx.isIdle() && !controller.signal.aborted)
    }
    function idle(ctx: ExtensionContext) {
      if (!cognitive || !bot.settings.reflection || !bot.embedding) return
      timer = setTimeout(() => {
        if (!ctx.isIdle()) return
        idle(ctx)
        if (!review && !background) review = reflect(ctx).catch(error => {
          if (!controller.signal.aborted) return report(ctx, error)
        }).finally(() => { review = undefined })
      }, botReflectionIdleDelay())
      timer.unref()
    }
    workers.setUsageSink(usage => pi.appendUsage({ kind: 'bot_worker', ...usage }))
    // Augment only the SDK's per-request projection. The user's stored message
    // and the next turn's context stay free of prior rules and recalled facts.
    pi.on('session_before_compact', () => ({ cancel: true }))
    pi.on('context', event => {
      const messages = botContext(event.messages, bot.settings)
      const index = messages.findLastIndex(m => m.role === 'user')
      const user = messages[index]
      if (input && user?.role === 'user') {
        messages[index] = { ...user, content: typeof user.content === 'string' ? `${input}\n\n${user.content}`
          : [{ type: 'text', text: input }, ...user.content] }
      }
      return { messages }
    })
    pi.on('before_agent_start', async (event, ctx) => {
      if (event.messageType !== 'user') return
      clearTimeout(timer)
      if (review && !background) controller.abort()
      if (daily) await call({ action: 'pauseDaily' })
      await Promise.all([review, background, daily])
      controller = new AbortController()
      input = ''
      tasks.length = memories.length = 0
      source = undefined
      priorLeaf = ctx.sessionManager.getLeafId()
      foreground = ctx.signal ? AbortSignal.any([ctx.signal, controller.signal]) : controller.signal
      try {
        bot = await profile()
        if (cognitive) await workers.beginTurn()
        else await preparePlugins()
        await register(models())
        const model = actionModel(), level = botThinkingLevel(bot.settings, 'action')
        const changed = previousModel.provider !== model.provider || previousModel.id !== model.id
        if (changed && !await pi.setModel(select(models(), model))) throw new Error('智能体模型切换失败')
        if (level !== previousLevel || (changed && (cognitive || level))) {
          const settings = session().settingsManager
          pi.setThinkingLevel(level ?? (cognitive ? getSupportedThinkingLevels(select(models(), model))[0]
            : settings.getModelThinkingLevel(model.provider, model.id) ?? settings.getDefaultThinkingLevel() ?? 'medium'))
        }
        previousModel = model
        previousLevel = level
        const enabled = pi.getActiveTools()
        const branch = ctx.sessionManager.getBranch()
        const planning = sessionMode(branch) === 'plan'
        const active = enabled.filter(name => coding.has(name))
        if (!planning) codingTools ??= active
        const available = planning ? active : codingTools ?? active
        pi.setActiveTools([...enabled.filter(name => !coding.has(name)), ...available.filter(name => bot.tools.includes(name))])
        const firstRecent = windowStart(branch, entry => entry.type === 'message' ? entry.message : undefined, bot.settings, {
          role: 'user', content: [{ type: 'text', text: event.prompt }, ...event.images ?? []], timestamp: Date.now()
        })
        if (automatic()) {
          await batch(ctx.sessionManager.getSessionId(), branch, firstRecent, bot.settings.contextTurns, extract)
            .catch(error => report(ctx, error))
          // Memory-agent lookups belong to the evicted batch, not the new prompt.
          memories.length = 0
        }
        if (bot.embedding && event.prompt) await recall(event.prompt)
        const identity = { name: bot.name, instructions: bot.instructions, rules: bot.rule, projects: bot.projects }
        const beginAction = () => {
          const actual = session().model ?? model
          actionDone = start({ role: 'action', model: { provider: actual.provider, id: actual.id }, thinkingLevel: session().thinkingLevel })
        }
        if (!cognitive) {
          beginAction()
          input = JSON.stringify({ rules: bot.rule, soul: bot.soul, projects: bot.projects, memories })
          return { systemPrompt: `${event.systemPrompt}\n${bot.instructions}\n个人工具箱：${join(paths.files, 'tools')}` }
        }
        const custom = bot.settings.customStages
        const get = (role: Stage) => custom.enabled ? custom.stages[role] : undefined
        const prompt = (role: Stage) => get(role)?.prompt.trim() || responsibilities[role]
        const round = { ...identity, currentTime: new Date(), recentDialogue: dialogue(branch.slice(firstRecent)), user: event.prompt,
          botState: await state.emotion(), memorySearchResults: memories, strategy: (await state.reflection()).strategy }
        const understanding = await stage('understanding', prompt('understanding'), { ...round, outputFormat: get('understanding')?.outputSchema }, true, event.images)
        const decision = await stage('decision', prompt('decision'), { ...round, understanding, personality: await state.personality(),
          outputFormat: get('decision')?.outputSchema || '自然语言；更新情绪时可返回含 botStateUpdate: {emotion, state} 的 JSON。' })
        const mood = structured<{ botStateUpdate?: { emotion?: string; state?: string } }>(decision)?.botStateUpdate
        if (mood) await state.saveMood(mood)
        source = { understanding, decision }
        await writeAtomicJson(file('cognition'), { ...source, time: Date.now(), recalled: memories.map(({ id, revision }) => ({ id, revision })) })
        input = JSON.stringify({ ...identity, ...source, memorySearchResults: memories, currentTime: new Date(), outputFormat: get('action')?.outputSchema })
        beginAction()
        return { systemPrompt: bot.settings.autoMemory && bot.embedding
          ? prompt('action') + '\n记忆代理按近期对话窗口批量提炼，无需申请。'
          : prompt('action') }
      } catch (error) { ctx.abort(); await report(ctx, error); throw error }
    })
    pi.on('tool_execution_start', event => { actionDone?.progress(`正在调用 ${event.toolName}`) })
    pi.on('agent_settled', async (event, ctx) => {
      await workers.close()
      const replies = actionDone ? turnEntries(ctx, priorLeaf).flatMap(e =>
        e.type === 'message' && e.message.role === 'assistant' ? [e.message] : []) : []
      const answer = replies.at(-1)
      if (actionDone) {
        actionDone.done(event.aborted || answer?.stopReason === 'aborted' ? 'aborted' : answer?.stopReason === 'stop' ? 'completed' : 'failed',
          replies.map(m => m.usage), answer?.errorMessage ?? (answer?.stopReason === 'length' ? '达到输出长度上限' : undefined),
          answer && contentText(answer.content))
        actionDone = undefined
      }
      const completed = !!input && !event.aborted && bot.embedding
      foreground = undefined
      input = ''
      if (!cognitive) scheduleDaily(ctx)
      if (!completed || answer?.stopReason !== 'stop') return
      idle(ctx)
      const history = dialogue(turnEntries(ctx, priorLeaf)), user = history.findIndex(m => m.role === 'user')
      if (user < 0) return
      const turn = history.slice(user)
      const finish = async () => {
        if (automatic()) {
          const branch = ctx.sessionManager.getBranch()
          const firstRecent = windowStart(branch, entry => entry.type === 'message' ? entry.message : undefined, bot.settings)
          if (await batch(ctx.sessionManager.getSessionId(), branch, firstRecent, bot.settings.contextTurns, extract, turn)) return
        } else if (cognitive && tasks.length) await refine(turn, false)
        // SOUL has its own UTC schedule, independent of the dialogue batch.
        if (!cognitive && bot.autoSoul) await collect([])
      }
      background = finish().catch(error => report(ctx, error)).finally(() => { background = undefined })
    })
    pi.on('session_shutdown', async () => {
      clearTimeout(timer)
      controller.abort()
      if (daily) await call({ action: 'pauseDaily' })
      await Promise.all([workers.close(), review, background, daily])
    })
  }
  return { extension, tools: cognitive ? [search, memoryTool, workers.tool, plugins.tool] : [plugins.tool],
    async selection(runtime: ModelRuntime) {
      await register(runtime)
      const model = select(runtime, actionModel())
      const level = botThinkingLevel(bot.settings, 'action')
      return { model, thinkingLevel: level ? clampThinkingLevel(model, level) : cognitive ? getSupportedThinkingLevels(model)[0] : undefined }
    }
  }
}
