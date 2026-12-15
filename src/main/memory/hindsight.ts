import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once, type EventEmitter } from 'node:events'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import type { Readable, Writable } from 'node:stream'
import { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { contentText, type Context, type ToolCall, type Usage } from '@earendil-works/pi-ai'
import type { Client } from 'pg'
import { describeAgentSdkPaths } from '../../host/agent-sdk-paths'
import type { Bot, Embedding } from '../../shared/bots'
import { emptyUsage } from '../agent/subagents'
import { digest } from '../bots/postgres-schema'
import { registerLocalModels } from '../bots/local-models'
import type { PostgresRuntime } from '../postgres/runtime'
import { hindsightLaunch } from './hindsight-launch'

const nativeAuthority = 'hindsight-facts-v1'
export function embeddingOptions(selection: Embedding) {
  const qwen = selection.profile === 'Qwen/Qwen3-Embedding-8B'
  const baseUrl = `http://127.0.0.1:${selection.port}/v1`, model = selection.identifier
  const queryPrefix = qwen ? 'Instruct: Given a question, retrieve passages that answer the question\nQuery: ' : ''
  const dimensions = qwen ? 4096 : 1024
  const embed = async (input: string[]) => {
    const response = await fetch(`${baseUrl}/embeddings`, { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ model, input, encoding_format: 'float' }) })
    if (!response.ok) throw new Error(`LM Studio 向量请求失败：${response.status}`)
    const { data } = await response.json() as { data: { index: number; embedding: number[] }[] }
    return data.sort((a, b) => a.index - b.index).map(row => row.embedding)
  }
  const binding = digest([model, selection.modelRevision, dimensions, queryPrefix])
  return { model, baseUrl, dimensions, queryPrefix, binding, embed }
}

export type Meter = { provider: string; model: string; usage: Usage; kind?: string }
interface ModelInput {
  system: string; provider: string; model: string; thinking: string; toolChoice: string
  messages: ({ role: 'user'; text: string } | { role: 'tool'; text: string; toolCallId: string; toolName: string; isError: boolean }
    | { role: 'assistant'; text: string; toolCalls: Omit<ToolCall, 'type'>[] })[]
  tools: NonNullable<Context['tools']>
}

// Hindsight's retain extractor requests a single structured Pi result. The
// Python process gets tool arguments, never a copy of the provider credentials.
export async function extract(agentDir: string, input: ModelInput, meter: Meter[]) {
  const paths = describeAgentSdkPaths(agentDir)
  const runtime = await ModelRuntime.create({ authPath: paths.auth, modelsPath: paths.models,
    modelsStorePath: paths.modelsStore, allowModelNetwork: false })
  try {
    await registerLocalModels(runtime, [{ provider: input.provider, id: input.model }])
    const model = runtime.getModel(input.provider, input.model)
    if (!model) throw new Error(`找不到记忆模型 ${input.provider}/${input.model}`)
    const timestamp = Date.now()
    const context: Context = { systemPrompt: input.system, tools: input.tools.map(t => ({ ...t, constrainedSampling: false })),
      messages: input.messages.map(m => {
        if (m.role === 'user') return { role: 'user', timestamp, content: m.text }
        if (m.role === 'tool') return { role: 'toolResult', timestamp, toolCallId: m.toolCallId, toolName: m.toolName,
          content: [{ type: 'text', text: m.text }], isError: m.isError }
        return { role: 'assistant', timestamp, api: model.api, provider: model.provider, model: model.id,
          content: [...(m.text ? [{ type: 'text' as const, text: m.text }] : []), ...m.toolCalls.map(c => ({ type: 'toolCall' as const, ...c }))],
          usage: emptyUsage(), stopReason: 'toolUse' }
      }) }
    const level = input.thinking === 'off' ? undefined : input.thinking
    const options = { maxRetries: 0,
      toolChoice: model.api === 'anthropic-messages' && input.toolChoice === 'required' ? 'any' : input.toolChoice,
      ...(model.api === 'anthropic-messages'
        ? { thinkingEnabled: !!level, effort: level }
        : model.api === 'pi-messages' ? { reasoning: level } : { reasoningEffort: level }) }
    const result = await runtime.complete(model, context, options)
    const { usage, provider } = result
    meter.push({ provider, model: result.model, usage })
    return { text: contentText(result.content), toolCalls: result.content.flatMap(block => block.type === 'toolCall'
      ? [{ id: block.id, name: block.name, arguments: block.arguments }] : []), stopReason: result.stopReason,
      dispatched: true, sdkSettled: true, transportComplete: true, outputWithheld: false,
      usage: { inputTokens: usage.input, outputTokens: usage.output, cacheReadTokens: usage.cacheRead, cacheWriteTokens: usage.cacheWrite } }
  } finally { await runtime.settleCredentialWrites() }
}

interface Rpc { id: number; operation: string; payload: { scope: string; text: string; values: unknown[]; input: ModelInput } }
async function sql(db: Client, { text, values }: Rpc['payload']) {
  // asyncpg's codec needs the original text rows, OIDs and CommandComplete tag.
  let commandTag: string | undefined
  const connection = (db as unknown as { connection: EventEmitter }).connection
  const complete = (message: { text: string }) => { commandTag = message.text }
  connection.on('commandComplete', complete)
  try {
    const query = { text, values, queryMode: 'extended', rowMode: 'array' as const,
      types: { getTypeParser: () => (value: string) => value } }
    const result = await db.query(query)
    const { command, rowCount, fields, rows } = result
    return { command, commandTag, rowCount, rows, fields: fields.map(field => ({ name: field.name, oid: field.dataTypeID })) }
  } finally { connection.off('commandComplete', complete) }
}

async function serve(source: Readable, sink: Writable, pg: PostgresRuntime, agentDir: string, meter: Meter[]) {
  const slots = new Map<string, Client>()
  async function execute({ operation, payload }: Rpc) {
    switch (operation) {
      case 'sql.acquire': {
        const scope = randomUUID()
        slots.set(scope, await pg.connect('pion_memory'))
        return { scope }
      }
      case 'sql.release': await slots.get(payload.scope)!.end(); slots.delete(payload.scope); return null
      case 'sql.query': return sql(slots.get(payload.scope)!, payload)
      case 'model.call': return extract(agentDir, payload.input, meter)
      case 'embedding.permit': case 'runtime.attest': return null
      default: throw new Error(`未知记忆操作 ${operation}`)
    }
  }
  let buffer: Buffer = Buffer.alloc(0)
  try {
    for await (const chunk of source) {
      buffer = Buffer.concat([buffer, chunk])
      while (buffer.length >= 4 && buffer.length >= 4 + buffer.readUInt32BE()) {
        const end = 4 + buffer.readUInt32BE()
        const request = JSON.parse(buffer.toString('utf8', 4, end)) as Rpc
        buffer = buffer.subarray(end)
        const reply = await execute(request).then(result => ({ ok: true, result }), error => ({ ok: false,
          error: error.code?.length === 5 ? { code: 'sql-error', sqlState: error.code } : { code: 'invalid-request' } }))
        const bytes = Buffer.from(JSON.stringify({ version: 1, id: request.id, ...reply }))
        const header = Buffer.alloc(4)
        header.writeUInt32BE(bytes.length)
        sink.write(Buffer.concat([header, bytes]))
      }
    }
  } finally { sink.end(); await Promise.all([...slots.values()].map(db => db.end())) }
}

const bank = (bot: Bot) => `pion_${digest([nativeAuthority, bot.organizationId, bot.botId])}`

export class Hindsight {
  private index?: { binding: string; dimensions: number; search: string }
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

  async run(bot: Bot, command: Record<string, unknown>, meter: Meter[] = []) {
    const { model, dimensions, baseUrl, queryPrefix, binding } = embeddingOptions(bot.embedding!)
    const embedding = { model, baseUrl, dimensions, queryPrefix, passagePrefix: '', reranker: 'rrf-only' }
    const bankId = bank(bot)
    // Listing, reading and deleting facts need only the bank's persisted index.
    // Never start LM Studio inference or initialize a database for a list view.
    if (this.index?.binding !== binding && ['list', 'get', 'forget'].includes(String(command.action))) {
      const policy = await this.pg.use('pion_memory', async db => {
        if (!(await db.query("SELECT to_regclass('pion_hindsight.documents') AS name")).rows[0].name) return
        const result = await db.query(`SELECT retain_params #> '{metadata,stamp,policy}' AS policy
          FROM pion_hindsight.documents WHERE bank_id=$1 AND id='pion-native-schema-anchor-v1'`, [bankId])
        return result.rows[0]?.policy
      })
      if (!policy && command.action === 'list') return { items: [], offset: 0, hasMore: false }
      if (!policy) throw new Error('尚无普通记忆。')
      const index = { binding: policy.modelBinding, dimensions: policy.dimensions, search: policy.search }
      return this.invoke({ nativeAuthority, index, stamp: null, embedding, command: { bankId, ...command } }, meter)
    }
    if (this.index?.binding !== binding) {
      const index = { binding, dimensions, search: dimensions === 4096 ? 'exact' : 'hnsw' }
      await this.pg.prepareMemory()
      await this.invoke({ nativeAuthority, index, stamp: null, embedding, command: { action: 'initialize', bankId } }, meter)
      this.index = index
    }
    return this.invoke({ nativeAuthority, index: this.index, stamp: null, embedding,
      command: { bankId, ...(['recall', 'retain'].includes(String(command.action))
        ? { workspaceBindingId: bot.workspaceBindingId } : {}), ...command } }, meter)
  }

  private async invoke(configuration: object, meter: Meter[]) {
    const cwd = join(this.pg.paths.runtime, 'hindsight')
    const { python, entry, env } = hindsightLaunch(cwd)
    await Promise.all([env.HOME, env.TMPDIR].map(path => mkdir(path, { recursive: true })))
    const child = spawn(python, ['-I', '-S', '-B', entry], { cwd, env, stdio: ['pipe', 'pipe', 'ignore', 'pipe', 'pipe'] })
    const closed = once(child, 'close')
    const rpc = serve(child.stdio[3] as Readable, child.stdio[4] as Writable, this.pg, this.agentDir, meter)
    let reply: { ok: boolean; result: unknown } | undefined
    const lines = createInterface({ input: child.stdout! })
    lines.on('line', line => {
      const message = JSON.parse(line)
      if (message.type === 'operation-result') { reply = message; child.stdin!.end() }
    })
    child.stdin!.write(JSON.stringify({ version: 1, type: 'run', configuration }) + '\n')
    const [[code]] = await Promise.all([closed, rpc])
    if (code || !reply?.ok) throw new Error('Hindsight 操作失败，请检查本机运行包和嵌入模型。')
    return reply.result
  }
}
