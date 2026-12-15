import { mkdir, mkdtemp, readFile, readdir, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { PROJECT_EXT } from '../../../../src/shared/creation'

let root: string
let userData: string
let directory: string
let projects: CreationProjects

beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron-projects-'))
  userData = join(root, 'profile')
  directory = join(root, 'work')
  projects = new CreationProjects(userData)
})
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

it('keeps recent order independent of background reads, and relocates a moved project by ID', async () => {
  const { entry: first } = await projects.create(directory, '短片')
  const { entry: second } = await projects.create(directory, '素材')
  expect(dirname(first.file)).toBe(join(directory, '短片'))
  expect(first.file.endsWith(PROJECT_EXT)).toBe(true)
  expect((await projects.open(first.id)).entry).toEqual(first)
  expect(await projects.list()).toEqual([second, first])
  await projects.open(first.id, true)
  expect((await projects.list()).map(item => item.id)).toEqual([first.id, second.id])
  await projects.forgetRecent(first.id)
  expect(await projects.list()).toEqual([second, { ...first, openedAt: 0 }])
  expect((await projects.open(first.id)).entry.openedAt).toBe(0)
  const moved = join(root, '异地')
  await rename(dirname(first.file), moved)
  const file = join(moved, basename(first.file))
  await projects.register(file)
  await projects.register(file)
  projects = new CreationProjects(userData)
  expect((await projects.list()).map(item => item.id)).toEqual([first.id, second.id])
  expect((await projects.open(first.id)).entry.file).toBe(file)
})

it('copies the directory with independent identity and keeps relative assets and other project fields', async () => {
  const { entry, project } = await projects.create(directory, '原作')
  const media = join(dirname(entry.file), 'media')
  await mkdir(media, { recursive: true })
  await writeFile(join(media, 'plate.png'), 'original')
  await writeFile(entry.file, JSON.stringify({ ...project, extra: { colorSpace: 'sRGB' } }))
  const original = await projects.edit(entry.id, project.revision, 'window', draft => {
    draft.assets.push({ id: 'A', name: '底图', kind: 'image', path: 'media/plate.png', folder: '', tags: [], updatedAt: 1 })
  })
  const copy = await projects.copy(entry.id, directory, '副本')
  expect(copy.entry.id).not.toBe(entry.id)
  expect(copy.project).toMatchObject({ name: '副本', id: copy.entry.id, assets: original.project.assets, extra: { colorSpace: 'sRGB' } })
  expect(projects.history(copy.entry.id)).toEqual({ canUndo: false, canRedo: false })
  const folder = dirname(copy.entry.file)
  expect((await readdir(folder)).filter(name => name.endsWith(PROJECT_EXT))).toEqual([basename(copy.entry.file)])
  expect(await readFile(join(folder, 'media/plate.png'), 'utf8')).toBe('original')
  await writeFile(join(folder, 'media/plate.png'), 'changed')
  expect(await readFile(join(media, 'plate.png'), 'utf8')).toBe('original')
  await expect(projects.copy(entry.id, directory, '副本')).rejects.toMatchObject({ code: 'EEXIST' })
  expect((await projects.open(entry.id)).project).toEqual(original.project)
})

it('undoes an entire actor edit, persists both stacks across reopen and branches at a fresh revision', async () => {
  const { project, entry } = await projects.create(directory, '初稿')
  const id = project.id
  const a = await projects.edit(id, project.revision, 'session:a', async draft => {
    draft.name = '分镜'
    draft.types.push({ id: 'place', name: '地点', fields: [] })
  })
  // Earlier history files recorded the editing actor directly, without a display summary.
  const key = `${a.project.revision}-${a.project.updatedAt}`
  await writeFile(join(userData, 'creation', 'history', `${id}-${key}.json`), JSON.stringify({ origin: 'session:a', before: project, undo: key }))
  projects = new CreationProjects(userData)
  await projects.open(id)
  expect(projects.history(id).lastEdit).toMatchObject({ origin: 'session:a', revision: a.project.revision })
  const b = await projects.edit(id, a.project.revision, 'bot:b', draft => { draft.name = '终稿' })
  expect((await projects.list())[0]).toMatchObject({ id, name: '终稿', file: entry.file })
  const back = await projects.undo(id, b.project.revision)
  expect(back.project).toMatchObject({ name: '分镜', types: a.project.types, revision: b.project.revision + 1 })
  projects = new CreationProjects(userData)
  await projects.open(id)
  expect(projects.history(id)).toEqual({ canUndo: true, canRedo: true,
    lastEdit: { origin: 'bot:b', action: 'undo', revision: back.project.revision, updatedAt: back.project.updatedAt } })
  const initial = await projects.undo(id, back.project.revision)
  expect(initial.project).toMatchObject({ name: '初稿', types: project.types })
  expect(projects.history(id)).toMatchObject({ canUndo: false, canRedo: true, lastEdit: { origin: 'session:a', action: 'undo' } })
  const redoA = await projects.redo(id, initial.project.revision)
  expect(redoA.project).toMatchObject({ name: '分镜', types: a.project.types })
  const redoB = await projects.redo(id, redoA.project.revision)
  expect(redoB.project).toMatchObject({ name: '终稿', revision: b.project.revision + 4 })
  const branch = await projects.undo(id, redoB.project.revision)
  const fork = await projects.edit(id, branch.project.revision, 'window', draft => { draft.name = '另一个结局' })
  await expect(projects.redo(id, fork.project.revision)).rejects.toThrow('重做')
  expect((await projects.list())[0].name).toBe('另一个结局')
  expect(await readFile(entry.file, 'utf8')).not.toContain('session:a')
})

it('checkpoints real jobs and results across ordinary undo, redo and reopen without replaying a draft', async () => {
  const start = await projects.create(directory, '分镜')
  const id = start.entry.id
  start.project.sequences.push({ id: 's', name: '片头', width: 1280, height: 720, fps: 30, fpsDen: 1, sampleRate: 48000,
    updatedAt: 1, tracks: [{ id: 't', kind: 'aiVideo', name: '镜头', start: 0, duration: 30, clips: [] }] })
  const ready = await projects.checkpoint(start)
  expect(ready.project.revision).toBe(2)
  expect(projects.history(id)).toEqual({ canUndo: false, canRedo: false })
  await expect(projects.checkpoint(start)).rejects.toThrow('版本')
  const edited = await projects.edit(id, ready.project.revision, 'session:a', draft => {
    draft.sequences[0].tracks[0].name = '远景'
    draft.jobs.push({ id: 'j', status: 'draft', createdAt: 1, input: {
      kind: 'video', provider: 'dreamina', prompt: '海边', assetIds: [], sequenceId: 's', trackId: 't'
    } })
  })
  Object.assign(edited.project.jobs[0], { status: 'submitted', remote: { taskId: 'confirmed' } })
  const submitted = await projects.checkpoint(edited)
  projects = new CreationProjects(userData)
  await projects.open(id)
  expect(projects.history(id)).toMatchObject({ canUndo: true, canRedo: false,
    lastEdit: { origin: 'session:a', revision: edited.project.revision, action: 'edit' } })
  await expect(projects.edit(id, edited.project.revision, 'window', draft => {
    draft.jobs[0].input.prompt = '雪山'
  }, undefined, true)).rejects.toThrow(/版本冲突.*jobs\[j\]/)
  const back = await projects.undo(id, submitted.project.revision)
  expect(back.project.jobs).toEqual(submitted.project.jobs)
  expect(back.project.sequences[0].tracks[0].name).toBe('镜头')
  Object.assign(back.project.jobs[0], { status: 'done', outputId: 'movie' })
  back.project.assets.push({ id: 'movie', jobId: 'j', kind: 'video', name: '结果', path: 'assets/1.mp4', tags: [], folder: '', updatedAt: 2 })
  Object.assign(back.project.sequences[0].tracks[0], { selectedId: 'movie', versions: ['movie'] })
  back.project.types.push({ id: 'other', name: '旁白', fields: [] })
  const done = await projects.checkpoint(back)
  projects = new CreationProjects(userData)
  const redo = await projects.redo(id, done.project.revision)
  expect(redo.project.sequences[0].tracks[0]).toEqual({ ...done.project.sequences[0].tracks[0], name: '远景' })
  const again = await projects.undo(id, redo.project.revision)
  expect(again.project).toEqual({ ...done.project, revision: done.project.revision + 2, updatedAt: again.project.updatedAt })
  expect((await projects.open(id)).project).toEqual(again.project)
})

it('merges explicit independent local edits once by ID and field, reporting conflicting values without publishing', async () => {
  const { project: { id, revision } } = await projects.create(directory, '人物')
  const seed = await projects.edit(id, revision, 'window', draft => {
    draft.entities = ['甲', '乙'].map(name => ({ id: name, name, typeId: 'character', description: '', values: { 年龄: 18 },
      variants: [], assetIds: [], updatedAt: 1 }))
  })
  await projects.edit(id, seed.project.revision, 'bot:a', draft => {
    draft.entities[0].values.年龄 = 21
    draft.entities[0].updatedAt = 2
    draft.entities.unshift({ ...draft.entities[1], id: '丙', name: '丙' })
  })
  projects = new CreationProjects(userData)
  let calls = 0
  const merged = await projects.edit(id, seed.project.revision, 'session:b', draft => {
    calls++
    draft.entities[0].values.服装 = '大衣'
    draft.entities[0].updatedAt = 3
    draft.entities[1].description = '配角'
    draft.entities.push({ ...draft.entities[0], id: '丁', name: '丁' })
  }, undefined, true)
  expect(calls).toBe(1)
  expect(merged.project.entities.map(e => e.id)).toEqual(['丙', '甲', '乙', '丁'])
  expect(merged.project.entities[1]).toMatchObject({ values: { 年龄: 21, 服装: '大衣' }, updatedAt: 3 })
  expect(merged.project.entities[2].description).toBe('配角')
  await expect(projects.edit(id, seed.project.revision, 'window', draft => {
    calls++
    draft.entities[0].values.年龄 = 22
  }, undefined, true)).rejects.toThrow(/版本冲突.*entities\[甲\].values.年龄.*18.*21.*22/)
  expect(calls).toBe(2)
  await expect(projects.edit(id, seed.project.revision, 'window', draft => {
    draft.entities.splice(0, 1)
  }, undefined, true)).rejects.toThrow(/版本冲突.*entities\[甲\]/)
  expect((await projects.open(id)).project).toEqual(merged.project)
  const back = await projects.undo(id, merged.project.revision)
  expect(back.project.entities.map(e => e.id)).toEqual(['丙', '甲', '乙'])
  expect(back.project.entities[1].values).toEqual({ 年龄: 21 })
  expect(back.project.entities[2].description).toBe('')
})

it('leaves the published revision and undo position intact on stale edits, failed guards and bad input', async () => {
  const { project, entry } = await projects.create(directory, '未改')
  const { id } = project
  const edited = await projects.edit(id, project.revision, 'window', draft => { draft.name = '已改' })
  const revision = edited.project.revision
  await expect(projects.edit(id, project.revision, 'window', () => { throw new Error('unexpected') })).rejects.toThrow('版本')
  await expect(projects.undo(id, project.revision)).rejects.toThrow('版本')
  const fail = () => { throw new Error('retired') }
  let active = true
  await expect(projects.edit(id, revision, 'window', draft => {
    draft.name = '失效'
    active = false
  }, () => { if (!active) fail() })).rejects.toThrow()
  await expect(projects.undo(id, revision, fail)).rejects.toThrow()
  expect((await projects.open(id)).project).toEqual(edited.project)
  expect(projects.history(id)).toMatchObject({ canUndo: true, canRedo: false, lastEdit: { origin: 'window', revision } })
  await writeFile(entry.file, '{')
  await expect(projects.undo(id, revision)).rejects.toThrow()
  expect(await readFile(entry.file, 'utf8')).toBe('{')
  await writeFile(entry.file, JSON.stringify(edited.project))
  expect((await projects.undo(id, revision)).project.name).toBe('未改')
})
