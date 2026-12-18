import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { createBotsDomain } from '../../../../src/host/native/business/bots'
import { modelPairUnion } from '../../../../src/host/native/business/models'
import { trackRun } from '../../../../src/main/bots/runtime'
import { emptyUsage } from '../../../../src/main/agent/subagents'
import type { BotRun } from '../../../../src/shared/bots'
import { BotCollection } from '../../../../src/main/bots/collection'
import { localModels, localProvider } from '../../../../src/main/bots/local-models'
import { ProviderVisibilityStore } from '../../../../src/main/provider-visibility'
import { botSettings, botThinkingLevel } from '../../../../src/shared/bots'

it('keeps tool steps and usage with the matching worker result', () => {
  const events: BotRun[] = []
  const worker = trackRun(async op => { if (op.action === 'activity') events.push(op.run) },
    { role: 'worker', session: 'w', task: '检查文件', model: null })
  worker.progress('正在调用 read')
  worker.done('completed', [{ ...emptyUsage(), input: 5, cacheRead: 2, totalTokens: 7 },
    { ...emptyUsage(), output: 4, totalTokens: 4 }], undefined, '完成')
  expect(events[0]).not.toHaveProperty('tools')
  expect(events[1]).toMatchObject({ status: 'running', tools: [{ label: '正在调用 read' }] })
  expect(events[2]).toMatchObject({ session: 'w', status: 'completed', output: '完成', tokens: 11,
    usage: { input: 5, output: 4, cacheRead: 2, cacheWrite: 0 } })
})

it('inherits main thinking only for roles using the main model without their own override', () => {
  for (const mode of ['direct', 'cognition'] as const) {
    const settings = botSettings(mode)
    expect(botThinkingLevel(settings, 'action')).toBeNull()
    settings.mainThinkingLevel = 'high'
    expect(botThinkingLevel(settings, 'action')).toBe('high')
    expect(botThinkingLevel(settings, 'memory')).toBe('high')
    expect(botThinkingLevel(settings, 'worker')).toBe('high')
    settings.thinkingLevels.action = 'off'
    settings.models.decision = { provider: 'other', id: 'second' }
    expect(botThinkingLevel(settings, 'action')).toBe('off')
    expect(botThinkingLevel(settings, 'decision')).toBeNull()
  }
})

it('lists all LM Studio embedding keys without loading them or inferring a width from a chat model', async () => {
  const models = [
    { type: 'embedding', key: 'acme/new-encoder', embedding_length: 768, loaded_instances: [] },
    { type: 'embedding', key: 'text-embedding-qwen3-embedding-4b', embedding_length: 2560 },
    { type: 'embedding', key: 'private/encoder-without-width', loaded_instances: [{ id: 'session-name' }] },
    { type: 'llm', key: 'chat', loaded_instances: [] }
  ]
  const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({ models }))
  try {
    const { embeddings } = await localModels(2345)
    expect(embeddings.map(e => [e.identifier, e.dimensions])).toEqual([
      ['acme/new-encoder', 768], ['text-embedding-qwen3-embedding-4b', 2560], ['private/encoder-without-width', undefined]
    ])
    expect(fetch).toHaveBeenCalledExactlyOnceWith('http://127.0.0.1:2345/api/v1/models')
  } finally { fetch.mockRestore() }
})

it('filters cold Bot choices and loaded LM Studio instances with the same provider settings', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-bot-models-'))
  const file = join(root, 'providers.json')
  const visibility = new ProviderVisibilityStore(file)
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({ models: [
    { type: 'llm', key: 'downloaded', loaded_instances: [] },
    { type: 'llm', key: 'local', max_context_length: 4096, loaded_instances: [
      { id: 'live', config: { context_length: 2048 } }, { id: 'second', config: {} }
    ] },
    { type: 'embedding', key: 'BAAI/bge-m3' }
  ] }))
  try {
    await writeFile(file, JSON.stringify({ version: 1, disabledProviderIds: ['hidden'] }))
    const shown = { provider: 'shown', id: 'same' }, hidden = { provider: 'hidden', id: 'same' }
    const runtime = { provider: 'runtime', id: 'other' }
    const domain = createBotsDomain(new BotCollection(root, root), visibility, async () =>
      modelPairUnion([shown, hidden], [shown, runtime, { provider: localProvider, id: 'stale' }]), async () => [], async () => [])
    const read = (op: string, args = {}) => domain.execute(op, args,
      { target: null, ownerId: 1, intentRevision: 1, assertCurrent() {} })
    expect(await read('list')).toMatchObject({ models: [shown, runtime] })
    expect(fetch).not.toHaveBeenCalled()
    expect(await read('local', { port: 1234 })).toMatchObject({
      models: [{ provider: localProvider, id: 'live' }, { provider: localProvider, id: 'second' }],
      embeddings: [{ identifier: 'BAAI/bge-m3', port: 1234 }]
    })
    expect(fetch).toHaveBeenCalledWith('http://127.0.0.1:1234/api/v1/models')
    await visibility.setEnabledMany(new Map([['hidden', true], [localProvider, false]]))
    expect(await read('list')).toMatchObject({ models: [shown, hidden, runtime] })
    expect(await read('local')).toMatchObject({ chatHidden: true, models: [], embeddings: [{ identifier: 'BAAI/bge-m3' }] })
    expect(await read('local', { port: 2345 })).toMatchObject({ embeddings: [{ port: 2345 }] })
  } finally {
    fetch.mockRestore()
    await visibility.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
