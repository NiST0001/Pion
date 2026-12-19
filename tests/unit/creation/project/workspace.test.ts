import { mkdir, mkdtemp, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../../../src/host/native/business/creation'
import { createCreationPeople } from '../../../../src/host/native/business/creation-people'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { runCodex } from '../../../../src/main/creation/providers/codex'
import { providerModels, runVisual } from '../../../../src/main/creation/providers'
import { PACKAGE_EXT, type CreationActor, type CreationCommand, type CreationProject, type GenerationJob, type OpenProject } from '../../../../src/shared/creation'
import { makeStaticPng } from '../../../fixtures/static-png'
import { deferred } from '../../support/deferred'

vi.mock('../../../../src/main/creation/media', () => ({ describeMedia: async () => ({ kind: 'image', width: 1, height: 1 }) }))
vi.mock('../../../../src/main/creation/providers/codex', () => ({ runCodex: vi.fn() }))
vi.mock('../../../../src/main/creation/providers', async original => ({
  ...await original<typeof import('../../../../src/main/creation/providers')>(), runVisual: vi.fn(), providerModels: vi.fn()
}))

const target = ({ id, revision }: CreationProject) => ({ projectId: id, revision })

async function saveImage({ entry }: OpenProject, job: GenerationJob) {
  const result = join(dirname(entry.file), job.pendingPng ?? `Cache/${job.id}.png`)
  await mkdir(dirname(result), { recursive: true })
  await writeFile(result, makeStaticPng(), { flag: 'wx' })
  return result
}

async function moveProject(file: string, directory: string) {
  await rename(dirname(file), directory)
  return join(directory, basename(file))
}

it('确认删除工程只移除所选工程和工程内原件，外部文件、无关文件与其他工程保留', async () => {
  const { root, a, b, send, open, restart } = await fixture()
  const source = join(root, '风.png')
  await writeFile(source, '风')
  const { project, entry } = await send<OpenProject>('assets.import', { ...target(a), paths: [source] })
  const inside = join(dirname(entry.file), project.assets[0].path)
  const other = join(dirname(entry.file), '备注.txt')
  await writeFile(other, '保留')
  const { deletion } = await send<{ deletion: Record<string, unknown> }>('deletePreview', { projectId: a.id })
  expect(deletion).toMatchObject({ ...target(project), file: entry.file, assets: 1 })
  await expect(send('deleteProject', { ...deletion, revision: a.revision })).rejects.toThrow('版本')
  await expect(send('deleteProject', { ...deletion, file: source })).rejects.toThrow('路径')
  expect(await readFile(inside, 'utf8')).toBe('风')
  const reply = await send<{ entries: { id: string }[] }>('deleteProject', deletion)
  expect(reply.entries.map(e => e.id)).toEqual([b.id])
  for (const file of [entry.file, inside]) await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await readFile(other, 'utf8')).toBe('保留')
  expect(await readFile(source, 'utf8')).toBe('风')
  await restart()
  await expect(open(a.id)).rejects.toThrow('找不到')
  expect((await open(b.id)).id).toBe(b.id)
})

it('确认删除视频项目保留库内原件并可撤销', async () => {
  const { root, a, send } = await fixture()
  const sequence = { id: 'film', name: '风', width: 1280, height: 720, fps: 24, fpsDen: 1, sampleRate: 48000 }
  const saved = await send<OpenProject>('sequences.save', { ...target(a), sequence })
  const source = join(root, '风.png')
  await writeFile(source, '风')
  const { project } = await send<OpenProject>('assets.import', { ...target(saved.project), paths: [source], folderId: 'video:film' })
  const removed = await send<OpenProject>('sequences.remove', { ...target(project), sequenceId: 'film' })
  expect(removed.project.sequences).toEqual([])
  expect(removed.project.assets[0].id).toBe(project.assets[0].id)
  expect(await readFile(join(dirname(removed.entry.file), removed.project.assets[0].path), 'utf8')).toBe('风')
  const restored = await send<OpenProject>('undo', target(removed.project))
  expect(restored.project.sequences[0]).toMatchObject(sequence)
  expect(restored.project.assets[0].folderId).toBe('video:film')
})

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
  const committed = vi.fn(), progress = vi.fn()
  function start() {
    const domain = createCreationDomain({ userData, agentDir, ...directory, committed, progress, changed() {} })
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
  return { root, a, b, people, grant, open, send, restart, committed, progress, enabled: () => host.domain.enabled() }
}

it('重新打开工程沿即梦原编号自动取回苹果，图像目录只入库一次', async () => {
  const { a, send, open, restart, committed } = await fixture()
  const visual = vi.mocked(runVisual).mockReset()
  const remote = { threadId: 'thread', runId: 'apple' }
  visual.mockResolvedValueOnce({ status: 'submitted', remote })
    .mockResolvedValueOnce({ status: 'submitted', remote: { ...remote, ready: 'true' } })
    .mockImplementationOnce(async (view, job) => ({ status: 'submitted', remote, file: await saveImage(view, job) }))
  const image = { provider: 'jimeng-novel', model: 'fixture', kind: 'image', prompt: '苹果', assetIds: [] }
  const submitted = await send<OpenProject & { notice?: string }>('generate.confirm', { ...target(a), image })
  expect(submitted.notice).toBeUndefined()
  expect(submitted.project.jobs[0].status).toBe('submitted')
  await restart()
  const delivered = deferred<void>()
  committed.mockImplementationOnce(() => delivered.resolve())
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    await open(a.id)
    await open(a.id)
    await vi.advanceTimersByTimeAsync(5000)
    await delivered.promise
    const project = await open(a.id)
    for (const op of ['playback.live', 'generate.preview']) {
      expect(await send(op, target(a))).toEqual({ staleProject: { id: a.id, revision: project.revision } })
    }
    expect(project.jobs).toMatchObject([{ status: 'done', outputId: project.assets[0].id }])
    expect(committed).toHaveBeenCalledWith(expect.objectContaining({
      job: expect.objectContaining({ id: project.jobs[0].id, running: false })
    }))
    expect(project.assets).toMatchObject([{ folderId: 'output:image', jobId: project.jobs[0].id }])
    await vi.advanceTimersByTimeAsync(5000)
    expect(visual.mock.calls.map(([, , action]) => action)).toEqual(['confirm', 'status', 'confirm'])
    expect(visual.mock.calls[2][1]).toMatchObject({ status: 'submitted', remote })
  } finally { vi.useRealTimers(); visual.mockReset() }
})

it('新导入原件按画布和图像分层，同名画布分开，改名删除沿各自目录', async () => {
  const { root, a, send } = await fixture()
  const path = join(root, '树.png')
  await writeFile(path, makeStaticPng())
  let view = await send<OpenProject>('nodes.edit', { ...target(a), edits: [
    { op: 'canvas.add', id: 'other', name: '画布 1' }
  ] })
  const edit = async (op: string, args: Record<string, unknown>) => {
    view = await send<OpenProject>(op, { ...target(view.project), ...args })
  }
  for (const folderId of ['canvas:default', 'canvas:other', 'image']) await edit('assets.import', { paths: [path], folderId })
  const [first, second, image] = view.project.assets
  expect([first.path, second.path, image.path]).toEqual(['assets/画布/画布 1/素材/树.png', 'assets/画布/画布 1 (2)/素材/树.png', 'assets/图像/素材/树.png'])
  const ids = [second.id]
  await edit('assets.update', { ids, name: '森林' })
  expect(view.project.assets[1].path).toBe('assets/画布/画布 1 (2)/素材/森林.png')
  const file = (name: string) => readFile(join(dirname(view.entry.file), name))
  const renamed = view.project.assets[1].path
  expect(await file(renamed)).toEqual(await readFile(path))
  await edit('assets.delete', { ids })
  await expect(file(renamed)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await file(first.path)).toEqual(await file(image.path))
})

it('素材改名同步工程原件，重名保留两份，撤销重做沿真实路径', async () => {
  const { root, a, send, restart } = await fixture()
  const paths = [join(root, '海浪.01.png'), join(root, '海面.png')]
  await Promise.all(paths.map((file, i) => writeFile(file, makeStaticPng(i + 1))))
  const initial = await send<OpenProject>('assets.import', { ...target(a), paths })
  const [asset, other] = initial.project.assets
  const ids = [asset.id]
  const directory = dirname(initial.entry.file)
  const before = join(directory, asset.path), after = join(directory, 'assets/落日.png')
  await expect(send('assets.update', { ...target(initial.project), ids, name: '海面.png' })).rejects.toThrow('同名')
  expect(await readFile(join(directory, other.path))).toEqual(await readFile(paths[1]))
  const renamed = await send<OpenProject>('assets.update', { ...target(initial.project), ids, name: '落日' })
  expect(renamed.project.assets[0]).toMatchObject({ id: asset.id, path: 'assets/落日.png', name: '落日.png' })
  expect(await readFile(after)).toEqual(await readFile(paths[0]))
  await expect(readFile(before)).rejects.toMatchObject({ code: 'ENOENT' })
  await restart()
  const undone = await send<OpenProject>('undo', target(renamed.project))
  expect(await readFile(before)).toEqual(await readFile(paths[0]))
  await expect(readFile(after)).rejects.toMatchObject({ code: 'ENOENT' })
  const redone = await send<OpenProject>('redo', target(undone.project))
  expect(redone.project.assets[0].path).toBe('assets/落日.png')
  expect(await readFile(after)).toEqual(await readFile(paths[0]))
  await expect(readFile(before)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('删除工程素材原件和所有链接，保留外部文件、独立副本和实体引用', async () => {
  const { root, a, send, open } = await fixture()
  const source = join(root, '外部.png')
  const bytes = makeStaticPng()
  await writeFile(source, bytes)
  const imported = await send<OpenProject>('assets.import', { ...target(a), paths: [source] })
  const [asset] = imported.project.assets
  const ids = [asset.id]
  const linked = await send<OpenProject>('assets.update', { ...target(imported.project), ids, link: 'image' })
  const both = await send<OpenProject>('assets.update', { ...target(linked.project), ids, link: 'canvas:default' })
  const unlinked = await send<OpenProject>('assets.update', { ...target(both.project), ids, unlink: 'image' })
  expect(unlinked.project.assets).toEqual([{ ...asset, links: ['canvas:default'] }])
  expect(await readFile(join(dirname(imported.entry.file), asset.path))).toEqual(bytes)
  const copy = await send<OpenProject>('assets.copy', { ...target(unlinked.project), ids, folderId: 'image' })
  const entity = await send<OpenProject>('entities.save', { ...target(copy.project),
    entity: { name: '远景', typeId: 'prop', coverId: asset.id } })
  const file = join(dirname(imported.entry.file), asset.path)
  await expect(send('assets.delete', { ...target(copy.project), ids })).rejects.toThrow('版本')
  expect(await readFile(file)).toEqual(bytes)
  await send('assets.delete', { ...target(entity.project), ids })
  const project = await open(a.id)
  await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await readFile(source)).toEqual(bytes)
  expect(project.assets.map(a => a.id)).toEqual([copy.project.assets[1].id])
  expect(await readFile(join(dirname(imported.entry.file), project.assets[0].path))).toEqual(bytes)
  expect(project.entities[0].coverId).toBe(asset.id)
  expect(project.deletedAssets).toMatchObject([{ id: asset.id, name: asset.name }])
  const undone = await send<OpenProject>('undo', target(project))
  expect(undone.project.entities).toEqual([])
  expect(undone.project.assets.map(a => a.id)).toEqual([copy.project.assets[1].id])
  const redone = await send<OpenProject>('redo', target(undone.project))
  expect(redone.project.entities[0].coverId).toBe(asset.id)
  expect(redone.project.assets.map(a => a.id)).toEqual([copy.project.assets[1].id])
})

it('复制文件夹保留空子目录，原件独立且内部链接跟随副本', async () => {
  const { root, a, send } = await fixture()
  const source = join(root, '海.png')
  await writeFile(source, makeStaticPng())
  let project = a
  const edit = async (op: string, args: Record<string, unknown>) => {
    project = (await send<OpenProject>(op, { ...target(project), ...args })).project
  }
  await edit('assets.createFolder', { name: '景' })
  const parent = 'folder:景'
  for (const name of ['图', '空']) await edit('assets.createFolder', { name, parent })
  await edit('assets.import', { paths: [source], folderId: 'folder:图' })
  await edit('assets.update', { ids: [project.assets[0].id], link: parent })
  await edit('assets.copy', { sourceFolder: parent, folderId: 'folder:' })
  const [original, copy] = project.assets
  expect(copy.path).toBe('assets/景 (2)/图/海.png')
  expect(copy.id).not.toBe(original.id)
  expect(copy.links).toEqual(['folder:景 (2)'])
  expect(project.folderLocations?.some(f => f.name === '空' && f.parent === 'folder:景 (2)')).toBe(true)
  await expect(edit('assets.copy', { sourceFolder: parent, folderId: 'folder:图' })).rejects.toThrow('目标目录')
})

it('自建目录移动和改名沿真实父级，快捷入口只跳转，递归删除只处理子树原件', async () => {
  const { root, a, send } = await fixture()
  type View = OpenProject & { createdFolder: string; assetTree: { id: string; parent: string; shortcut?: boolean }[] }
  let view = await send<View>('assets.createFolder', { ...target(a), name: '风景' })
  const parent = view.createdFolder
  const step = async (op: string, args: Record<string, unknown>) => {
    view = await send<View>(op, { ...target(view.project), ...args })
  }
  expect(view.assetTree.some(t => t.id === 'folder:' || t.id === 'folders')).toBe(false)
  await step('assets.createFolder', { parent, name: '海' })
  const id = view.createdFolder
  const source = join(root, '海.png')
  await writeFile(source, makeStaticPng())
  await step('assets.import', { paths: [source], folderId: id })
  expect(view.project.assets[0].path).toBe('assets/风景/海/海.png')
  await step('folders.edit', { id: parent, action: 'rename', name: '自然' })
  expect(view.project.assets[0].path).toBe('assets/自然/海/海.png')
  await step('folders.edit', { id: parent, action: 'move', parent: 'image' })
  expect(view.project.assets[0].path).toBe('assets/图像/素材/自然/海/海.png')
  await expect(step('folders.edit', { id: parent, action: 'move', parent: id })).rejects.toThrow('目标目录')
  for (let i = 0; i < 2; i++) await step('folders.edit', { id, action: 'link', parent: 'folder:' })
  expect(view.assetTree.filter(t => t.shortcut)).toMatchObject([{ id, parent: '' }])
  await step('folders.edit', { id, action: 'unlink', parent: 'folder:' })
  expect(view.assetTree.some(t => t.shortcut)).toBe(false)
  await step('assets.import', { paths: [source] })
  const [inside, outside] = view.project.assets
  await step('assets.update', { ids: [outside.id], link: id })
  await step('assets.update', { ids: [inside.id], link: 'image' })
  await step('folders.edit', { id, action: 'link', parent: 'folder:' })
  await step('folders.delete', { id: parent })
  expect(view.project.assets).toEqual([outside])
  expect(view.assetTree.some(t => t.id === id || t.id === parent)).toBe(false)
  await expect(readdir(join(dirname(view.entry.file), 'assets/图像/素材/自然'))).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await readFile(join(dirname(view.entry.file), outside.path))).toEqual(makeStaticPng())
})

it('素材库保留空文件夹，撤销、重做、打包后仍可按目录导入', async () => {
  const { root, a, open, restart, send, progress } = await fixture()
  const name = '远景', folder = { id: `folder:${name}`, name }
  type Library = OpenProject & { assetFolders: typeof folder[] }
  const created = await send<Library>('assets.createFolder', { ...target(a), name: ` ${name} ` })
  const directory = (p: Library) => readdir(join(dirname(p.entry.file), 'assets', name))
  expect(await directory(created)).toEqual([])
  expect(created.assetFolders).toContainEqual(folder)
  expect(created.project.assets).toEqual([])
  await restart()
  expect((await open(a.id)).libraryFolders).toEqual([name])
  await expect(send('assets.createFolder', { ...target(created.project), name })).rejects.toThrow('同名')
  const undone = await send<Library>('undo', target(created.project))
  await expect(directory(undone)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(undone.assetFolders).not.toContainEqual(folder)
  const restored = await send<Library>('redo', target(undone.project))
  const file = join(root, '空目录' + PACKAGE_EXT)
  await send('pack', { ...target(restored.project), file })
  const unpacked = await send<Library>('unpack', { directory: root, file })
  expect(await directory(restored)).toEqual([])
  expect(await directory(unpacked)).toEqual([])
  expect(unpacked.assetFolders).toContainEqual(folder)
  const paths = [join(root, '山.png'), join(root, '海.png')]
  await Promise.all(paths.map(path => writeFile(path, makeStaticPng())))
  const imported = await send<Library>('assets.import', { ...target(unpacked.project), folderId: folder.id, paths })
  expect(imported.project.assets.map(asset => asset.folder)).toEqual([name, name])
  const ticket = progress.mock.calls[0][0].ticket
  expect(progress.mock.calls).toEqual([[{ ticket, frame: 0, total: 2 }], [{ ticket, frame: 1, total: 2 }]])
  expect(imported.assetFolders.filter(f => f.id === folder.id)).toEqual([folder])
  const [source] = imported.project.assets
  const ids = [source.id]
  const linked = await send<Library>('assets.update', { ...target(imported.project), ids, link: 'image' })
  const moved = await send<Library>('assets.move', { ...target(linked.project), ids, from: 'image', folderId: 'folder:' })
  expect(moved.project.assets[0]).toMatchObject({ folder: name, links: ['folder:'] })
  const copy = await send<Library>('assets.copy', { ...target(moved.project), ids, folderId: 'image' })
  const duplicate = copy.project.assets[2]
  expect(source.path).toBe('assets/远景/山.png')
  const shifted = await send<Library>('assets.move', { ...target(copy.project), ids, folderId: 'image' })
  const read = (path: string) => readFile(join(dirname(shifted.entry.file), path))
  const movedPath = 'assets/图像/素材/山 (2).png'
  expect(shifted.project.assets[0].path).toBe(movedPath)
  expect(await read(movedPath)).toEqual(await readFile(paths[0]))
  await expect(read(source.path)).rejects.toMatchObject({ code: 'ENOENT' })
  await restart()
  const back = await send<Library>('undo', target(shifted.project))
  expect(await read(source.path)).toEqual(await readFile(paths[0]))
  await expect(read(movedPath)).rejects.toMatchObject({ code: 'ENOENT' })
  const again = await send<Library>('redo', target(back.project))
  expect(await read(movedPath)).toEqual(await readFile(paths[0]))
  expect(duplicate).toMatchObject({ name: '山.png', path: 'assets/图像/素材/山.png', folderId: 'image' })
  expect(duplicate.id).not.toBe(source.id)
  expect(duplicate.path).not.toBe(source.path)
  expect(duplicate.links).toBeUndefined()
  const unshifted = await send<Library>('undo', target(again.project))
  expect((await send<Library>('undo', target(unshifted.project))).project.assets).toEqual(moved.project.assets)
})

it('专属目录按身份隔离，同一原件可跨图像、视频和画布链接，撤销与打包保留归属', async () => {
  const { root, a, open, restart, send } = await fixture()
  type Library = OpenProject & { assetFolders: { id: string; name: string }[] }
  let p = a
  const edit = async (op: string, args: Record<string, unknown>) => {
    const view = await send<Library>(op, { ...target(p), ...args })
    p = view.project
    return view
  }
  const video = { name: '海', width: 640, height: 480, fps: 25, fpsDen: 1, sampleRate: 48000 }
  await edit('sequences.save', { sequence: { ...video, id: 'one' } })
  const library = await edit('sequences.save', { sequence: { ...video, id: 'two' } })
  expect(library).toMatchObject({ assetDirectories: {
    'video:one': 'assets/视频/海/素材', 'video:two': 'assets/视频/海 (2)/素材', image: 'assets/图像/素材'
  } })
  const { assetFolders } = library
  expect(assetFolders).toEqual(expect.arrayContaining([
    { id: 'image', name: '图像/素材' }, { id: 'video:one', name: '视频/海/素材' }, { id: 'video:two', name: '视频/海/素材' },
    { id: 'canvas:default', name: '画布/画布 1/素材' }
  ]))
  const path = join(root, '浪.png')
  await writeFile(path, makeStaticPng())
  await edit('assets.import', { paths: [path], folderId: 'video:one' })
  const [source] = p.assets
  const ids = [source.id]
  expect(source).toMatchObject({ folder: '视频/海/素材', folderId: 'video:one', path: 'assets/视频/海/素材/浪.png' })
  expect(await send('home')).toMatchObject({ recent: expect.not.arrayContaining([expect.objectContaining({ id: source.id })]) })
  for (const link of ['image', 'image', 'video:one', 'video:two', 'canvas:default']) await edit('assets.update', { ids, link })
  expect(p.assets).toEqual([{ ...source, links: ['image', 'video:two', 'canvas:default'] }])
  expect(await send('home')).toMatchObject({ recent: expect.arrayContaining([expect.objectContaining({ id: source.id })]) })
  await edit('sequences.save', { sequence: { ...p.sequences[0], name: '海/天' } })
  expect(p.assets[0].folder).toBe('视频/海/天/素材')
  expect(p.assets[0].path).toBe('assets/视频/海_天/素材/浪.png')
  await edit('timeline.edit', { sequenceId: 'two', edits: [{ op: 'clip.add', args: {
    trackId: p.sequences[1].tracks[0].id, start: 0, duration: 25, assetId: source.id
  } }] })
  await edit('assets.update', { ids, unlink: 'video:two' })
  expect(p.assets[0].links).toEqual(['image', 'canvas:default'])
  expect(p.sequences[1].tracks[0].clips[0].assetId).toBe(source.id)
  await restart()
  await edit('undo', {})
  expect(p.assets[0].links).toContain('video:two')
  await edit('redo', {})
  await edit('nodes.edit', { edits: [{ op: 'canvas.add', id: 'dup', from: 'default', name: '稿' },
    { op: 'canvas.remove', id: 'default' }] })
  expect(p.assets[0].links).toEqual(['image', 'canvas:dup'])
  expect((await open(p.id)).assets).toEqual(p.assets)
  const file = join(root, '素材目录' + PACKAGE_EXT)
  await send('pack', { ...target(p), file })
  const unpacked = await send<Library>('unpack', { directory: root, file })
  expect(unpacked.project.assets).toMatchObject([{ id: source.id, folderId: 'video:one', links: ['image', 'canvas:dup'] }])
  await expect(edit('assets.update', { ids, link: 'canvas:default' })).rejects.toThrow('目录')
})

it('同名生成片段分目录，片段与节点改名只移动各自的输出，撤销恢复', async () => {
  const { root, a, send } = await fixture()
  let p = a
  const edit = async (op: string, args: Record<string, unknown>) => {
    const view = await send<OpenProject>(op, { ...target(p), ...args })
    p = view.project
    return dirname(view.entry.file)
  }
  const dir = await edit('sequences.save', { sequence: { id: 's', name: '短片', width: 640, height: 480, fps: 25, fpsDen: 1, sampleRate: 48000 } })
  const trackId = p.sequences[0].tracks[0].id
  await edit('timeline.edit', { sequenceId: 's', edits: ['g', 'h'].map((id, i) => ({
    op: 'generation.add', args: { trackId, id, name: '海', start: 500 * i }
  })) })
  await edit('nodes.edit', { edits: [{ op: 'add', kind: 'image', id: 'n', x: 0, y: 0, name: '树' }] })
  const file = join(root, '图.png')
  await writeFile(file, makeStaticPng())
  for (const folderId of ['video:s', 'output:video:s/g', 'output:video:s/h', 'canvas:default', 'output:node:n']) {
    await edit('assets.import', { paths: [file], folderId })
  }
  const before = p.assets.map(a => a.path)
  expect(before).toEqual(['assets/视频/短片/素材/图.png', 'assets/视频/短片/输出/海/图.png',
    'assets/视频/短片/输出/海 (2)/图.png', 'assets/画布/画布 1/素材/图.png', 'assets/画布/画布 1/输出/树/图.png'])
  await edit('timeline.edit', { sequenceId: 's', edits: [{ op: 'track.set', args: { trackId: 'h', name: '山' } }] })
  await edit('nodes.edit', { edits: [{ op: 'set', id: 'n', name: '林' }] })
  expect(p.assets.map(a => a.path)).toEqual([before[0], before[1], 'assets/视频/短片/输出/山/图.png', before[3], 'assets/画布/画布 1/输出/林/图.png'])
  for (const asset of p.assets) expect(await readFile(join(dir, asset.path))).toEqual(makeStaticPng())
  await edit('undo', {})
  await edit('undo', {})
  expect(p.assets.map(a => a.path)).toEqual(before)
  for (const path of before) expect(await readFile(join(dir, path))).toEqual(makeStaticPng())
})

it('节点按连线顺序保存；撤销恢复删除的线路，重开和打包保留画布', async () => {
  const { a, root, open, restart, send } = await fixture()
  const add = (id: string, kind: string, x: number) => ({ op: 'add', id, kind, x, y: 40 })
  const link = (from: string, id: string) => ({ op: 'connect', from, id })
  const edits = [add('i', 'image', 0), add('v', 'video', 300), add('a', 'audio', -300), add('b', 'video', 600),
    link('i', 'v'), link('a', 'v'), link('v', 'b')]
  expect(a.nodes).toBeUndefined()
  await expect(send('nodes.edit', { ...target(a), edits }, 'session')).rejects.toThrow('创作窗口')
  const { project } = await send<OpenProject>('nodes.edit', { ...target(a), edits })
  const change = (edits: unknown[]) => send<OpenProject>('nodes.edit', { ...target(project), edits })
  expect(project.nodes?.[1].inputs).toEqual(['i', 'a'])
  await expect(change([link('v', 'i')])).rejects.toThrow('图像')
  await expect(change([link('i', 'a')])).rejects.toThrow('音频')
  await expect(change([link('i', 'v')])).rejects.toThrow('已连接')
  await expect(change([{ op: 'move', id: 'i', x: 123, y: 0 }, link('b', 'a')])).rejects.toThrow('循环')
  expect((await open(a.id)).nodes).toEqual(project.nodes)
  const { project: changed } = await change([{ op: 'disconnect', id: 'v', from: 'i' }, { op: 'move', id: 'i', x: 30, y: -7, width: 288, height: 190 },
    { op: 'set', id: 'i', prompt: '风景' }, { op: 'remove', id: 'v' }])
  expect(changed.nodes).toMatchObject([{ id: 'i', x: 30, y: -7, width: 288, height: 190, prompt: '风景' }, { id: 'a' }, { id: 'b', inputs: [] }])
  await restart()
  expect((await open(a.id)).nodes).toEqual(changed.nodes)
  const { project: restored } = await send<OpenProject>('undo', target(changed))
  expect(restored.nodes).toEqual(project.nodes)
  const file = join(root, '画布' + PACKAGE_EXT)
  await send('pack', { ...target(restored), file })
  expect((await send<OpenProject>('unpack', { directory: root, file })).project.nodes).toEqual(project.nodes)
  expect((await send<OpenProject>('redo', target(restored))).project.nodes).toEqual(changed.nodes)
})

it('节点文件夹按 ID 嵌套，改名和归类保留跨层连线，删除时只提升直属内容', async () => {
  const { root, a, open, restart, send } = await fixture()
  const edit = async (p: CreationProject, ...edits: unknown[]) =>
    (await send<OpenProject>('nodes.edit', { ...target(p), edits })).project
  const add = (id: string, kind: string, x: number, folderId?: string) =>
    ({ op: 'add', id, kind, x, y: 5, name: id, folderId })
  const p = await edit(a, add('outer', 'folder', 0), add('inner', 'folder', 40, 'outer'),
    add('a', 'image', 60), add('b', 'video', 120, 'inner'), { op: 'connect', id: 'b', from: 'a' })
  const placed = await edit(p, { op: 'set', id: 'a', name: '  首帧 ', folderId: 'outer' },
    { op: 'set', id: 'inner', name: '视频' }, { op: 'move', id: 'inner', x: 18, y: 22 })
  expect(placed.nodes).toMatchObject([{ id: 'a', name: '首帧', folderId: 'outer' }, { id: 'b', inputs: ['a'] }])
  expect(placed.nodeFolders?.[1]).toMatchObject({ name: '视频', folderId: 'outer', x: 18, y: 22 })
  await expect(edit(placed, { op: 'set', id: 'outer', folderId: 'inner' })).rejects.toThrow('子文件夹')
  await expect(edit(placed, { op: 'connect', id: 'inner', from: 'a' })).rejects.toThrow('重新选择节点')
  const lifted = await edit(placed, { op: 'remove', id: 'outer' })
  expect(lifted.nodes?.[0].folderId).toBeUndefined()
  expect(lifted.nodeFolders?.[0].folderId).toBeUndefined()
  expect(lifted.nodes?.[1]).toMatchObject({ folderId: 'inner', inputs: ['a'] })
  await restart()
  expect((await open(a.id)).nodeFolders).toEqual(lifted.nodeFolders)
  const { project } = await send<OpenProject>('undo', target(lifted))
  const contents = { nodeFolders: placed.nodeFolders, nodes: placed.nodes }
  expect(project).toMatchObject(contents)
  expect((await send<OpenProject>('copy', { ...target(project), directory: root, name: '目录副本' })).project).toMatchObject(contents)
  const file = join(root, '节点文件夹' + PACKAGE_EXT)
  await send('pack', { ...target(project), file })
  expect((await send<OpenProject>('unpack', { directory: root, file })).project).toMatchObject(contents)
  expect((await send<OpenProject>('redo', target(project))).project.nodeFolders).toEqual(lifted.nodeFolders)
})

it('多张节点画布共用素材，按画布复制连线与目录、删除、撤销和打包', async () => {
  const { root, project, restart, open, send } = await withCast()
  const edit = async (p: CreationProject, ...edits: unknown[]) =>
    (await send<OpenProject>('nodes.edit', { ...target(p), edits })).project
  const original = await edit(project,
    { op: 'add', kind: 'folder', id: 'f', name: '场景', x: 10, y: 20 },
    { op: 'add', kind: 'folder', id: 's', folderId: 'f', name: '海', x: 10, y: 20 },
    { op: 'add', kind: 'image', id: 'i', folderId: 's', x: 10, y: 20 },
    { op: 'set', id: 'i', assetId: project.assets[0].id },
    { op: 'add', kind: 'video', id: 'v', x: 300, y: 20 }, { op: 'connect', from: 'i', id: 'v' })
  const first = original.nodeCanvases![0].id
  const branch = await edit(original, { op: 'set', id: 'v', prompt: '日出' },
    { op: 'canvas.rename', id: first, name: '原稿' }, { op: 'canvas.add', id: 'b', from: first, name: '备选' })
  expect(branch.nodeCanvases).toEqual([{ id: first, name: '原稿' }, { id: 'b', name: '备选' }])
  const [outer, inner] = branch.nodeFolders!.slice(2)
  const [image, video] = branch.nodes!.slice(2)
  expect(new Set([...branch.nodes!, ...branch.nodeFolders!].map(n => n.id)).size).toBe(8)
  expect(inner).toMatchObject({ folderId: outer.id, canvasId: 'b' })
  expect(image).toMatchObject({ folderId: inner.id, canvasId: 'b', assetId: project.assets[0].id })
  expect(video).toMatchObject({ inputs: [image.id], prompt: '日出', canvasId: 'b' })
  await expect(edit(branch, { op: 'connect', id: video.id, from: 'i' })).rejects.toThrow('同一画布')
  await expect(edit(branch, { op: 'set', id: 'v', folderId: outer.id })).rejects.toThrow('同一画布')
  const blank = await edit(branch, { op: 'canvas.add', id: 'c', name: '空白' },
    { op: 'add', id: 'a', canvasId: 'c', kind: 'audio', x: 0, y: 0 })
  const removed = await edit(blank, { op: 'canvas.remove', id: first })
  expect(removed.nodes?.map(n => n.id)).toEqual([image.id, video.id, 'a'])
  expect(removed.nodeFolders).toEqual([outer, inner])
  await restart()
  expect((await open(project.id)).nodeCanvases).toEqual(removed.nodeCanvases)
  const { project: restored } = await send<OpenProject>('undo', target(removed))
  const contents = { nodes: blank.nodes, nodeFolders: blank.nodeFolders, nodeCanvases: blank.nodeCanvases }
  expect(restored).toMatchObject(contents)
  const file = join(root, '多画布' + PACKAGE_EXT)
  await send('pack', { ...target(restored), file })
  expect((await send<OpenProject>('unpack', { directory: root, file })).project).toMatchObject(contents)
  expect((await send<OpenProject>('copy', { ...target(restored), directory: root, name: '画布副本' })).project).toMatchObject(contents)
  const { project: redone } = await send<OpenProject>('redo', target(restored))
  const cleared = await edit(redone, { op: 'canvas.remove', id: 'b' }, { op: 'canvas.remove', id: 'c' })
  expect(cleared.nodeCanvases).toHaveLength(1)
  expect(cleared.nodes).toEqual([])
  expect(cleared.assets).toHaveLength(project.assets.length)
})

it('节点连线将上游产物交给下一次预览，重做和固定素材保留真实结果', async () => {
  const { root, imported, project, open, send } = await withCast()
  onTestFinished(() => { vi.mocked(runCodex).mockReset(); vi.mocked(runVisual).mockReset() })
  const [a, b] = imported.assets
  const edits = [
    ...['a', 'b', 'art', 'movie', 'sound'].map((id, i) => ({ op: 'add', id, x: 250 * i, y: 0,
      kind: i < 3 ? 'image' : i === 3 ? 'video' : 'audio' })),
    { op: 'set', id: 'a', assetId: a.id }, { op: 'set', id: 'b', assetId: b.id },
    { op: 'set', id: 'art', prompt: '细雨中的提灯' },
    { op: 'set', id: 'movie', prompt: '推近', settings: { provider: 'jimeng-novel', model: 'fixture', duration: 5 } },
    { op: 'set', id: 'sound', prompt: '雨滴', settings: { provider: 'local', mode: 'sfx' } },
    { op: 'connect', id: 'art', from: 'b' }, { op: 'connect', id: 'art', from: 'a' },
    { op: 'connect', id: 'movie', from: 'art' }]
  const { project: ready } = await send<OpenProject>('nodes.edit', { ...target(project), edits })
  const args = { ...target(ready), nodeId: 'art' }
  await expect(send('generate.preview', { ...args, nodeId: 'movie' })).rejects.toThrow('第 1 路输入')
  await expect(send('generate.confirm', args, 'session')).rejects.toThrow('创作窗口')
  expect(await send('generate.preview', args)).toMatchObject({
    generationPreview: { input: { prompt: '细雨中的提灯', assetIds: [b.id, a.id] } }
  })
  expect((await open(ready.id)).jobs).toHaveLength(0)
  vi.mocked(runCodex).mockImplementationOnce(saveImage)
  type View = OpenProject & { nodeOutputs: Record<string, string> }
  const { project: done, nodeOutputs } = await send<View>('generate.confirm', args)
  const output = done.assets.at(-1)!.id
  expect(done.jobs[0]).toMatchObject({ nodeId: 'art', status: 'done', outputId: output })
  expect(nodeOutputs.art).toBe(output)
  const png = `${done.jobs[0].id}.png`
  expect(done.assets.at(-1)).toMatchObject({ folderId: 'output:node:art', folder: '画布/画布 1/输出/03  图像', path: `assets/画布/画布 1/输出/03  图像/${png}` })
  await expect(send('generate.confirm', args)).rejects.toThrow('版本')
  expect(runCodex).toHaveBeenCalledOnce()
  const movie = { ...target(done), nodeId: 'movie' }
  expect(await send('generate.preview', movie)).toMatchObject({
    generationPreview: { input: { prompt: '推近', duration: 5, assetIds: [output] } }
  })
  vi.mocked(runVisual).mockResolvedValueOnce({ status: 'submitted' })
  const { project: submitted } = await send<View>('generate.confirm', movie)
  expect(submitted.jobs[1]).toMatchObject({ nodeId: 'movie', status: 'submitted', input: { assetIds: [output] } })
  const { project: audio } = await send<View>('generate.prepare', { ...target(submitted), nodeId: 'sound' })
  expect(audio.jobs[2]).toMatchObject({ nodeId: 'sound', status: 'draft', input: { provider: 'local', mode: 'sfx' } })
  const pinned = await send<View>('nodes.edit', { ...target(audio), edits: [{ op: 'set', id: 'art', assetId: a.id }] })
  expect(pinned.nodeOutputs.art).toBe(a.id)
  const unpinned = await send<View>('undo', target(pinned.project))
  expect(unpinned.nodeOutputs.art).toBe(output)
  const undone = await send<View>('undo', target(unpinned.project))
  expect(undone.nodeOutputs).toEqual({})
  expect(undone.project.jobs).toHaveLength(3)
  const redone = await send<View>('redo', target(undone.project))
  expect(redone.nodeOutputs.art).toBe(output)
  const copy = await send<View>('copy', { ...target(redone.project), directory: root, name: '画布副本' })
  expect(copy.nodeOutputs.art).toBe(output)
  expect(copy.project.jobs).toMatchObject([{ nodeId: 'art', canvasId: 'default' }])
  const renamed = await send<View>('nodes.edit', { ...target(copy.project), edits: [{ op: 'canvas.rename', id: 'default', name: '远景' }] })
  const readOutput = (view: View) => readFile(join(dirname(view.entry.file), view.project.assets.at(-1)!.path))
  expect(renamed.project.assets.at(-1)).toMatchObject({ id: output, folderId: 'output:node:art', folder: '画布/远景/输出/03  图像', path: `assets/画布/远景/输出/03  图像/${png}` })
  expect(await readOutput(renamed)).toEqual(makeStaticPng())
  await expect(readOutput(copy)).rejects.toMatchObject({ code: 'ENOENT' })
  const moved = await send<View>('nodes.edit', { ...target(redone.project), edits: [{ op: 'canvas.rename', id: 'default', name: '雨景' }] })
  expect(moved.project.jobs[1].references?.[0].path).toBe(`assets/画布/雨景/输出/03  图像/${png}`)
  const removed = await send<View>('nodes.edit', { ...target(renamed.project), edits: [{ op: 'canvas.remove', id: 'default' }] })
  expect(removed.project.assets.at(-1)).toMatchObject({ id: output, folder: '' })
  expect(removed.project.assets.at(-1)?.folderId).toBeUndefined()
  const restored = await send<View>('undo', target(removed.project))
  expect(restored.project.assets.at(-1)).toMatchObject({ id: output, folderId: 'output:node:art', folder: '画布/远景/输出/03  图像' })
  expect(restored.nodeOutputs.art).toBe(output)
  expect(await readOutput(restored)).toEqual(makeStaticPng())
  await expect(send('nodes.edit', { ...target(moved.project), edits: [{ op: 'remove', id: 'movie' }] })).rejects.toThrow('待取回')
  const retired = await send<View>('nodes.edit', { ...target(restored.project), edits: [{ op: 'remove', id: 'art' }] })
  expect(retired.project.jobs).toHaveLength(0)
  expect(retired.project.assets.at(-1)?.path).toBe(restored.project.assets.at(-1)?.path)
  expect(await readOutput(retired)).toEqual(makeStaticPng())
  const back = await send<View>('undo', target(retired.project))
  expect(back.nodeOutputs.art).toBe(output)
  const deleted = await send<View>('history.delete', { ...target(back.project), id: back.project.jobs[0].id, assetId: output })
  expect(deleted.project.jobs).toEqual([])
  expect(deleted.project.assets.some(a => a.id === output)).toBe(false)
  await expect(readOutput(back)).rejects.toMatchObject({ code: 'ENOENT' })
})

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

it.each(['image', 'video'] as const)('%s 模型目录在途时仍可修改和预览片段，只有窗口可确认这一版', async kind => {
  const { a, send } = await fixture()
  onTestFinished(() => { vi.mocked(runVisual).mockReset() })
  const wait = deferred()
  const started = deferred()
  vi.mocked(providerModels).mockImplementationOnce(async () => {
    started.resolve()
    await wait.promise
    return { kind, provider: 'jimeng-novel', models: [] }
  })
  const models = send('providers.models', { ...target(a), kind, provider: 'jimeng-novel' })
  try {
    await started.promise
    const { project } = await send<OpenProject>('sequences.save', { ...target(a), sequence: {
      id: 's', fps: 24, tracks: [{ id: 't', kind: 'aiVideo', start: 0, duration: 120, model: 'fixture', director: { prompt: '微光' } }]
    } })
    const clip = { ...target(project), sequenceId: 's', trackId: 't', provider: 'jimeng-novel' }
    for (const op of ['generate.preview', 'generate.confirm']) {
      await expect(send(op, clip, 'session')).rejects.toThrow('请在创作窗口操作')
    }
    const before = vi.mocked(runVisual).mock.calls.length
    expect(await send('generate.preview', clip)).toMatchObject({ generationPreview: { submissionPrompt: expect.stringContaining('微光') } })
    expect(runVisual).toHaveBeenCalledTimes(before)
    vi.mocked(runVisual).mockResolvedValueOnce({ status: 'draft', error: '请先登录' })
    const confirmed = await send<OpenProject>('generate.confirm', clip)
    expect(confirmed.project.jobs).toMatchObject([{ status: 'failed', error: '请先登录' }])
    expect(runVisual).toHaveBeenCalledTimes(before + 1)
  } finally {
    wait.resolve()
    await models
  }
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
  const cleared = await send<OpenProject>('history.delete', { ...target(done), id: done.jobs[0].id })
  expect(cleared.project.jobs).toEqual([])
  expect(cleared.project.assets[0].id).toBe(done.assets[0].id)
  expect(cleared.project.assets[0].jobId).toBeUndefined()
  expect(await readFile(join(dirname(cleared.entry.file), cleared.project.assets[0].path))).toEqual(makeStaticPng())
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
    const inputs = ['codex', 'jimeng-novel'].map(provider => ({ provider, model: provider === 'codex' ? undefined : '画笔', kind: 'image', prompt: `@阿岚·${look} 举起 @提灯`, assetIds: [] }))
    const { project: prepared } = await send<OpenProject>('generate.prepare', { ...target(current), inputs }, caller)
    expect(prepared.jobs.slice(-2)).toMatchObject(inputs.map(({ provider }) => ({ origin, status: 'draft', input: {
      provider, assetIds: [portrait.id, lamp.id], entities: [{ entityId: 'hero', variantId: look === '冬装' ? 'winter' : 'summer' }, { entityId: 'lamp' }]
    } })))
    expect(committed).toHaveBeenLastCalledWith(target(prepared))
  }
  const drafts = await open(project.id)
  const codexIds = drafts.jobs.filter(j => j.input.provider === 'codex').map(j => j.id)
  const dreams = drafts.jobs.filter(j => j.input.provider === 'jimeng-novel'), ids = dreams.map(j => j.id)
  expect(dreams.map(j => j.remote)).toEqual(ids.map(() => ({ mode: 'i2i' })))
  const replacement = join(root, '新版.png')
  await writeFile(replacement, makeStaticPng(3))
  await send('assets.relink', { ...target(drafts), id: portrait.id, path: replacement })
  await restart()
  const relinked = await open(project.id)
  expect(relinked.jobs).toEqual(drafts.jobs)
  expect(relinked.assets[0].path).not.toBe(portrait.path)
  expect(await readFile(relinked.assets[0].thumbnail!)).toEqual(makeStaticPng(3))
  expect(runCodex).not.toHaveBeenCalled()
  expect(runVisual).not.toHaveBeenCalled()

  vi.mocked(runCodex).mockImplementationOnce(saveImage).mockImplementationOnce(saveImage)
  const stages: (string | undefined)[][] = []
  const stage = (action: string, status: GenerationJob['status']) => ids.map(id =>
    [action, status, id, status === 'draft' ? undefined : `run-${id}`])
  vi.mocked(runVisual).mockImplementation(async (view, job, action) => {
    const { remote, status } = job
    stages.push([action, status, job.id, remote?.runId])
    if (action === 'status') return { status: 'submitted', remote: { ...remote, ready: 'true' } }
    if (status === 'draft') return { status: 'submitted', remote: { ...remote, threadId: 'thread', runId: `run-${job.id}` } }
    if (status === 'submitted' && remote?.ready) return { status: 'submitted', remote, file: await saveImage(view, job) }
    throw new Error('意外的即梦操作')
  })
  onTestFinished(() => { vi.mocked(runVisual).mockReset() })
  const { project: rendered } = await send<OpenProject>('generate.confirm', { ...target(relinked), ids: [...codexIds, codexIds[0]] })
  expect(rendered.jobs.map(j => j.status)).toEqual(['done', 'draft', 'done', 'draft'])
  const upload = { ...target(rendered), ids: [...ids, ids[0]] }
  await expect(send('generate.confirm', upload, 'session')).rejects.toThrow('窗口')
  expect(runVisual).not.toHaveBeenCalled()
  const { entry, project: submitted } = await send<OpenProject>('generate.confirm', upload)
  await expect(send('generate.confirm', upload)).rejects.toThrow('版本')
  expect(stages).toEqual(stage('confirm', 'draft'))
  expect(submitted.jobs.filter(j => ids.includes(j.id))).toMatchObject(ids.map(id => ({
    status: 'submitted', remote: { runId: `run-${id}` }, input: { model: '画笔' }
  })))
  for (const [view, job] of [...vi.mocked(runCodex).mock.calls, ...vi.mocked(runVisual).mock.calls]) {
    expect(view.project.assets).toEqual([portrait, lamp])
    expect(job.input.prompt).toContain(job.origin?.startsWith('会话') ? '白斗篷' : '蓝短袖')
    expect(job.input.prompt).toContain('黄铜')
  }
  expect(await readFile(drafts.assets[0].thumbnail!)).toEqual(makeStaticPng())

  await expect(send('generate.confirm', { ...target(submitted), ids }, 'bot')).rejects.toThrow('窗口')
  await restart()
  expect(submitted.jobs.map(j => j.status)).toEqual(['done', 'submitted', 'done', 'submitted'])
  await grant(submitted, 'session')
  const file = await moveProject(entry.file, join(root, '新片场'))
  await send('relocate', { projectId: project.id, file })
  await restart()
  expect((await open(project.id, 'session')).jobs).toEqual(submitted.jobs)
  const query = { ...target(submitted), ids }
  await send('generate.confirm', query)
  await expect(send('generate.status', query, 'bot')).rejects.toThrow('授权')
  expect(stages).toEqual(stage('confirm', 'draft'))
  const { project: ready } = await send<OpenProject>('generate.status', query, 'session')
  expect(committed).toHaveBeenLastCalledWith(target(ready))
  expect(ready.assets).toHaveLength(4)
  expect(ready.jobs.filter(j => ids.includes(j.id))).toMatchObject(ids.map(id => ({ status: 'submitted', remote: { runId: `run-${id}`, ready: 'true' } })))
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
    ...stage('confirm', 'draft'), ...stage('status', 'submitted'), ...stage('confirm', 'submitted')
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
