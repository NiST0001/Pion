import { once } from 'node:events'
import { createServer } from 'node:http'
import { json } from 'node:stream/consumers'

export type PermitBatch = (input: string[]) => Promise<void>

// Hindsight announces each batch over its private RPC before its OpenAI client
// posts the same input to loopback. Only the RPC runs a provider request. The
// HTTP side hands back one already-computed response per matching batch.
export async function withEmbeddingRelay<T>(model: string, embed: (input: string[]) => Promise<number[][]>,
  run: (baseUrl: string, permit: PermitBatch) => Promise<T>) {
  const ready = new Map<string, string[]>()
  let failure: unknown
  const permit = async (input: string[]) => {
    let vectors
    try { vectors = await embed(input) } catch (error) { failure = error; throw error }
    const key = JSON.stringify(input)
    const replies = ready.get(key) ?? []
    replies.push(JSON.stringify({ object: 'list', model, data: vectors.map((embedding, index) => ({ object: 'embedding', index, embedding })) }))
    ready.set(key, replies)
  }
  const server = createServer(async (req, res) => {
    if (req.method !== 'POST' || req.url !== '/v1/embeddings') return res.writeHead(404).end()
    const body = await json(req).catch(() => null) as { model: string; input: string[] } | null
    if (body?.model !== model) return res.writeHead(404).end()
    const key = JSON.stringify(body.input), replies = ready.get(key)
    if (!replies) return res.writeHead(404).end()
    const reply = replies.shift()
    if (!replies.length) ready.delete(key)
    res.writeHead(200, { 'Content-Type': 'application/json' }).end(reply)
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  try {
    const { port } = server.address() as import('node:net').AddressInfo
    return await run(`http://127.0.0.1:${port}/v1`, permit)
  } catch (error) { throw failure ?? error }
  finally {
    await new Promise<void>(resolve => { server.close(() => resolve()); server.closeAllConnections() })
  }
}
