import { randomUUID } from 'node:crypto'
import { mkdir, readdir } from 'node:fs/promises'
import { join } from 'node:path'
import type { Bot, BotChannel, BotDraft } from '../../shared/bots'
import { PostgresRuntime } from '../postgres/runtime'
import { BotRepository, readJson, type BotSummary, type Identity } from './repository'
import { botStoragePaths, homeDirectoryBase, type BotPaths } from './storage-layout'
import { BotMemory } from '../memory/bot-memory'

type Entry = { paths: BotPaths; identity: Identity }
export class BotCollection {
  private readonly root: string
  private readonly entries = new Map<string, Entry>()
  private readonly opened = new Map<string, Promise<BotRepository>>()
  private readonly sessions = new Map<string, BotRepository>()
  private readonly directories = new Map<string, string>()
  private readonly memory = new Map<BotRepository, BotMemory>()

  constructor(userData: string, private readonly agentDir: string) { this.root = join(userData, 'bots') }

  // Listing only reads summaries; opening a Bot starts its cluster.
  async list() {
    const folders = await readdir(this.root, { withFileTypes: true }).catch(error => {
      if (error.code === 'ENOENT') return []
      throw error
    })
    const rows = []
    for (const folder of folders) {
      if (!folder.isDirectory()) continue
      const paths = botStoragePaths(join(this.root, folder.name))
      const summary = await readJson<BotSummary | null>(paths.summary, null)
      if (!summary) continue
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

  async create(draft: BotDraft) {
    const base = homeDirectoryBase(draft.name)
    await mkdir(this.root, { recursive: true })
    const used = new Set(await readdir(this.root))
    let leaf = base
    for (let i = 2; used.has(leaf); i++) leaf = `${base} ${i}`
    const paths = botStoragePaths(join(this.root, leaf))
    const identity = { botId: randomUUID(), organizationId: randomUUID() }
    await mkdir(paths.root)
    await Promise.all([paths.files, paths.sessions, paths.runtime].map(path => mkdir(path)))
    await mkdir(join(paths.files, 'tools'))
    const repo = await this.start({ paths, identity }, draft)
    const bot = await repo.save(draft, true)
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

  channel(sessionPath?: string): BotChannel | undefined {
    const repo = sessionPath && this.sessions.get(sessionPath)
    if (!repo) return
    let profile: Bot
    return async operation => {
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
