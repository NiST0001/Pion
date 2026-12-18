import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { botState } from '../../../../src/main/bots/reflection'
import { BotCollection } from '../../../../src/main/bots/collection'
import { digest } from '../../../../src/main/bots/postgres-schema'
import { embeddingOptions, providerEmbedding } from '../../../../src/main/memory/embeddings'
import { invokeHindsight } from '../../../../src/main/memory/hindsight'
import { OrdinaryMemory } from '../../../../src/main/memory/ordinary'
import type { PostgresRuntime } from '../../../../src/main/postgres/runtime'
import { botSettings, type Bot, type Embedding, type Fact } from '../../../../src/shared/bots'

vi.mock('../../../../src/main/memory/hindsight', () => ({ invokeHindsight: vi.fn() }))
afterEach(() => { vi.restoreAllMocks(); vi.clearAllMocks() })
const encoder: Embedding = { identifier: 'vendor/my-encoder', port: 2345, modelRevision: 'v1' }
const response = (width: number) => Response.json({ data: [{ embedding: Array(width).fill(1) }] })

it('preserves old index identities and uses the Qwen instruction by family, not width', () => {
  const prefix = 'Instruct: Given a question, retrieve passages that answer the question\nQuery: '
  for (const [profile, width, query] of [['BAAI/bge-m3', 1024, ''], ['Qwen/Qwen3-Embedding-8B', 4096, prefix]] as const) {
    const saved = embeddingOptions({ ...encoder, identifier: profile, profile })
    expect(saved.binding()).toBe(digest([profile, encoder.modelRevision, width, query]))
    expect(embeddingOptions({ ...encoder, identifier: profile, dimensions: width }).binding()).toBe(saved.binding())
  }
  expect(embeddingOptions({ ...encoder, identifier: 'text-embedding-qwen3-embedding-4b' }).queryPrefix).toBe(prefix)
  expect(embeddingOptions({ ...encoder, dimensions: 4096 }).queryPrefix).toBe('')
})

it('passes the original model and width to the ordinary memory service and only measures a missing width on use', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => response(1024))
  const pg = { prepareMemory: vi.fn(), use: vi.fn().mockResolvedValue(undefined) } as unknown as PostgresRuntime
  const bot = { botId: 'a', organizationId: 'org', embedding: encoder } as Bot
  const memory = new OrdinaryMemory(pg, '')
  await memory.run(bot, { action: 'list' })
  expect(fetch).not.toHaveBeenCalled()
  expect(invokeHindsight).not.toHaveBeenCalled()
  await memory.run(bot, { action: 'recall', query: 'test' })
  await memory.run(bot, { action: 'recall', query: 'again' })
  expect(fetch).toHaveBeenCalledOnce()
  expect(vi.mocked(invokeHindsight).mock.calls[0][1]).toMatchObject({
    command: { action: 'initialize' }, index: { dimensions: 1024, search: 'hnsw' },
    embedding: { model: encoder.identifier, dimensions: 1024, queryPrefix: '' }
  })
  const known = new OrdinaryMemory(pg, '')
  await known.run({ ...bot, embedding: { ...encoder, dimensions: 4096 } }, { action: 'recall' })
  expect(vi.mocked(invokeHindsight).mock.calls.at(-1)?.[1]).toMatchObject({
    index: { dimensions: 4096, search: 'exact' }, embedding: { model: encoder.identifier, queryPrefix: '' }
  })
  expect(fetch).toHaveBeenCalledOnce()
})

it('reuses a matching bank after restart and leaves width compatibility to the service', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockRejectedValue(new Error('unexpected embedding call'))
  const stored = { binding: embeddingOptions(encoder).binding(4096), dimensions: 4096, search: 'exact' }
  const pg = { prepareMemory: vi.fn(), use: vi.fn().mockResolvedValue(stored) } as unknown as PostgresRuntime
  const bot = { botId: 'a', organizationId: 'org', embedding: encoder } as Bot
  const memory = new OrdinaryMemory(pg, '')
  await memory.run(bot, { action: 'recall' })
  expect(vi.mocked(invokeHindsight).mock.calls[0][1]).toMatchObject({ index: stored, embedding: { dimensions: 4096 } })
  const changed = { ...bot, embedding: { ...encoder, identifier: 'custom', dimensions: 768 } }
  await memory.run(changed, { action: 'list' })
  expect(vi.mocked(invokeHindsight).mock.calls.at(-1)?.[1]).toMatchObject({ index: stored, embedding: { dimensions: 4096 } })
  vi.mocked(invokeHindsight).mockRejectedValueOnce(new Error('unsupported native index policy'))
  await expect(memory.run(changed, { action: 'recall' })).rejects.toThrow('custom（768 维）')
  expect(vi.mocked(invokeHindsight).mock.calls.at(-1)?.[1]).toMatchObject({
    command: { action: 'initialize' }, index: { dimensions: 768 }, embedding: { model: 'custom', dimensions: 768 }
  })
  expect(fetch).not.toHaveBeenCalled()
})

it('uses the selected SDK provider for a manual ID and relays only private ordinary-memory batches', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-embedding-provider-'))
  const localFetch = globalThis.fetch
  const provider = 'fixture-compatible'
  const model = 'my-private-embedding'
  const selected = providerEmbedding(provider, model, 1024)
  const batch = ['first', 'second']
  const values = [Array(1024).fill(1), Array(1024).fill(2)]
  const cloud = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, options) => {
    expect(url).toBe('https://provider.invalid/v1/embeddings')
    expect(new Headers(options?.headers).get('authorization')).toBe('Bearer fixture-key')
    const body = JSON.parse(String(options?.body))
    expect(body).toMatchObject({ model, dimensions: 1024, encoding_format: 'float' })
    return Response.json({ data: body.input.map((_: string, index: number) => ({ index, embedding: values[index] })).reverse() })
  })
  try {
    await writeFile(join(root, 'models.json'), JSON.stringify({ providers: { [provider]: {
      baseUrl: 'https://provider.invalid/v1/', api: 'openai-completions', apiKey: 'pion-local',
      models: [{ id: 'chat', name: 'Chat' }]
    } } }))
    await writeFile(join(root, 'auth.json'), JSON.stringify({ [provider]: { type: 'api_key', key: 'fixture-key' } }))
    expect(providerEmbedding('another', model).modelRevision).not.toEqual(providerEmbedding(provider, model).modelRevision)
    const bot = { botId: 'a', organizationId: 'org', embedding: selected } as Bot
    const memory = new OrdinaryMemory({ prepareMemory: vi.fn() } as unknown as PostgresRuntime, root)
    vi.mocked(invokeHindsight).mockImplementation(async (_, config, _model, permit) => {
      const { embedding, command } = config as { embedding: { baseUrl: string }; command: { action: string } }
      expect(embedding.baseUrl).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/v1$/)
      expect(JSON.stringify(config)).not.toMatch(/fixture-key|provider\.invalid/)
      if (command.action === 'initialize') return null
      const post = () => localFetch(embedding.baseUrl + '/embeddings', { method: 'POST', body: JSON.stringify({ input: batch, model }) })
      expect((await post()).status).toBe(404)
      expect(cloud).not.toHaveBeenCalled()
      await permit!(batch)
      const result = await (await post()).json() as { data: { embedding: number[] }[] }
      expect(result.data.map(d => d.embedding)).toEqual(values)
      expect((await post()).status).toBe(404)
      return { facts: [] }
    })
    await memory.run(bot, { action: 'recall', query: 'test' })
    expect(cloud).toHaveBeenCalledOnce()
    expect(JSON.parse(String(cloud.mock.calls[0][1]?.body)).input).toEqual(batch)
    expect(await embeddingOptions(selected).embed(root, 'direct input')).toEqual(values[0])
    expect(cloud).toHaveBeenCalledTimes(2)
  } finally {
    vi.mocked(invokeHindsight).mockReset()
    await rm(root, { recursive: true, force: true })
  }
})

// Opt-in, real local pgvector + synthetic vectors. No model or user profile access.
it.runIf(process.env.PION_BOT_RUNTIME_ROOT)('refines only the sampled memories and keeps merged rows browsable', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-review-'))
  const bots = new BotCollection(root, root)
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => response(768))
  try {
    const bot = await bots.create({ name: 'review', description: '', instructions: '', rule: '', tools: [],
      settings: botSettings('cognition'), model: { provider: 'fixture', id: 'offline' }, embedding: encoder })
    const repo = await bots.get(bot.botId), memory = bots.memories(repo)
    await memory.execute(bot, { action: 'commit', changes: ['每周一上午九点开例会，地点在三楼', '周一九点例会', '周三休息'].map(content =>
      ({ operation: 'remember', content, weight: 60, confidence: 92 })) })
    const state = botState(repo.paths.runtime, async op => {
      if (op.action === 'profile' || op.action === 'activity') throw new Error(op.action)
      return memory.execute(bot, op)
    })
    const publish = vi.fn()
    const review = () => state.review(async (role, prompt, input) => {
      const { memories } = input as { memories: Fact[] }
      expect(prompt).toContain('每轮')
      if (role !== 'action') return '整理例会记录'
      const keep = memories.find(m => m.content.includes('三楼'))!
      const duplicate = memories.find(m => m.content === '周一九点例会')
      return JSON.stringify({ refinements: duplicate ? [{ keepId: keep.id, content: '每周一 9:00 三楼例会', mergeIds: [duplicate.id] }] : [] })
    }, false, publish, () => true)
    await review()
    expect(fetch).toHaveBeenCalledTimes(4)
    const page = await memory.manage('memory', {} as Parameters<typeof memory.manage>[1]) as { items: Fact[] }
    expect(page.items).toHaveLength(3)
    expect(page.items).toEqual(expect.arrayContaining([
      expect.objectContaining({ content: '每周一 9:00 三楼例会', weight: 60, confidence: 92 }),
      expect.objectContaining({ content: '周一九点例会', weight: 0 }),
      expect.objectContaining({ content: '周三休息', revision: 1 })
    ]))
    await review()
    expect(fetch).toHaveBeenCalledTimes(4)
    expect(await memory.execute(bot, { action: 'recall', query: '例会' })).toHaveLength(2)
    expect(publish).not.toHaveBeenCalled()
  } finally {
    await bots.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})

it.runIf(process.env.PION_BOT_RUNTIME_ROOT)('stores and recalls arbitrary native widths with no extra embedding requests for reflection', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-vectors-'))
  const bots = new BotCollection(root, root)
  let width = 768
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => response(width))
  try {
    const { botId } = await bots.create({ name: 'test', description: '', instructions: '', rule: '', tools: [],
      settings: botSettings('cognition'), model: { provider: 'fixture', id: 'offline' }, embedding: encoder })
    const repo = await bots.get(botId), memory = bots.memories(repo)
    const bot = await repo.read()
    expect(bot.embedding).toEqual(encoder)
    expect(fetch).not.toHaveBeenCalled()
    const add = (content: string) => memory.execute(bot, { action: 'commit', changes: [
      { operation: 'remember', content, weight: 10, confidence: 100 }
    ] })
    await add('one')
    await add('two')
    const sources = await memory.execute(bot, { action: 'reflect' }) as Fact[]
    expect(sources).toHaveLength(2)
    await memory.execute(bot, { action: 'note', sources, summary: 'test' })
    expect(fetch).toHaveBeenCalledTimes(2)
    const recall = () => memory.execute(bot, { action: 'recall', query: 'test' })
    expect(await recall()).toHaveLength(3)
    width = 2560
    expect(await recall()).toEqual([])
    await add('wide')
    expect(await recall()).toMatchObject([{ content: 'wide' }])
    expect(await memory.execute({ ...bot, embedding: { ...encoder, modelRevision: 'v2' } }, { action: 'recall', query: 'test' })).toEqual([])
    expect(await repo.pg.use('pion_cognition', async db => (await db.query(
      'SELECT dimensions, pion_vector.vector_dims(embedding) AS actual FROM pion_cognition_memory.facts ORDER BY dimensions')).rows))
      .toEqual([768, 768, 768, 2560].map(dimensions => ({ dimensions, actual: dimensions })))
    expect(invokeHindsight).not.toHaveBeenCalled()
  } finally {
    await bots.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
