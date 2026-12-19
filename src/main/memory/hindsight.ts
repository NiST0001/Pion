// Process transport for the external Hindsight service. Model execution stays with the caller.
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once, type EventEmitter } from 'node:events'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import type { Readable, Writable } from 'node:stream'
import type { Client } from 'pg'
import type { PostgresRuntime } from '../postgres/runtime'
import { hindsightLaunch } from './hindsight-launch'
import type { ModelInput } from './extract'
import type { PermitBatch } from './embedding-relay'

type CallModel = (input: ModelInput) => Promise<unknown>
interface Sql { scope: string; text: string; values: unknown[] }
type Rpc = { id: number } & (
  | { operation: 'sql.acquire' | 'runtime.attest'; payload: unknown }
  | { operation: 'sql.release' | 'sql.query'; payload: Sql }
  | { operation: 'model.call'; payload: { input: ModelInput } }
  | { operation: 'embedding.permit'; payload: { input: string[] } }
)
async function sql(db: Client, { text, values }: Sql) {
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

// A Windows named pipe has no socket half-close. Release our unused read end
// after the last write so dev4's control and response readers both see EOF.
function finishPipe(sink: Writable) {
  sink.end(() => { if (process.platform === 'win32') sink.destroy() })
}

async function serve(source: Readable, sink: Writable, pg: PostgresRuntime, callModel: CallModel, permit?: PermitBatch) {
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
      case 'model.call': return callModel(payload.input)
      case 'embedding.permit': await permit?.(payload.input); return null
      case 'runtime.attest': return null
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
  } finally {
    finishPipe(sink)
    await Promise.all([...slots.values()].map(db => db.end()))
  }
}

export async function invokeHindsight(pg: PostgresRuntime, configuration: object, callModel: CallModel, permit?: PermitBatch) {
  const cwd = join(pg.paths.runtime, 'hindsight')
  const { python, args, env } = hindsightLaunch(cwd)
  await Promise.all([env.HOME, env.TMPDIR].map(path => mkdir(path, { recursive: true })))
  const child = spawn(python, args, { cwd, env, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore', 'pipe', 'pipe'] })
  const closed = once(child, 'close')
  const rpc = serve(child.stdio[3] as Readable, child.stdio[4] as Writable, pg, callModel, permit)
  let reply: { ok: boolean; result: unknown } | undefined
  const lines = createInterface({ input: child.stdout! })
  lines.on('line', line => {
    const message = JSON.parse(line)
    if (message.type === 'operation-result') { reply = message; finishPipe(child.stdin!) }
  })
  child.stdin!.write(JSON.stringify({ version: 1, type: 'run', configuration }) + '\n')
  const [[code]] = await Promise.all([closed, rpc])
  if (code !== 0 || !reply?.ok) throw new Error('Hindsight 操作失败，请检查本机运行包和嵌入模型。')
  return reply.result
}
