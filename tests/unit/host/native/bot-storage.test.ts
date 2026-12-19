import { EventEmitter } from 'node:events'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { createBotsDomain } from '../../../../src/host/native/business/bots'
import { BotCollection } from '../../../../src/main/bots/collection'
import { hindsightLaunch } from '../../../../src/main/memory/hindsight-launch'
import { assets, botRuntimeAssets, postgresEnvironment, postgresStartArgs } from '../../../../src/main/postgres/assets'
import { ProviderVisibilityStore } from '../../../../src/main/provider-visibility'
import type { Bot, BotDraft } from '../../../../src/shared/bots'

it('uses Windows Bot executables and keeps PostgreSQL search paths out of Hindsight', () => {
  const layout = botRuntimeAssets('D:\\智能体 运行包', 'win32')
  const stage = 'D:\\智能体 运行包\\runtime-assets\\stage2'
  expect(layout.initdb).toBe(`${stage}\\postgres\\bin\\initdb.exe`)
  expect(layout.pg_ctl).toBe(`${stage}\\postgres\\bin\\pg_ctl.exe`)
  const home = 'E:\\我的 智能体\\postgres'
  expect(postgresStartArgs(`${home}\\data`, `${home}\\postgres.log`, 50000, layout)).toEqual([
    '-D', `${home}\\data`, '-l', `${home}\\postgres.log`, '-p', `${stage}\\postgres\\bin\\postgres.exe`, '-w', '-o',
    '-p 50000 -h 127.0.0.1 -c shared_buffers=32MB -c jit=off', 'start'
  ])
  expect(postgresEnvironment(layout, { Path: 'C:\\Tools' })).toEqual({
    LC_ALL: 'C', Path: `${stage}\\postgres\\bin;${stage}\\postgres\\lib;C:\\Tools`
  })
  const bundle = `${stage}\\hindsight-facts-v1-dev4`
  expect(hindsightLaunch('D:\\Data', layout)).toMatchObject({
    python: `${bundle}\\python\\python.exe`,
    args: ['-I', '-S', '-B', '-X', 'utf8', `${bundle}\\desktop\\pion-hindsight.py`],
    env: { PATH: `${bundle}\\python`, USERPROFILE: 'D:\\Data\\home', TMP: 'D:\\Data\\tmp', TEMP: 'D:\\Data\\tmp' }
  })
})

it.each(['linux', 'darwin'] as const)('uses the %s loader for Bot libraries and the bundled Python 3', platform => {
  const layout = botRuntimeAssets('/app', platform)
  const stage = '/app/runtime-assets/stage2'
  expect(layout.initdb).toBe(`${stage}/postgres/bin/initdb`)
  expect(layout.pg_ctl).toBe(`${stage}/postgres/bin/pg_ctl`)
  expect(postgresEnvironment(layout, {})).toEqual({
    LC_ALL: 'C', [platform === 'linux' ? 'LD_LIBRARY_PATH' : 'DYLD_LIBRARY_PATH']: `${stage}/postgres/lib`
  })
  const launch = hindsightLaunch('/data', layout)
  expect(launch.python).toBe(`${stage}/hindsight-facts-v1-dev4/python/bin/python3`)
  const service = platform === 'darwin' ? 'desktop' : 'service'
  expect(launch.args).toEqual(['-I', '-S', '-B', `${stage}/hindsight-facts-v1-dev4/${service}/pion-hindsight.py`])
  const args = postgresStartArgs('/data', '/log', 50000, layout)
  expect(args.at(-2)).toContain('-h 127.0.0.1 -c unix_socket_directories=')
  if (platform === 'darwin') expect(args).toContain(`${stage}/postgres/bin/postgres`)
  expect(launch.env.LC_ALL).toBe(platform === 'linux' ? 'C.UTF-8' : 'en_US.UTF-8')
})

it('lists local homes and only the external Bot registered in this profile without starting PostgreSQL', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-bot-list-'))
  try {
    const bots = new BotCollection(root, root)
    for (const [id, path] of [['local', join(bots.root, 'original')], ['chosen', join(root, '外部', '新 Bot')], ['other', join(root, '外部', 'other')]]) {
      await mkdir(path, { recursive: true })
      await writeFile(join(path, 'bot.json'), JSON.stringify({ botId: id, organizationId: id, name: id }))
    }
    await writeFile(join(bots.root, 'chosen.location.json'), JSON.stringify({ root: join(root, '外部', '新 Bot') }))
    expect((await bots.list()).map(row => row.botId).sort()).toEqual(['chosen', 'local'])
    await rm(join(root, '外部'), { recursive: true })
    expect((await bots.list()).map(row => row.botId)).toEqual(['local'])
  } finally { await rm(root, { recursive: true, force: true }) }
})

// Full local service transport, disposable PostgreSQL, synthetic OpenAI-compatible replies.
it.runIf(process.env.PION_BOT_RUNTIME_ROOT && existsSync(assets.entry))('relays ordinary recall through the original Hindsight client', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-ordinary-'))
  const bots = new BotCollection(root, root)
  const visibility = new ProviderVisibilityStore(join(root, 'providers.json'))
  const embed = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, opts) => {
    expect(url).toBe('http://127.0.0.1:11434/v1/embeddings')
    const body = JSON.parse(String(opts?.body))
    expect(body.model).toBe('test-encoder')
    return Response.json({ data: body.input.map((_: string, index: number) => ({ index, embedding: Array(1024).fill(0.01) })) })
  })
  try {
    await writeFile(join(root, 'models.json'), JSON.stringify({ providers: { custom: {
      baseUrl: 'http://127.0.0.1:11434/v1', api: 'openai-completions', apiKey: 'pion-local',
      models: [{ id: 'test-encoder', name: 'Encoder' }]
    } } }))
    const domain = createBotsDomain(bots, visibility, async () => [], async () => [], async () => [])
    const context = { target: null, ownerId: 1, intentRevision: 1, assertCurrent() {} }
    const { draft } = await domain.execute('list', {}, context) as { draft: BotDraft }
    const result = await domain.execute('create', { draft: { ...draft, name: 'tester', model: { id: 'fixture', provider: 'custom' },
      embedding: { provider: 'custom', identifier: 'test-encoder', dimensions: 1024 } } }, context) as { bot: Bot; error?: string }
    expect(result.error).toBeUndefined()
    const bot = await bots.open(result.bot.botId)
    expect(bot.embedding).toEqual({ provider: 'custom', identifier: 'test-encoder', dimensions: 1024, modelRevision: expect.any(String) })
    expect(embed).not.toHaveBeenCalled()
    const memory = bots.memories(await bots.get(bot.botId))
    expect(await memory.execute(bot, { action: 'recall', query: 'sample' })).toEqual([])
    expect(embed).toHaveBeenCalled()
  } finally {
    embed.mockRestore()
    await bots.shutdown()
    await visibility.shutdown()
    await rm(root, { recursive: true, force: true })
  }
}, 60000)

// Opt in with a prepared local runtime. No provider or LM Studio calls.
it.runIf(process.env.PION_BOT_RUNTIME_ROOT).each(['direct', 'cognition'] as const)('creates a %s Bot in a chosen parent and resumes its session after restart', async mode => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-bot-home-'))
  const directory = join(root, '自选 目录')
  const visibility = new ProviderVisibilityStore(join(root, 'providers.json'))
  const open = () => new BotCollection(join(root, 'profile'), join(root, 'agent'))
  let bots = open()
  try {
    await mkdir(join(directory, '旅伴'), { recursive: true })
    const domain = createBotsDomain(bots, visibility, async () => [], async () => [], async () => [])
    const context = { target: null, ownerId: 1, intentRevision: 1, assertCurrent() {} }
    const { draft, defaultDirectory } = await domain.execute('list', {}, context) as { draft: BotDraft; defaultDirectory: string }
    expect(defaultDirectory).toBe(bots.root)
    draft.settings.mode = mode
    expect(draft.settings).toMatchObject({ contextTurns: 32, contextTokens: 128000 })
    draft.settings.contextTurns = 7
    draft.settings.contextTokens = 25000
    draft.settings.mainThinkingLevel = 'high'
    const result = await domain.execute('create', {
      directory, draft: { ...draft, name: '旅伴', model: { id: 'offline', provider: 'fixture' } }
    }, context) as { bot: Bot; error?: string }
    expect(result.error).toBeUndefined()
    const home = join(directory, '旅伴 2')
    const { botId, cwd } = result.bot
    expect(cwd).toBe(join(home, 'files'))
    expect(JSON.parse(await readFile(join(home, 'bot.json'), 'utf8')).botId).toBe(botId)
    const first = await bots.open(botId)
    expect(first.settings.mainThinkingLevel).toBe('high')
    const pipe = new EventEmitter()
    const channel = bots.channel(first.sessionPath!, pipe)!
    const status = () => domain.execute('status', { botId }, context)
    const run = { role: 'action', status: 'running', started: Date.now(), model: first.model } as const
    await channel({ action: 'activity', run })
    expect(await status()).toMatchObject({ agents: expect.arrayContaining([expect.objectContaining({ run })]) })
    if (mode === 'cognition') {
      expect(await status()).toMatchObject({ emotion: { emotion: '平静', state: '良好' } })
      await writeFile(join(home, 'runtime/emotion-state.json'), JSON.stringify({ emotion: null, state: '专注' }))
      expect(await status()).toMatchObject({ emotion: { emotion: '平静', state: '专注' } })
      await writeFile(join(home, 'runtime/emotion-state.json'), JSON.stringify({ emotion: '好奇', state: '专注' }))
      await writeFile(join(home, 'runtime/work-sessions.json'), JSON.stringify({ w: { model: first.model, path: 'private' } }))
      await channel({ action: 'activity', run: { ...run, role: 'worker', session: 'w', status: 'completed', tokens: 31 } })
      const snapshot = await status()
      expect(snapshot).toMatchObject({ workers: [{ session: 'w', run: { tokens: 31 } }], emotion: { emotion: '好奇' } })
      expect(JSON.stringify(snapshot)).not.toContain('private')
      expect(await domain.execute('memory', { botId }, context)).not.toHaveProperty('emotion')
    }
    pipe.emit('close')
    expect(await status()).toMatchObject({ agents: expect.arrayContaining([expect.objectContaining({ run: expect.objectContaining({ status: 'disconnected' }) })]) })
    if (mode === 'cognition') {
      expect(first.settings.autoMemory).toBe(true)
      first.settings.autoMemory = false
    }
    first.settings.mainThinkingLevel = 'off'
    await (await bots.get(botId)).save(first)
    await bots.shutdown()
    bots = open()
    expect(await bots.list()).toMatchObject([{ botId, name: '旅伴', mode }])
    expect(await bots.open(botId)).toMatchObject({ cwd, sessionId: first.sessionId, sessionPath: first.sessionPath, settings: { mainThinkingLevel: 'off', contextTurns: 7, contextTokens: 25000 } })
    expect((await bots.open(botId)).settings.autoMemory).toBe(mode === 'cognition' ? false : undefined)
    expect(bots.sessionDirectory(cwd)).toBe(join(home, 'sessions'))
  } finally {
    await bots.shutdown()
    await visibility.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
