import { mkdir, mkdtemp, readFile, rename, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { hoverPreview, libraryHome, projectView } from '../../../../src/main/creation/library'
import { CreationProjects } from '../../../../src/main/creation/projects'
import type { Asset } from '../../../../src/shared/creation'

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-library-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const projects = new CreationProjects(join(root, 'profile'))
  return { root, projects }
}

const image: Asset = { id: 'img', kind: 'image', name: '夜空', path: 'assets/sky.png', thumbnail: 'Cache/small.png',
  tags: [], folder: '', updatedAt: 30 }

it('首页按内容更新时间跨工程直达，保留缺失登记及已移出最近列表的工程', async () => {
  const { root, projects } = await fixture()
  expect(await libraryHome(projects)).toEqual({ entries: [], recent: [] })
  const a = await projects.create(root, '旧作')
  await projects.edit(a.entry.id, a.project.revision, 'window', project => {
    project.assets.push(image, { ...image, id: 'movie', kind: 'video', path: 'assets/movie.mp4', thumbnail: 'Cache/movie.png' })
    project.entities.push({ id: 'hero', name: '小林', typeId: 'character', description: '', values: {}, assetIds: [],
      coverId: image.id, variants: [], updatedAt: 20 })
    project.sequences.push({ id: 'scene', name: '开场', updatedAt: 50, width: 1280, height: 720, fps: 24, fpsDen: 1, sampleRate: 48000,
      tracks: [{ id: 'video', name: '镜头', kind: 'aiVideo', start: 0, duration: 240, clips: [], selectedId: 'movie' }] })
  })
  await projects.forgetRecent(a.entry.id)
  const b = await projects.create(root, '新作')
  await projects.edit(b.entry.id, b.project.revision, 'window', project => {
    project.assets.push({ ...image, updatedAt: 40, thumbnail: undefined })
  })
  const missing = await projects.create(root, '已搬走')
  await rename(dirname(missing.entry.file), join(root, '异地'))
  const entries = await projects.list()
  const home = await libraryHome(projects)
  expect(home.entries).toEqual(entries)
  expect(await projects.list()).toEqual(entries)
  expect(home.notice).toContain(missing.entry.name)
  expect(home.notice).toContain('定位')
  const old = { projectName: '旧作', projectId: a.entry.id }
  // No source file needed to list a film, retire a stale visit, or skip a non-video asset.
  expect(await hoverPreview(projects, { ...old, sequenceId: 'scene', revision: 1 })).toBeNull()
  expect(await hoverPreview(projects, { ...old, assetId: image.id, revision: 2 })).toBeNull()
  expect(home.recent).toEqual([
    { ...old, id: 'scene', revision: 2, updatedAt: 50, kind: 'video', name: '开场', thumbnail: join(root, '旧作/Cache/movie.png') },
    { projectName: '新作', projectId: b.entry.id, id: 'img', updatedAt: 40, kind: 'image', name: '夜空', thumbnail: join(root, '新作/assets/sky.png') },
    { ...old, id: 'img', updatedAt: 30, kind: 'image', name: '夜空', thumbnail: join(root, '旧作/Cache/small.png') },
    { ...old, id: 'hero', updatedAt: 20, kind: 'entity', name: '小林', thumbnail: join(root, '旧作/Cache/small.png') }
  ])
})

it('首页每次只读一次登记，按工程刷新卡片，保留最近顺序并随工作区释放索引', async () => {
  const { root, projects } = await fixture()
  const a = await projects.create(root, '甲')
  const b = await projects.create(root, '乙')
  const registry = join(root, 'profile/creation/projects.json')
  const list = vi.spyOn(projects, 'list')
  const read = vi.spyOn(projects, 'readEntry')
  async function visit(...changed: string[]) {
    list.mockClear()
    read.mockClear()
    const before = await stat(registry, { bigint: true })
    const home = await libraryHome(projects)
    expect(list).toHaveBeenCalledOnce()
    expect(read.mock.calls.map(([entry]) => entry.id)).toEqual(changed)
    expect(await stat(registry, { bigint: true })).toMatchObject({ ino: before.ino, mtimeNs: before.mtimeNs })
    return home
  }
  const aId = a.entry.id, bId = b.entry.id
  const cold = await visit(bId, aId)
  expect(await visit()).toEqual(cold)
  await projects.forgetRecent(bId)
  expect((await visit()).entries.map(entry => [entry.id, entry.openedAt])).toEqual([[aId, a.entry.openedAt], [bId, 0]])
  const edited = await projects.edit(aId, 1, 'window', project => { project.assets.push(image) })
  expect((await visit(aId)).recent).toMatchObject([{ id: image.id, projectName: '甲' }])
  await writeFile(a.entry.file, JSON.stringify({ ...edited.project, name: '改' }))
  expect((await visit(aId)).entries[0].name).toBe('改')
  expect((await visit()).recent).toMatchObject([{ projectName: '改' }])
  const moved = join(root, '搬迁')
  await rename(dirname(a.entry.file), moved)
  await projects.register(join(moved, 'project.oneironproj'), aId)
  expect((await visit(aId)).recent).toMatchObject([{ thumbnail: join(moved, image.thumbnail!) }])
  await rename(moved, join(root, '离线'))
  expect(await visit()).toMatchObject({ notice: expect.stringContaining('改'), recent: [] })
  await rename(join(root, '离线'), moved)
  const restored = await visit(aId)
  const reopened = new CreationProjects(join(root, 'profile'))
  const reload = vi.spyOn(reopened, 'readEntry')
  expect(await libraryHome(reopened)).toEqual(restored)
  expect(reload).toHaveBeenCalledTimes(2)
})

it('展示路径跟随工程重定位，保留相对路径与原件，实体可用模板图片作封面', async () => {
  const { root, projects } = await fixture()
  const a = await projects.create(root, '原位置')
  const original = join(dirname(a.entry.file), image.path)
  await mkdir(dirname(original))
  await writeFile(original, 'original')
  await projects.edit(a.entry.id, a.project.revision, 'window', project => {
    project.assets.push(image, { ...image, id: 'audio', kind: 'audio', thumbnail: undefined, path: 'assets/voice.wav' })
    project.entities.push({ id: 'hero', name: '小林', typeId: 'character', description: '', values: { 三视图: image.id },
      assetIds: ['audio'], variants: [], updatedAt: 40 })
  })
  const moved = join(root, '新位置')
  await rename(dirname(a.entry.file), moved)
  const open = await projects.register(join(moved, 'project.oneironproj'))
  const before = structuredClone(open)
  const view = projectView(open)
  const preview = join(moved, image.thumbnail!)
  expect(view.project.assets[0]).toMatchObject({ path: image.path, thumbnail: preview })
  expect(view.project.assets[1].thumbnail).toBeUndefined()
  const home = await libraryHome(projects)
  expect(home.notice).toBeUndefined()
  expect(home.recent[0]).toMatchObject({ id: 'hero', thumbnail: preview })
  const cache = join(moved, 'Cache/previews.json')
  await mkdir(dirname(cache))
  await writeFile(cache, JSON.stringify({ [image.path]: { thumbnail: 'Cache/restored.png' } }))
  expect((await libraryHome(projects)).recent[0]).toMatchObject({ id: 'hero', thumbnail: join(moved, 'Cache/restored.png') })
  await rm(cache)
  expect(await libraryHome(projects)).toEqual(home)
  expect(open).toEqual(before)
  expect((await projects.open(open.entry.id)).project).toEqual(before.project)
  expect(await readFile(join(moved, image.path), 'utf8')).toBe('original')
})
