import { randomUUID } from 'node:crypto'
import { mkdir, readdir, realpath } from 'node:fs/promises'
import { join } from 'node:path'
import { botThinkingLevel, type Bot, type BotChannel, type BotDraft, type BotRun, type RoleProfile } from '../../shared/bots'
import { writeAtomicJson } from '../atomic-json-file'
import { PostgresRuntime } from '../postgres/runtime'
import { BotRepository, readJson, type BotSummary, type Identity } from './repository'
import { botStoragePaths, homeDirectoryBase, type BotPaths } from './storage-layout'
import { readMood } from './reflection'
import { BotMemory } from '../memory/bot-memory'

type Entry = { paths: BotPaths; identity: Identity }
const locationSuffix = '.location.json'

export class BotCollection {
  readonly root: string
  private readonly entries = new Map<string, Entry>()
  private readonly opened = new Map<string, Promise<BotRepository>>()
  private readonly sessions = new Map<string, BotRepository>()
  private readonly directories = new Map<string, string>()
  private readonly memory = new Map<BotRepository, BotMemory>()

  constructor(userData: string, private readonly agentDir: string) { this.root = join(userData, 'bots') }

  // External homes have one profile-local pointer each. Never scan their siblings.
  async list() {
    const folders = await readdir(this.root, { withFileTypes: true }).catch(error => {
      if (error.code === 'ENOENT') return []
      throw error
    })
    const rows = []
    for (const folder of folders) {
      const local = join(this.root, folder.name)
      const external = folder.isFile() && folder.name.endsWith(locationSuffix)
      if (!external && !folder.isDirectory()) continue
      const home = external ? (await readJson<{ root: string } | null>(local, null))?.root : local
      if (!home) continue
      const paths = botStoragePaths(home)
      const summary = await readJson<BotSummary | null>(paths.summary, null)
      if (!summary || (external && folder.name !== summary.botId + locationSuffix)) continue
      const { organizationId, ...row } = summary
      this.entries.set(row.botId, { paths, identity: { botId: row.botId, organizationId } })
      rows.push(row)
    }
    return rows
  }

  private start({ paths, identity }: Entry, create?: BotDraft) {
    const pg = new PostgresRuntime(paths)
    const pending = pg.start(create?.settings.mode)
      .then(() => new BotRepository(paths, identity, pg))
    this.opened.set(identity.botId, pending)
    void pending.catch(() => this.opened.delete(identity.botId))
    return pending
  }

  async get(id: string) {
    if (!this.entries.has(id)) await this.list()
    const entry = this.entries.get(id)
    if (!entry) throw new Error('找不到智能体')
    return this.opened.get(id) ?? this.start(entry)
  }

  async create(draft: BotDraft, directory?: string) {
    const base = homeDirectoryBase(draft.name)
    await mkdir(this.root, { recursive: true })
    const parent = directory ? await realpath(directory) : this.root
    const external = parent !== this.root && parent !== await realpath(this.root)
    const used = new Set(await readdir(parent))
    let leaf = base
    for (let i = 2; used.has(leaf); i++) leaf = `${base} ${i}`
    const paths = botStoragePaths(join(parent, leaf))
    const identity = { botId: randomUUID(), organizationId: randomUUID() }
    await mkdir(paths.root)
    await Promise.all([paths.files, paths.sessions, paths.runtime].map(path => mkdir(path)))
    await mkdir(join(paths.files, 'tools'))
    const repo = await this.start({ paths, identity }, draft)
    const bot = await repo.save(draft, true)
    if (external) await writeAtomicJson(join(this.root, identity.botId + locationSuffix), { root: paths.root })
    this.entries.set(identity.botId, { paths, identity })
    return bot
  }

  async open(id: string) {
    const repo = await this.get(id)
    const bot = await repo.open()
    this.sessions.set(bot.sessionPath!, repo)
    this.directories.set(bot.cwd, repo.paths.sessions)
    return bot
  }

  sessionDirectory(cwd: string) { return this.directories.get(cwd) }
  botIdForSession(path: string) { return this.sessions.get(path)?.identity.botId }

  memories(repo: BotRepository) {
    let memory = this.memory.get(repo)
    if (!memory) this.memory.set(repo, memory = new BotMemory(repo, this.agentDir))
    return memory
  }

  private readonly activity = new Map<BotRepository, Map<string, BotRun>>()

  async status(repo: BotRepository) {
    const bot = await repo.read(), settings = bot.settings
    const meta = (name: string) => readJson(join(repo.paths.runtime, name + '.json'), null)
    const cognitive = settings.mode === 'cognition'
    const roles = cognitive ? ['understanding', 'decision', 'action', 'memory'] as const : ['action'] as const
    const runs = this.activity.get(repo)
    const agents = roles.map(role => ({ role, model: (role === 'memory' ? settings.memoryProfile.model : settings.models[role]) ?? bot.model,
      thinkingLevel: botThinkingLevel(settings, role), run: runs?.get(role) }))
    const common = { cognitive, agents, lastError: await meta('last-error'), now: Date.now() }
    if (!cognitive) {
      const { enabled, state, lastDay } = await repo.soulPolicy()
      return { ...common, daily: (await repo.memorySettings()).progress, soul: { enabled, state, lastDay },
        collection: ['retain', 'daily'].map(role => runs?.get(role)).filter(Boolean) }
    }
    const saved = await readJson<Record<string, RoleProfile & { ended?: boolean; runId?: string }>>(join(repo.paths.runtime, 'work-sessions.json'), {})
    const workers = Object.entries(saved).map(([session, w]) => ({ session, model: w.model, thinkingLevel: w.thinkingLevel,
      closed: w.ended, runId: w.runId, run: runs?.get(session) }))
    return { ...common, workers, emotion: await readMood(repo.paths.runtime), reflection: await meta('reflection'),
      personality: await meta('personality'), cognition: await meta('cognition') }
  }

  channel(sessionPath?: string, pipe?: NodeJS.EventEmitter): BotChannel | undefined {
    const repo = sessionPath && this.sessions.get(sessionPath)
    if (!repo) return
    let profile: Bot
    const runs = new Map<string, BotRun>()
    this.activity.set(repo, runs)
    pipe?.once('close', () => {
      for (const run of runs.values()) if (run.status === 'running') run.status = 'disconnected'
    })
    return async operation => {
      if (operation.action === 'activity') {
        const { run } = operation
        runs.set(run.session ?? run.role, run)
        return null
      }
      if (operation.action === 'profile') {
        profile = await repo.read()
        if (profile.status !== 'active') throw new Error('智能体已归档')
        profile.pluginIds = await repo.plugins()
        return profile
      }
      return this.memories(repo).execute(profile, operation)
    }
  }

  async shutdown() {
    await Promise.all([...this.memory.values()].map(memory => memory.drain()))
    const opened = await Promise.allSettled(this.opened.values())
    await Promise.all(opened.flatMap(result => result.status === 'fulfilled' ? [result.value.pg.shutdown()] : []))
  }
}
