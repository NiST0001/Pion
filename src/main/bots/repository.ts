import { randomUUID } from 'node:crypto'
import { readFile, rename, writeFile } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'
import { sessionFileParts } from '../agent/agent-bridge/session-source'
import { isDeepStrictEqual } from 'node:util'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { botSettings, dailyDefault, defaultBotWindow, type Bot, type BotDraft, type DailyCollection, type Embedding, type RoleProfile } from '../../shared/bots'
import { settleJsonQueue, writeAtomicJson } from '../atomic-json-file'
import { PostgresRuntime, transaction } from '../postgres/runtime'
import type { BotPaths } from './storage-layout'

export async function readOptional(file: string) {
  try { return await readFile(file, 'utf8') } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return ''
    throw error
  }
}
export async function readJson<T>(path: string, initial: T): Promise<T> {
  const text = await readOptional(path)
  return text ? JSON.parse(text) : initial
}
export interface Identity { botId: string; organizationId: string }
export interface BotSummary extends Identity {
  name: string; status: Bot['status']; mode: Bot['settings']['mode']
}
export interface DailyProgress {
  day: number; nextEntry: number; total: number; operations: number; incomplete: boolean
  state: 'running' | 'completed' | 'partial' | 'failed' | 'unknown'
}
interface MemorySettings {
  maintenance: DailyCollection
  memoryProfile: RoleProfile
  progress: DailyProgress | null
}
interface SoulPolicy {
  enabled: boolean; lastDay: number | null; lastSource: string | null; workId: string | null
  state: string
  document: { hash: string; references: { id: string; etag: string }[]; source: string; jobId: string; callId: string } | null
}

export class BotRepository {
  private settingsTail = Promise.resolve()
  constructor(readonly paths: BotPaths, readonly identity: Identity, readonly pg: PostgresRuntime) {}

  async read(): Promise<Bot> {
    const data = await this.pg.use('pion_core', async db => {
      const { rows: [row] } = await db.query(`SELECT b.name,b.description,b.instructions,b.tools,b.status,b.model,b.settings,
        c.session_id AS "sessionId",c.session_path AS "sessionPath",c.workspace_binding_id AS "workspaceBindingId"
        FROM pion.bots b JOIN pion.bot_conversations c ON c.bot_id=b.id WHERE b.id=$1`, [this.identity.botId])
      const projects = await db.query(`SELECT w.canonical_cwd AS cwd FROM pion.bot_workspace_bindings b
        JOIN pion.workspace_bindings w ON w.id=b.workspace_binding_id
        WHERE b.bot_id=$1 AND b.position>0 ORDER BY b.position`, [this.identity.botId])
      return { ...row, projects: projects.rows.map(item => item.cwd) }
    })
    const embedding = await readJson<Embedding | null>(this.paths.memoryModels, null)
    const rule = await readOptional(this.paths.rule)
    const direct = data.settings.mode === 'direct'
    const soul = direct ? await readOptional(this.paths.soul) : ''
    if (direct) {
      const { maintenance, memoryProfile, progress } = await this.memorySettings()
      data.settings = { ...botSettings('direct'), ...data.settings, memoryProfile }
      data.maintenance = maintenance
      data.lastCollectionDay = progress?.day ?? null
      data.autoSoul = (await this.soulPolicy()).enabled
    }
    data.settings.contextTurns ??= defaultBotWindow.contextTurns
    data.settings.contextTokens ??= defaultBotWindow.contextTokens
    if (!direct) data.settings.autoMemory ??= true
    data.settings.mainThinkingLevel ??= null
    return { ...this.identity, ...data, cwd: this.paths.files, rule, soul, embedding }
  }

  plugins() {
    return readJson<string[]>(join(this.paths.root, 'plugins.json'), [])
  }

  soulPolicy() {
    return readJson<SoulPolicy>(join(this.paths.root, 'soul-policy.json'), {
      enabled: false, lastDay: null, lastSource: null, workId: null, state: 'never', document: null })
  }

  saveSoulPolicy(policy: SoulPolicy) {
    return writeAtomicJson(join(this.paths.root, 'soul-policy.json'), policy)
  }

  memorySettings() {
    return readJson<MemorySettings>(join(this.paths.root, 'memory-settings.json'), {
      maintenance: dailyDefault, memoryProfile: botSettings('direct').memoryProfile, progress: null })
  }

  // Configuration edits and the daily scan update separate fields in one file.
  private updateSettings(patch: Partial<MemorySettings>) {
    const operation = this.settingsTail.then(async () => {
      const current = await this.memorySettings(), next = { ...current, ...patch }
      if (!isDeepStrictEqual(current, next)) await writeAtomicJson(join(this.paths.root, 'memory-settings.json'), next)
      return next
    })
    this.settingsTail = settleJsonQueue(operation)
    return operation
  }

  saveProgress(progress: DailyProgress) {
    return this.updateSettings({ progress })
  }

  async save(draft: BotDraft, create = false) {
    const { botId: id, organizationId: org } = this.identity
    const { paths } = this
    const direct = await this.pg.use('pion_core', db => transaction(db, async () => {
      const mode = create ? draft.settings.mode : (await db.query(`SELECT settings->>'mode' AS mode FROM pion.bots WHERE id=$1`, [id])).rows[0].mode
      const { contextTurns, contextTokens, mainThinkingLevel } = draft.settings
      const settings = mode === 'direct' ? { mode, mainThinkingLevel, contextTurns, contextTokens } : { ...draft.settings, mode }
      const args = [id, org, draft.name, draft.description, draft.instructions, draft.model, JSON.stringify(draft.tools), settings]
      if (create) {
        const workspace = randomUUID()
        await db.query(`INSERT INTO pion.bots VALUES($1,$2,'active',$3,$4,$5,$6,$7,$8)`, args)
        await db.query('INSERT INTO pion.workspace_bindings VALUES($1,$2,$3)', [workspace, org, paths.files])
        await db.query('INSERT INTO pion.bot_workspace_bindings VALUES($1,$2,0)', [id, workspace])
        await db.query('INSERT INTO pion.bot_conversations(bot_id,workspace_binding_id) VALUES($1,$2)', [id, workspace])
      } else {
        await db.query(`UPDATE pion.bots SET name=$3,description=$4,instructions=$5,model=$6,tools=$7,settings=$8
          WHERE id=$1 AND organization_id=$2`, args)
      }
      // Position zero belongs to Home. Unlinking leaves the workspace and its memory references intact.
      if (!create && draft.projects) {
        await db.query('DELETE FROM pion.bot_workspace_bindings WHERE bot_id=$1 AND position>0', [id])
        const projects = new Set(draft.projects)
        projects.delete(paths.files)
        let position = 0
        for (const cwd of projects) {
          const existing = await db.query('SELECT id FROM pion.workspace_bindings WHERE organization_id=$1 AND canonical_cwd=$2', [org, cwd])
          const workspace = existing.rows[0]?.id ?? randomUUID()
          if (!existing.rowCount) await db.query('INSERT INTO pion.workspace_bindings VALUES($1,$2,$3)', [workspace, org, cwd])
          await db.query('INSERT INTO pion.bot_workspace_bindings VALUES($1,$2,$3)', [id, workspace, ++position])
        }
      }
      return mode === 'direct'
    }))
    await writeFile(paths.rule, draft.rule)
    if (direct) {
      const policy = await this.soulPolicy(), enabled = draft.autoSoul ?? false
      const edited = !create && draft.soul !== undefined && draft.soul !== await readOptional(paths.soul)
      if (create || edited) await writeFile(paths.soul, draft.soul ?? '')
      if (edited || enabled !== policy.enabled) {
        await this.saveSoulPolicy({ ...policy, enabled, ...(edited ? { document: null, state: 'never' } : {}) })
      }
      await this.updateSettings({ maintenance: draft.maintenance ?? dailyDefault, memoryProfile: draft.settings.memoryProfile })
    }
    if (draft.pluginIds && !isDeepStrictEqual(await this.plugins(), draft.pluginIds)) {
      await writeAtomicJson(join(paths.root, 'plugins.json'), draft.pluginIds)
    }
    if (!isDeepStrictEqual(await readJson(paths.memoryModels, null), draft.embedding)) {
      await writeAtomicJson(paths.memoryModels, draft.embedding)
    }
    return this.summary()
  }

  async archive(archived: boolean) {
    await this.pg.use('pion_core', db => db.query('UPDATE pion.bots SET status=$1 WHERE id=$2',
      [archived ? 'archived' : 'active', this.identity.botId]))
    return this.summary()
  }

  private async summary() {
    const bot = await this.read()
    const summary: BotSummary = { ...this.identity, name: bot.name, status: bot.status, mode: bot.settings.mode }
    await writeAtomicJson(this.paths.summary, summary)
    return bot
  }

  async open() {
    const bot = await this.read()
    if (bot.status === 'archived') throw new Error('请先恢复智能体')
    if (bot.sessionPath && dirname(bot.sessionPath) !== this.paths.sessions) {
      // A copied profile retains the old absolute paths in PostgreSQL and the SDK header.
      // Work exclusively on the local copy, even when the source still exists.
      const path = join(this.paths.sessions, basename(bot.sessionPath))
      const { header, body } = sessionFileParts(await readFile(path))
      const previous = join(dirname(dirname(bot.sessionPath)), 'files')
      if (header.type !== 'session' || header.id !== bot.sessionId || (header.cwd !== previous && header.cwd !== bot.cwd)) {
        throw new Error('迁移后的智能体会话身份与登记信息不符')
      }
      // A retry after an interrupted database commit can reuse the published header.
      if (header.cwd !== bot.cwd) {
        const staged = path + '.' + randomUUID() + '.tmp'
        await writeFile(staged, [JSON.stringify({ ...header, cwd: bot.cwd }), body], { flag: 'wx' })
        await rename(staged, path)
      }
      await this.pg.use('pion_core', db => transaction(db, async () => {
        await db.query('UPDATE pion.workspace_bindings SET canonical_cwd=$1 WHERE id=$2', [bot.cwd, bot.workspaceBindingId])
        await db.query('UPDATE pion.bot_conversations SET session_path=$1 WHERE bot_id=$2', [path, bot.botId])
      }))
      bot.sessionPath = path
    } else if (!bot.sessionPath) {
      // Materialize the SDK header for GPUI selection, history and drafts before the first send.
      const manager = SessionManager.create(bot.cwd, this.paths.sessions)
      bot.sessionPath = manager.getSessionFile()!
      bot.sessionId = manager.getSessionId()
      await writeFile(bot.sessionPath, JSON.stringify(manager.getHeader()) + '\n')
      await this.pg.use('pion_core', db => db.query(`UPDATE pion.bot_conversations SET session_id=$1,session_path=$2
        WHERE bot_id=$3`, [bot.sessionId, bot.sessionPath, bot.botId]))
    }
    return bot
  }
}
