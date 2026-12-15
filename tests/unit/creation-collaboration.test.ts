import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { duplexPair } from 'node:stream'
import { type JsonObject, validateToolArguments } from '@earendil-works/pi-ai'
import type { ExtensionToolContext } from '@earendil-works/pi-coding-agent'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../src/host/native/business/creation'
import { createCreationPeople } from '../../src/host/native/business/creation-people'
import { createNativeBusinessService } from '../../src/host/native/business/registry'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../src/host/policy-pipe'
import { createCodexImageGenerator, type CodexImageGenerator } from '../../src/main/agent/codex-image-transport'
import { createCreationTool } from '../../src/main/agent/creation-tool'
import { runDreamina } from '../../src/main/creation/dreamina'
import { permissionExecutionCategories, ToolPermissionStore } from '../../src/main/tool-permissions'
import { PACKAGE_EXT, type CreationActor, type CreationCommand, type CreationProject, type OpenProject } from '../../src/shared/creation'
import { makeStaticPng } from '../fixtures/static-png'

vi.mock('../../src/main/agent/codex-image-transport', async original => ({
  ...await original<typeof import('../../src/main/agent/codex-image-transport')>(), createCodexImageGenerator: vi.fn()
}))
vi.mock('../../src/main/creation/dreamina', async original => ({
  ...await original<typeof import('../../src/main/creation/dreamina')>(), runDreamina: vi.fn()
}))

const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const png = (width: number) => makeStaticPng(width, 32)
const target = ({ id, revision }: Pick<CreationProject, 'id' | 'revision'>) => ({ projectId: id, revision })

function editor(userData: string) {
  const agentDir = join(userData, 'sdk')
  const sources = {
    session: { cwd: userData, sessionPath: join(agentDir, 'session.jsonl'), sessionId: 'writer' },
    bot: { cwd: userData, sessionPath: join(agentDir, 'bot.jsonl'), sessionId: 'artist' }
  }
  const people = createCreationPeople({
    destinations: async () => [{ cwd: userData, title: '绘本' }],
    sessions: async () => [{ id: 'writer', path: sources.session.sessionPath, preview: '编剧' }],
    bots: { list: async () => [{ botId: 'artist', name: '画师', status: 'active', mode: 'direct' }],
      botIdForSession: path => path === sources.bot.sessionPath ? 'artist' : undefined }
  })
  const committed = vi.fn()
  const domain = createCreationDomain({ userData, agentDir, ...people, committed, changed() {} })
  const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
  onTestFinished(service.shutdown)
  let intentRevision = 0
  async function send<T = OpenProject>(operation: string, args: CreationCommand['args'] = {}) {
    const { payload } = await service.request(JSON.stringify({ domain: 'creation', target: null, operation, args, intentRevision: ++intentRevision }))
    const { error } = payload as { error?: string }
    if (error) throw new Error(`${operation}: ${error}`)
    return payload as T
  }
  return { send, sources, domain, committed, shutdown: service.shutdown }
}

// Each synthetic caller owns a separate in-memory policy pipe into the same editor.
async function connect({ domain, sources }: ReturnType<typeof editor>, kind: CreationActor['kind'], store: ToolPermissionStore) {
  const source = sources[kind], { cwd } = source
  const [server, client] = duplexPair()
  const owner = attachPolicyOwnerPipe(server, { cwd, store, assertCurrent() {}, questions: async () => ({ timeoutMinutes: null }),
    authorize: async () => () => {}, creation: { enabled: domain.enabled, call: command => domain.call(source, command) } })
  const { channel, ready } = connectPermissionRuntimeChannel(client)
  onTestFinished(async () => {
    await channel.shutdown()
    await owner.confirmProcessExit()
    client.destroy()
  })
  await Promise.all([owner.ready, ready])
  const tool = createCreationTool(channel.creation!.call)
  let serial = 0
  return async (op: string, args: JsonObject) => {
    const id = `${kind}-${++serial}`
    const input = validateToolArguments(tool, { type: 'toolCall', name: tool.name, id, arguments: { op, args } })
    const { leaseId } = await channel.beginExecution({ cwd, toolName: tool.name, toolCallId: id,
      categories: permissionExecutionCategories(tool.name, input, cwd) })
    try {
      const result = await tool.execute(id, input, undefined, undefined, {} as ExtensionToolContext)
      const part = result.content[0]
      if (part.type !== 'text') throw new Error('缺少工程数据')
      return JSON.parse(part.text) as Pick<CreationProject, 'id' | 'revision' | 'entities' | 'jobs'>
    } finally { await channel.endExecution(leaseId) }
  }
}

local('会话和智能体接力生图：仅发送最终图到已有工程，关闭后保留两端数据，异地仅凭工程包还原整条引用链', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-协作-'))
  const directory = join(root, '片场'), profile = join(root, '本机')
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  const seed = editor(join(root, '外部'))
  const initial = await seed.send('create', { directory, name: '画册' })
  const existing = await seed.send('entities.save', { ...target(initial.project), entity: { id: 'hero', name: '旧城', typeId: 'scene' } })
  await seed.shutdown()

  const host = editor(profile), { send } = host
  const { project: a } = await send('create', { directory, name: '设定' })
  const { project: b } = await send('import', { file: existing.entry.file })
  expect(b).toEqual(existing.project)
  const store = new ToolPermissionStore(() => profile)
  onTestFinished(() => store.shutdown())
  const session = await connect(host, 'session', store), bot = await connect(host, 'bot', store)
  const { people } = await send<{ people: CreationActor[] }>('people')
  await send('grants.set', { ...target(a), grants: people })
  const artists = people.filter(person => person.kind === 'bot')
  await send('grants.set', { ...target(b), grants: artists })
  const paths = ['春装', '冬装', '提灯', '新提灯'].map(name => join(directory, `${name}.png`))
  await Promise.all(paths.map((path, i) => writeFile(path, png(40 + i))))
  const { project: imported } = await send('assets.import', { ...target(a), paths: paths.slice(0, 3) })
  const [spring, winter, lamp] = imported.assets
  const cast = await session('batch', { ...target(imported), edits: [
    { op: 'entities.save', args: { entity: { id: 'hero', typeId: 'character', name: '小满', variants: [
      { name: '春装', coverId: spring.id, values: { 服装: '青衫' } }, { name: '冬装', coverId: winter.id, values: { 服装: '白裘' } }
    ] } } },
    { op: 'entities.save', args: { entity: { typeId: 'prop', name: '提灯', coverId: lamp.id, values: { 材质: '铜' } } } }
  ] })
  expect(cast.revision).toBe(imported.revision + 1)
  const undone = await bot('undo', target(cast))
  expect(undone.entities).toEqual([])
  const restored = await session('redo', target(undone))
  expect(restored.entities).toEqual(cast.entities)

  const codex = vi.fn<CodexImageGenerator>().mockResolvedValue({ bytes: png(64), width: 64, height: 32 })
  vi.mocked(createCodexImageGenerator).mockReturnValue(codex)
  const first = await session('generate.prepare', { ...target(restored), inputs: [
    { provider: 'codex', kind: 'image', prompt: '@小满·春装 手持 @提灯', assetIds: [] }
  ] })
  expect(codex).not.toHaveBeenCalled()
  const { project: sketch } = await send('generate.confirm', { ...target(first), ids: [first.jobs[0].id] })
  expect(sketch.jobs[0]).toMatchObject({ status: 'done', origin: '会话 · 绘本 · 编剧', input: { prompt: expect.stringContaining('青衫') } })
  expect(codex.mock.calls[0][0].images?.map(image => Buffer.from(image.bytes))).toEqual([png(40), png(42)])
  const shared = await bot('open', { projectId: a.id })
  expect(shared.jobs[0].outputId).toEqual(expect.any(String))
  expect(shared.jobs[0]).not.toHaveProperty('references')
  const second = await bot('generate.prepare', { ...target(shared), inputs: [
    { provider: 'dreamina', kind: 'image', prompt: '按前图改为 @小满·冬装 手持 @提灯', assetIds: [shared.jobs[0].outputId!, winter.id, lamp.id] }
  ] })
  expect(runDreamina).not.toHaveBeenCalled()
  const ids = [second.jobs[1].id]
  const download = join(directory, '取回.png')
  await writeFile(download, png(96))
  vi.mocked(runDreamina)
    .mockImplementationOnce(async (_, job) => ({ status: 'quoted', quote: '7 积分', remote: { ...job.remote, ceiling: '7' } }))
    .mockImplementationOnce(async (_, job) => ({ status: 'submitted', remote: job.remote }))
    .mockImplementationOnce(async (_, job) => ({ status: 'submitted', remote: { ...job.remote, resourceId: 'image' } }))
    .mockImplementationOnce(async (_, job) => ({ status: 'done', remote: job.remote, file: download }))
  const { project: quoted } = await send('generate.confirm', { ...target(second), ids })
  expect(quoted.jobs[1]).toMatchObject({ status: 'quoted', quote: '7 积分', origin: '智能体 · 画师', input: { prompt: expect.stringContaining('白裘') } })
  const { project: submitted } = await send('generate.confirm', { ...target(quoted), ids })
  const ready = await bot('generate.status', { ...target(submitted), ids })
  const { project: done } = await send('generate.confirm', { ...target(ready), ids })
  expect(done.jobs[1]).toMatchObject({ status: 'done', outputId: expect.any(String), remote: { resourceId: 'image' } })
  const { project: source } = await send('assets.relink', { ...target(done), id: lamp.id, path: paths[3] })
  const transfer = { ...target(source), targetId: b.id, assetIds: [done.jobs[1].outputId!] }
  await expect(session('transfer', transfer)).rejects.toThrow('授权')
  const sent = await bot('transfer', transfer)
  expect(sent).toMatchObject({ id: b.id, revision: b.revision + 1 })
  expect(host.committed).toHaveBeenLastCalledWith(target(sent))
  const { project: copy } = await send('open', target(sent))
  expect(copy.entities[0]).toEqual(b.entities[0])
  expect(copy.assets).toHaveLength(5)
  expect(copy.jobs).toHaveLength(2)
  const file = join(root, `画册${PACKAGE_EXT}`)
  await send('pack', { ...target(copy), file })
  await send('configure', { enabled: false, recentLimit: 1 })
  await expect(send('home')).rejects.toThrow('关闭')
  await expect(bot('open', { projectId: b.id })).rejects.toThrow('Policy owner denied operation')
  await host.shutdown()

  const again = editor(profile)
  expect(await again.send('settings')).toMatchObject({ settings: { enabled: false, recentLimit: 1 } })
  await again.send('configure', { enabled: true })
  const home = await again.send('home')
  for (const [project, grants] of [[source, people], [copy, artists]] as const) {
    const open = await again.send('open', target(project))
    expect(open).toMatchObject({ project, grants })
    const { id, thumbnail } = project.assets.find(asset => asset.width === 96)!
    expect(dirname(thumbnail!)).toBe(join(dirname(open.entry.file), 'Cache'))
    expect((await readFile(thumbnail!)).readUInt32BE(16)).toBe(96)
    expect(home).toMatchObject({ recent: expect.arrayContaining([
      expect.objectContaining({ projectId: project.id, kind: 'entity', name: '小满' }),
      expect.objectContaining({ projectId: project.id, kind: 'image', id, thumbnail })
    ]) })
  }
  await again.shutdown()
  await rename(directory, join(root, '离线'))

  const remote = editor(join(root, '异地'))
  const unpacked = await remote.send('unpack', { file, directory: join(root, '收件') })
  expect(unpacked).toMatchObject({ grants: [], project: { entities: copy.entities } })
  expect(unpacked.project.id).not.toBe(b.id)
  const { assets, entities, jobs } = unpacked.project
  const hero = entities.find(entity => entity.typeId === 'character')!, prop = entities.find(entity => entity.typeId === 'prop')!
  expect(hero.id).not.toBe('hero')
  const bytes = (path: string) => readFile(join(dirname(unpacked.entry.file), path))
  const byId = (id?: string) => assets.find(asset => asset.id === id)!
  expect(await bytes(byId(prop.coverId).path)).toEqual(png(43))
  const base = jobs.find(job => job.input.provider === 'codex')!, final = jobs.find(job => job.input.provider === 'dreamina')!
  for (const [i, job] of [base, final].entries()) {
    const look = hero.variants[i], output = byId(job.outputId)
    expect(output).toMatchObject({ jobId: job.id, width: i ? 96 : 64, height: 32 })
    expect(await bytes(output.path)).toEqual(png(output.width!))
    expect(await bytes(byId(look.coverId).path)).toEqual(png(40 + i))
    expect(job.input.entities).toEqual([{ entityId: hero.id, variantId: look.id }, { entityId: prop.id }])
    expect(job.input.assetIds).toEqual([...(i ? [base.outputId] : []), look.coverId, prop.coverId])
    expect(job.references!.map(ref => ref.id)).toEqual(job.input.assetIds)
    expect(await Promise.all(job.references!.map(ref => bytes(ref.path)))).toEqual(i ? [png(64), png(41), png(42)] : [png(40), png(42)])
    expect(job).not.toHaveProperty('remote')
    expect(job).not.toHaveProperty('origin')
  }
  expect(final.references![0].jobId).toBe(base.id)
  expect(codex).toHaveBeenCalledOnce()
  expect(vi.mocked(runDreamina).mock.calls.map(call => call[2])).toEqual(['confirm', 'confirm', 'status', 'confirm'])
})
