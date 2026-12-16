import type { Bot } from '../../shared/bots'
import { digest } from '../bots/postgres-schema'
import type { PostgresRuntime } from '../postgres/runtime'
import { embeddingOptions } from './embeddings'
import { withEmbeddingRelay, type PermitBatch } from './embedding-relay'
import { extract, type Meter } from './extract'
import { invokeHindsight } from './hindsight'

const nativeAuthority = 'hindsight-facts-v1'
const bank = (bot: Bot) => `pion_${digest([nativeAuthority, bot.organizationId, bot.botId])}`

type Index = { binding: string; dimensions: number; search: string }

export class OrdinaryMemory {
  private index?: Index
  constructor(private readonly pg: PostgresRuntime, private readonly agentDir: string) {}

  // Filter by Native's own bank/scope tags before starting a detail process.
  // Use the service's public projection and etag for every selected fact.
  async general(bot: Bot) {
    const ids = await this.pg.use('pion_memory', async db => {
      if (!(await db.query("SELECT to_regclass('pion_hindsight.memory_units') AS name")).rows[0].name) return []
      return (await db.query(`SELECT id FROM pion_hindsight.memory_units WHERE bank_id=$1
        AND 'pion-scope:general'=ANY(tags) AND $2=ANY(tags)
        ORDER BY mentioned_at DESC NULLS LAST,created_at DESC LIMIT 8`, [bank(bot), 'pion-bank:' + bank(bot)])).rows
    })
    const facts = []
    for (const { id } of ids) {
      const item = await this.run(bot, { action: 'get', id }) as {
        id: string; etag: string; content: string; context: string; applicability: { kind: string } }
      if (item?.applicability.kind === 'general') facts.push({ id, etag: item.etag, content: item.content, context: item.context })
    }
    return facts
  }

  private storedIndex(bankId: string): Promise<Index | undefined> {
    return this.pg.use('pion_memory', async db => {
      if (!(await db.query("SELECT to_regclass('pion_hindsight.documents') AS name")).rows[0].name) return
      const result = await db.query(`SELECT retain_params #> '{metadata,stamp,policy}' AS policy
        FROM pion_hindsight.documents WHERE bank_id=$1 AND id='pion-native-schema-anchor-v1'`, [bankId])
      const policy = result.rows[0]?.policy
      if (policy) return { binding: policy.modelBinding, dimensions: policy.dimensions, search: policy.search }
    })
  }

  async run(bot: Bot, command: Record<string, unknown>, meter: Meter[] = []) {
    const bankId = bank(bot)
    const options = embeddingOptions(bot.embedding!)
    const { model, queryPrefix } = options
    const invoke = (index: Index, action: Record<string, unknown>) => {
      const run = (baseUrl: string, permit?: PermitBatch) => invokeHindsight(this.pg, {
        nativeAuthority, index, stamp: null,
        embedding: { model, baseUrl, dimensions: index.dimensions, queryPrefix, passagePrefix: '', reranker: 'rrf-only' },
        command: { bankId, ...action }
      }, input => extract(this.agentDir, input, meter), permit)
      return options.baseUrl ? run(options.baseUrl)
        : withEmbeddingRelay(model, input => options.batch(this.agentDir, input), run)
    }

    // Browsing and deletion use only the bank's existing index, even after a model change.
    if (['list', 'get', 'forget'].includes(String(command.action))) {
      const index = this.index ?? await this.storedIndex(bankId)
      if (!index && command.action === 'list') return { items: [], offset: 0, hasMore: false }
      if (!index) throw new Error('尚无普通记忆。')
      return invoke(index, command)
    }
    if (!this.index || this.index.binding !== options.binding(options.dimensions ?? this.index.dimensions)) {
      // A new index needs a width before its first operation. Reuse the persisted
      // width on restart, or measure a single local vector if the catalog omitted it.
      const stored = options.dimensions ? undefined : this.index ?? await this.storedIndex(bankId)
      const dimensions = options.dimensions ?? (stored && stored.binding === options.binding(stored.dimensions)
        ? stored.dimensions : (await options.embed(this.agentDir, 'Oneiron')).length)
      // Send the native width unchanged. The service owns index admission.
      const index = { binding: options.binding(dimensions), dimensions, search: dimensions === 4096 ? 'exact' : 'hnsw' }
      await this.pg.prepareMemory()
      try { await invoke(index, { action: 'initialize' }) }
      catch (cause) { throw new Error(`Hindsight 索引初始化失败：${model}（${dimensions} 维）。请检查运行包和已有索引的兼容性。`, { cause }) }
      this.index = index
    }
    return invoke(this.index, { ...(['recall', 'retain'].includes(String(command.action))
      ? { workspaceBindingId: bot.workspaceBindingId } : {}), ...command })
  }
}
