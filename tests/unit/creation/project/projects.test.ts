import { mkdir, mkdtemp, readFile, readdir, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { CreationWorkspace } from '../../../../src/main/creation/workspace'
import { applyTimelineEdit, selectVersion } from '../../../../src/main/creation/timeline'
import { PROJECT_EXT, type OpenProject } from '../../../../src/shared/creation'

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

it('旧工程只读打开，首轮混排换轨、保存、重开和撤销都保留分镜、锁和原声', async () => {
  const original = await projects.create(directory, '混排')
  const { project, entry } = original
  const asset = { name: '原件', tags: [], folder: '', updatedAt: 1 }
  project.assets.push({ ...asset, id: 'pic', kind: 'image', path: 'assets/pic.png' },
    { ...asset, id: 'take', kind: 'video', path: 'assets/take.mp4', audioStreams: 1 })
  applyTimelineEdit(project, 'sequences.save', { sequence: { id: 's', tracks: [
    { id: 'still', kind: 'image', clips: [{ id: 'c', assetId: 'pic', start: 0, duration: 10, offset: 0 }] },
    { id: 'g', kind: 'aiVideo', start: 10, duration: 30, selectedId: 'take',
      frames: [{ id: 'f', at: 4, assetId: 'pic', prompt: '入画', submit: false }] },
    { id: 'speech', kind: 'aiAudio', start: 0, duration: 40, locked: true, solo: true,
      cues: [{ id: 'q', at: 5, text: '你好' }] }
  ] } })
  await projects.checkpoint(original)
  const bytes = await readFile(entry.file)
  await mkdir(join(dirname(entry.file), 'assets'), { recursive: true })
  for (const asset of project.assets) await writeFile(join(dirname(entry.file), asset.path), asset.id)
  let revision = 0
  const run = async (op: string, args = {}) => {
    const workspace = new CreationWorkspace(userData, join(root, 'sdk'))
    const view = await workspace.run({ op, args: { projectId: project.id, revision, ...args } }, () => {}) as OpenProject
    revision = view.project.revision
    return view.project.sequences[0].tracks
  }
  const rows = await run('open')
  expect(await readFile(entry.file)).toEqual(bytes)
  expect(rows.map(t => t.kind)).toEqual(['video', 'video', 'audio', 'audio'])
  expect(rows[2]).toMatchObject({ clips: [{ link: 'g', start: 10 }] })
  expect(rows[2].linkedTrackId).toBeUndefined()
  expect(rows[3]).toMatchObject({ solo: true, locked: true, generations: [{ id: 'speech', cues: [{ at: 5 }] }] })
  const edit = (op: string, args: object) => run('timeline.edit', { sequenceId: 's', edits: [{ op, args }] })
  await expect(edit('cue.set', { trackId: 'speech', at: 9 })).rejects.toThrow('解锁')
  const moved = await edit('clips.move', { ids: ['g'], delta: 2, trackId: 'still' })
  expect(moved[0].generations).toMatchObject([{ id: 'g', start: 12, versions: ['take'], frames: [{ at: 4, prompt: '入画' }] }])
  expect(moved[2].clips).toMatchObject([{ start: 12, link: 'g' }])
  expect(await run('save')).toEqual(moved)
  expect(await run('open')).toEqual(moved)
  expect(await run('undo')).toEqual(rows)
  expect(await run('redo')).toEqual(moved)
  const target = await projects.create(directory, '异地')
  await run('transfer', { targetId: target.entry.id, sequenceId: 's', trackId: 'g' })
  const copy = (await projects.open(target.entry.id)).project
  const [picture, sound] = copy.sequences[0].tracks
  const [g] = picture.generations!
  expect(picture.clips).toEqual([])
  expect(g.id).not.toBe('g')
  expect(g.frames).toMatchObject([{ at: 4, prompt: '入画' }])
  expect(sound.clips).toMatchObject([{ start: 12, link: g.id, assetId: g.selectedId }])
})

it.each([false, true])('换轨后才到的版本随同一片段撤销和重做，原声保持同步（边缘建轨：%s）', async insert => {
  const initial = await projects.create(directory, '新版本')
  const { project } = initial
  project.assets.push({ id: 'film', kind: 'video', audioStreams: 1, name: '画面', tags: [], folder: '', path: 'film.mov', updatedAt: 0 })
  applyTimelineEdit(project, 'sequences.save', { sequence: { id: 's', tracks: [
    { id: 'a', kind: 'video', generations: [{ id: 'g', kind: 'aiVideo', start: 10, duration: 30 }] },
    ...insert ? [] : [{ id: 'b', kind: 'video' }]
  ] } })
  const ready = await projects.checkpoint(initial)
  const moved = await projects.edit(project.id, ready.project.revision, 'window', p => applyTimelineEdit(p, 'timeline.edit', {
    sequenceId: 's', edits: [
      ...insert ? [{ op: 'track.add', args: { id: 'b', kind: 'video', index: 0 } }] : [],
      { op: 'clips.move', args: { ids: ['g'], trackId: 'b', delta: 5 } }
    ]
  }))
  selectVersion(moved.project, 's', 'g', 'film')
  const done = await projects.checkpoint(moved)
  const back = await projects.undo(project.id, done.project.revision)
  const rows = back.project.sequences[0].tracks
  expect(rows.flatMap(t => t.generations ?? [])).toMatchObject([{ id: 'g', start: 10, selectedId: 'film', versions: ['film'] }])
  expect(rows.find(t => t.id === 'a')!.generations?.[0].id).toBe('g')
  expect(rows.some(t => t.id === 'b')).toBe(!insert)
  expect(rows.flatMap(t => t.clips)).toMatchObject([{ link: 'g', start: 10 }])
  expect((await projects.redo(project.id, back.project.revision)).project.sequences).toEqual(done.project.sequences)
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
