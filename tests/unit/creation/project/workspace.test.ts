import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../../../src/host/native/business/creation'
import { createCreationPeople } from '../../../../src/host/native/business/creation-people'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { runCodex } from '../../../../src/main/creation/codex'
import { runDreamina } from '../../../../src/main/creation/dreamina'
import { PACKAGE_EXT, type CreationActor, type CreationCommand, type CreationProject, type GenerationJob, type OpenProject } from '../../../../src/shared/creation'
import { makeStaticPng } from '../../../fixtures/static-png'

vi.mock('../../../../src/main/creation/media', () => ({ describeMedia: async () => ({ kind: 'image', width: 1, height: 1 }) }))
vi.mock('../../../../src/main/creation/codex', () => ({ runCodex: vi.fn() }))
vi.mock('../../../../src/main/creation/dreamina', async original => ({
  ...await original<typeof import('../../../../src/main/creation/dreamina')>(), runDreamina: vi.fn(), dreaminaCapabilities: vi.fn()
}))

const target = ({ id, revision }: CreationProject) => ({ projectId: id, revision })

async function saveImage({ entry }: OpenProject, job: GenerationJob) {
  const result = join(dirname(entry.file), job.input.provider === 'codex' ? 'assets' : 'Cache', `${job.id}.png`)
  await mkdir(dirname(result), { recursive: true })
  await writeFile(result, makeStaticPng(), { flag: 'wx' })
  return result
}

async function moveProject(file: string, directory: string) {
  await rename(dirname(file), directory)
  return join(directory, basename(file))
}

async function withCast() {
  const host = await fixture()
  await host.grant(host.a, 'session', 'bot')
  const paths = ['立绘.png', '提灯.png'].map(name => join(host.root, name))
  await Promise.all(paths.map((path, i) => writeFile(path, makeStaticPng(i + 1))))
  const { project: imported } = await host.send<OpenProject>('assets.import', { ...target(host.a), paths })
  const edits = [
    { id: 'hero', typeId: 'character', name: '阿岚', coverId: imported.assets[0].id, variants: [
      { id: 'winter', name: '冬装', values: { 服装: '白斗篷' } },
      { id: 'summer', name: '夏装', values: { 服装: '蓝短袖' } }
    ] },
    { id: 'lamp', typeId: 'prop', name: '提灯', coverId: imported.assets[1].id, values: { 材质: '黄铜' } }
  ].map(entity => ({ op: 'entities.save', args: { entity } }))
  const { project } = await host.send<OpenProject>('batch', { ...target(imported), edits }, 'session')
  return { ...host, imported, project }
}

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-creation-workspace-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const userData = join(root, 'profile'), agentDir = join(root, 'sdk')
  await Promise.all([mkdir(userData), mkdir(agentDir)])
  const sources = {
    session: { cwd: root, sessionPath: join(agentDir, 'chat.jsonl'), sessionId: 'chat' },
    bot: { cwd: root, sessionPath: join(agentDir, 'bot.jsonl'), sessionId: 'bot-chat' }
  }
  const directory = createCreationPeople({
    destinations: async () => [{ cwd: root, title: '片场' }],
    sessions: async () => Object.values(sources).map(s => ({ path: s.sessionPath, id: s.sessionId, preview: '分镜' })),
    bots: { list: async () => [{ botId: 'director', name: '导演', status: 'active', mode: 'direct' }],
      botIdForSession: path => path === sources.bot.sessionPath ? 'director' : undefined }
  })
  const committed = vi.fn()
  function start() {
    const domain = createCreationDomain({ userData, agentDir, ...directory, committed, changed() {} })
    const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
    return { domain, service }
  }
  let host = start(), intentRevision = 0
  onTestFinished(() => host.service.shutdown())
  async function restart() {
    await host.service.shutdown()
    host = start()
  }
  async function send<T = unknown>(op: string, args: CreationCommand['args'] = {}, caller?: keyof typeof sources): Promise<T> {
    const reply = caller ? await host.domain.call(sources[caller], { op, args }) : (await host.service.request(JSON.stringify({
      domain: 'creation', target: null, operation: op, args, intentRevision: ++intentRevision
    }))).payload
    const error = (reply as { error?: string })?.error
    if (error) throw new Error(error)
    return reply as T
  }
  const open = async (projectId: string, caller?: keyof typeof sources) => (await send<OpenProject>('open', { projectId }, caller)).project
  const create = async (name: string) => (await send<OpenProject>('create', { directory: root, name })).project
  const a = await create('角色库'), b = await create('短片')
  const { people } = await send<{ people: CreationActor[] }>('people', target(a))
  const grant = (project: CreationProject, ...kinds: CreationActor['kind'][]) => send('grants.set', {
    ...target(project), grants: people.filter(person => kinds.includes(person.kind))
  })
  await grant(a, 'session')
  await grant(b, 'bot')
  return { root, a, b, people, grant, open, send, restart, committed, enabled: () => host.domain.enabled() }
}

it('切换工程时按会话与智能体分别授权，关闭模块并重启后保留设置、工程和授权，撤回即时生效', async () => {
  const { a, b, people, grant, open, send, restart, enabled } = await fixture()
  expect(people.map(person => person.kind).sort()).toEqual(['bot', 'session'])
  expect(await send('settings')).toMatchObject({ settings: { installed: true, enabled: true } })
  expect(await send('home', {}, 'session')).toMatchObject({ entries: [{ id: a.id }] })
  expect(await send('home', {}, 'bot')).toMatchObject({ entries: [{ id: b.id }] })
  await expect(open(b.id, 'session')).rejects.toThrow()
  await expect(open(a.name, 'bot')).rejects.toThrow()
  await send('rename', { ...target(a), name: '人物设定' })
  expect((await open(b.id)).name).toBe(b.name)
  await send('configure', { enabled: false, recentLimit: 5 })
  expect(enabled()).toBe(false)
  await expect(open(b.id)).rejects.toThrow()
  await restart()
  expect(await send('settings')).toMatchObject({ settings: { enabled: false, recentLimit: 5 } })
  await expect(open(a.id, 'session')).rejects.toThrow()
  await send('configure', { enabled: true })
  expect(enabled()).toBe(true)
  const restored = await open('人物设定', 'session')
  expect(restored.id).toBe(a.id)
  expect((await open(b.name, 'bot')).id).toBe(b.id)
  await grant(restored)
  await expect(open(a.id, 'session')).rejects.toThrow()
  expect((await open(b.id, 'bot')).id).toBe(b.id)
  await grant(b)
  await expect(open(b.id, 'bot')).rejects.toThrow()
})

it('窗口、会话与智能体共用修订和撤销栈，变体草案仅经窗口确认才调用模拟生成器', async () => {
  const { a, grant, open, send, restart, committed } = await fixture()
  await grant(a, 'session', 'bot')
  const session = await open(a.name, 'session'), bot = await open(a.id, 'bot')
  const entity = { id: 'hero', typeId: 'character', name: '阿岚', values: { 年龄: 20, 服装: '短袖' }, variants: [{ name: '冬装', values: { 服装: '白斗篷' } }] }
  await send('entities.save', { ...target(session), entity }, 'session')
  const edited = await open(a.id)
  await expect(send('entities.save', { ...target(bot), entity: { ...entity, name: '旧稿' } }, 'bot')).rejects.toThrow(/版本|冲突|修订/)
  expect(await open(a.id)).toEqual(edited)
  await send('undo', target(edited))
  const undone = await open(a.id, 'bot')
  expect(undone.entities).toEqual([])
  await send('redo', target(undone), 'bot')
  const current = await open(a.id)
  expect(current.entities).toEqual(edited.entities)
  const [hero] = current.entities
  await send('generate.prepare', { ...target(current), inputs: [
    { provider: 'codex', kind: 'image', prompt: '@阿岚·冬装 走进雪地', assetIds: [] }
  ] }, 'bot')
  const draft = await open(a.id)
  expect(draft.jobs).toMatchObject([{ status: 'draft', input: { entities: [{ entityId: hero.id, variantId: hero.variants[0].id }],
    prompt: expect.stringContaining('白斗篷') } }])
  const confirm = { ...target(draft), ids: [draft.jobs[0].id] }
  await expect(send('generate.confirm', confirm, 'bot')).rejects.toThrow()
  expect(runCodex).not.toHaveBeenCalled()
  vi.mocked(runCodex).mockImplementationOnce(saveImage)
  await send('generate.confirm', confirm)
  await restart()
  const done = await open(a.id, 'session')
  expect(done.jobs).toMatchObject([{ status: 'done', outputId: done.assets[0].id }])
  expect(runCodex).toHaveBeenCalledOnce()
  expect(committed.mock.calls).toEqual([[target(edited)], [target(current)], [target(draft)]])
})

it('发送实体需要两端授权，复制变体原件并更新跨工程首页，解包恢复内容且授权留在原工程', async () => {
  const { root, a, b, grant, open, send, committed } = await fixture()
  const path = join(root, '立绘.png'), bytes = makeStaticPng()
  await writeFile(path, bytes)
  await send('assets.import', { ...target(a), paths: [path] })
  const imported = await open(a.id)
  const [image] = imported.assets
  await send('entities.save', { ...target(imported), entity: {
    typeId: 'character', name: '阿岚', variants: [{ name: '冬装', coverId: image.id, assetIds: [image.id] }]
  } }, 'session')
  const source = await open(a.id)
  const transfer = { ...target(source), targetId: b.id, entityIds: [source.entities[0].id] }
  await expect(send('transfer', transfer, 'session')).rejects.toThrow()
  expect(await open(b.id)).toEqual(b)
  await grant(b, 'session', 'bot')
  await send('transfer', transfer, 'session')
  const copy = await open(b.id)
  expect(committed.mock.calls).toEqual([[target(source)], [target(copy)]])
  expect(await open(a.id)).toEqual(source)
  expect(copy.assets).toHaveLength(1)
  expect(copy.assets[0].id).not.toBe(image.id)
  expect(copy.assets[0].thumbnail).not.toBe(image.thumbnail)
  expect(await readFile(copy.assets[0].thumbnail!)).toEqual(bytes)
  expect(copy.entities[0].id).not.toBe(source.entities[0].id)
  expect(copy.entities[0].variants).toMatchObject([{ name: '冬装', coverId: copy.assets[0].id, assetIds: [copy.assets[0].id] }])
  expect(await send('home')).toMatchObject({ recent: expect.arrayContaining([source, copy].map(project => expect.objectContaining({
    projectId: project.id, id: project.entities[0].id, kind: 'entity', thumbnail: project.assets[0].thumbnail
  }))) })
  const file = join(root, `短片${PACKAGE_EXT}`)
  await send('pack', { ...target(copy), file })
  const { entry, project } = await send<OpenProject>('unpack', { file, directory: join(root, '恢复') })
  expect(project.id).not.toBe(b.id)
  expect(project.entities).toEqual(copy.entities)
  expect(await readFile(join(dirname(entry.file), project.assets[0].path))).toEqual(bytes)
  await expect(open(project.id, 'bot')).rejects.toThrow()
  expect((await open(b.id, 'bot')).entities).toEqual(copy.entities)
})

it('会话与智能体在同一工程各拟两种服务的草案，按阶段合并确认，重连后仍用原件且每项只提交一次', async () => {
  const { root, project, open, send, restart, grant, committed } = await withCast()
  const [portrait, lamp] = project.assets
  for (const [caller, look, origin] of [['session', '冬装', '会话 · 片场 · 分镜'], ['bot', '夏装', '智能体 · 导演']] as const) {
    const current = await open(project.id, caller)
    const inputs = ['codex', 'dreamina'].map(provider => ({ provider, kind: 'image', prompt: `@阿岚·${look} 举起 @提灯`, assetIds: [] }))
    const { project: prepared } = await send<OpenProject>('generate.prepare', { ...target(current), inputs }, caller)
    expect(prepared.jobs.slice(-2)).toMatchObject(inputs.map(({ provider }) => ({ origin, status: 'draft', input: {
      provider, assetIds: [portrait.id, lamp.id], entities: [{ entityId: 'hero', variantId: look === '冬装' ? 'winter' : 'summer' }, { entityId: 'lamp' }]
    } })))
    expect(committed).toHaveBeenLastCalledWith(target(prepared))
  }
  const drafts = await open(project.id)
  const codexIds = drafts.jobs.filter(j => j.input.provider === 'codex').map(j => j.id)
  const dreams = drafts.jobs.filter(j => j.input.provider === 'dreamina'), ids = dreams.map(j => j.id)
  expect(dreams.map(j => j.remote)).toMatchObject(ids.map(() => ({ projectId: project.id, mode: 'i2i', submitId: expect.any(String) })))
  expect(dreams[0].remote!.submitId).not.toBe(dreams[1].remote!.submitId)
  const replacement = join(root, '新版.png')
  await writeFile(replacement, makeStaticPng(3))
  await send('assets.relink', { ...target(drafts), id: portrait.id, path: replacement })
  await restart()
  const relinked = await open(project.id)
  expect(relinked.jobs).toEqual(drafts.jobs)
  expect(relinked.assets[0].path).not.toBe(portrait.path)
  expect(await readFile(relinked.assets[0].thumbnail!)).toEqual(makeStaticPng(3))
  expect(runCodex).not.toHaveBeenCalled()
  expect(runDreamina).not.toHaveBeenCalled()

  vi.mocked(runCodex).mockImplementationOnce(saveImage).mockImplementationOnce(saveImage)
  const ceilings = ['12', '19']
  // Generation updates the job in place after the adapter returns. Capture its state at dispatch.
  const stages: (string | undefined)[][] = []
  const stage = (action: string, status: GenerationJob['status']) => dreams.map((job, i) =>
    [action, status, job.remote!.submitId, status === 'draft' ? undefined : ceilings[i]])
  vi.mocked(runDreamina).mockImplementation(async (view, job, action) => {
    const { remote, status } = job
    stages.push([action, status, remote?.submitId, remote?.ceiling])
    if (action === 'status') return { status: 'submitted', remote: { ...remote, resourceId: `result-${job.id}` } }
    if (status === 'draft') {
      const ceiling = ceilings[ids.indexOf(job.id)]
      return { status: 'quoted', quote: `${ceiling} 积分`, remote: { ...remote, ceiling, draftVersion: '1', model: '画笔' } }
    }
    if (status === 'quoted') return { status: 'submitted', remote }
    if (status === 'submitted' && remote?.resourceId) return { status: 'done', remote, file: await saveImage(view, job) }
    throw new Error('意外的即梦操作')
  })
  onTestFinished(() => { vi.mocked(runDreamina).mockReset() })
  const { project: rendered } = await send<OpenProject>('generate.confirm', { ...target(relinked), ids: [...codexIds, codexIds[0]] })
  expect(rendered.jobs.map(j => j.status)).toEqual(['done', 'draft', 'done', 'draft'])
  const upload = { ...target(rendered), ids: [...ids, ids[0]] }
  await expect(send('generate.confirm', upload, 'session')).rejects.toThrow('窗口')
  expect(runDreamina).not.toHaveBeenCalled()
  const { project: quoted } = await send<OpenProject>('generate.confirm', upload)
  await expect(send('generate.confirm', upload)).rejects.toThrow('版本')
  expect(stages).toEqual(stage('confirm', 'draft'))
  expect(quoted.jobs.filter(j => ids.includes(j.id))).toMatchObject(ceilings.map(ceiling => ({
    status: 'quoted', quote: `${ceiling} 积分`, remote: { ceiling }, input: { model: '画笔' }
  })))
  for (const [view, job] of [...vi.mocked(runCodex).mock.calls, ...vi.mocked(runDreamina).mock.calls]) {
    expect(view.project.assets).toEqual([portrait, lamp])
    expect(job.input.prompt).toContain(job.origin?.startsWith('会话') ? '白斗篷' : '蓝短袖')
    expect(job.input.prompt).toContain('黄铜')
  }
  expect(await readFile(drafts.assets[0].thumbnail!)).toEqual(makeStaticPng())

  const payment = { ...target(quoted), ids: [...ids, ids[1]] }
  await expect(send('generate.confirm', payment, 'bot')).rejects.toThrow('窗口')
  await restart()
  const { entry, project: submitted } = await send<OpenProject>('generate.confirm', payment)
  expect(submitted.jobs.map(j => j.status)).toEqual(['done', 'submitted', 'done', 'submitted'])
  await expect(send('generate.confirm', payment)).rejects.toThrow('版本')
  await grant(submitted, 'session')
  const file = await moveProject(entry.file, join(root, '新片场'))
  await send('relocate', { projectId: project.id, file })
  await restart()
  expect((await open(project.id, 'session')).jobs).toEqual(submitted.jobs)
  const query = { ...target(submitted), ids }
  await send('generate.confirm', query)
  await expect(send('generate.status', query, 'bot')).rejects.toThrow('授权')
  expect(stages).toEqual([...stage('confirm', 'draft'), ...stage('confirm', 'quoted')])
  const { project: ready } = await send<OpenProject>('generate.status', query, 'session')
  expect(committed).toHaveBeenLastCalledWith(target(ready))
  expect(ready.assets).toHaveLength(4)
  expect(ready.jobs.filter(j => ids.includes(j.id))).toMatchObject(ids.map(id => ({ status: 'submitted', remote: { resourceId: `result-${id}` } })))
  const retrieve = { ...target(ready), ids }
  await expect(send('generate.confirm', retrieve, 'session')).rejects.toThrow('窗口')
  const { project: done } = await send<OpenProject>('generate.confirm', retrieve)
  await restart()
  await send('generate.confirm', { ...target(done), ids: [...codexIds, ...ids] })
  expect(await open(project.id)).toEqual(done)
  expect(done.assets).toHaveLength(6)
  for (const job of done.jobs) {
    const output = done.assets.find(asset => asset.jobId === job.id)!
    expect(job).toMatchObject({ status: 'done', outputId: output.id })
    expect(await readFile(output.thumbnail!)).toEqual(makeStaticPng())
  }
  expect(runCodex).toHaveBeenCalledTimes(2)
  expect(stages).toEqual([
    ...stage('confirm', 'draft'), ...stage('confirm', 'quoted'), ...stage('status', 'submitted'), ...stage('confirm', 'submitted')
  ])
})

it('A 创建并整批编辑双造型角色和道具，迁移后恢复历史；B 重新登记同名工程，独立授权并按 ID 协作', async () => {
  const A = await withCast(), B = await fixture()
  const { project, imported } = A
  expect(project.revision).toBe(imported.revision + 1)
  expect(project.entities).toMatchObject([{ id: 'hero', variants: [{ name: '冬装' }, { name: '夏装' }] }, { id: 'lamp', typeId: 'prop' }])
  expect(A.committed).toHaveBeenCalledExactlyOnceWith(target(project))
  const saved = await A.send<OpenProject>('save', target(project))
  expect(saved).toMatchObject({ canUndo: true, lastEdit: { revision: project.revision, action: 'edit' } })
  expect(JSON.parse(await readFile(saved.entry.file, 'utf8'))).toEqual(project)
  await expect(A.send('save', target(imported))).rejects.toThrow('版本已更新')
  const { entry } = await A.send<OpenProject>('open', target(project))
  const moved = join(B.root, '迁入'), file = await moveProject(entry.file, moved)
  expect(await A.send('home')).toMatchObject({ notice: expect.stringContaining(project.name) })
  const restored = await A.send<OpenProject>('relocate', { projectId: project.id, file })
  expect(restored).toMatchObject({ entry: { file }, canUndo: true, grants: A.people })
  for (const [i, asset] of restored.project.assets.entries()) {
    expect(asset.thumbnail).toBe(join(moved, asset.path))
    expect(await readFile(asset.thumbnail!)).toEqual(makeStaticPng(i + 1))
  }
  await A.restart()
  expect(await A.open(project.id, 'bot')).toEqual(project)
  const { project: undone } = await A.send<OpenProject>('undo', target(project), 'bot')
  expect(undone.entities).toEqual([])
  expect(undone.assets).toEqual(project.assets)
  const { project: redone } = await A.send<OpenProject>('redo', target(undone), 'session')
  expect(redone.entities).toEqual(project.entities)
  expect(A.committed.mock.calls).toEqual([[target(project)], [target(undone)], [target(redone)]])

  await B.send('import', { file })
  const registered = await B.send<OpenProject>('import', { file })
  expect(registered).toMatchObject({ project: { id: project.id, revision: redone.revision }, grants: [], canUndo: false, lastEdit: null })
  expect(await B.send('home')).toMatchObject({ entries: [{ id: project.id }, { id: B.b.id }, { id: B.a.id }] })
  await expect(B.open(project.id, 'bot')).rejects.toThrow('授权')
  expect((await B.open(project.name, 'session')).id).toBe(B.a.id)
  await B.grant(redone, 'session', 'bot')
  await expect(B.open(project.name, 'session')).rejects.toThrow('工程重名')
  const shared = await B.open(project.name, 'bot')
  expect(shared).toEqual(redone)
  const { project: changed } = await B.send<OpenProject>('entities.save', { ...target(shared), entity: {
    ...shared.entities[1], values: { 材质: '磨砂玻璃' }
  } }, 'bot')
  expect(B.committed).toHaveBeenCalledExactlyOnceWith(target(changed))
  await B.restart()
  expect(await B.open(project.id, 'session')).toEqual(changed)
  expect(await A.open(project.id, 'session')).toEqual(changed)
  expect(await B.open(B.a.id, 'session')).toEqual(B.a)
})
