import { mkdir, mkdtemp, readFile, readdir, rm, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, extname, isAbsolute, join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { applyAssetEdit, importAssets, transferAssets } from '../../../../src/main/creation/assets'
import { applyEntityEdit, builtinTypes, resolveGenerationInput } from '../../../../src/main/creation/entities'
import { projectView } from '../../../../src/main/creation/library'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { applyTimelineEdit, selectVersion } from '../../../../src/main/creation/timeline'
import type { OpenProject } from '../../../../src/shared/creation'

vi.mock('../../../../src/main/creation/media', () => ({
  async describeMedia(root: string, path: string) {
    const bytes = await readFile(join(root, path))
    if (extname(path) === '.wav') return { kind: 'audio', waveform: [1, 0] }
    if (extname(path) === '.mp4') return { kind: 'video', duration: 15, audioStreams: 1 }
    return { kind: 'image', width: bytes.length }
  }
}))

let root: string
beforeEach(async () => { root = await mkdtemp(join(tmpdir(), 'oneiron-assets-')) })
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

function project(id: string): OpenProject {
  return {
    entry: { id, name: id, file: join(root, id, 'project.oneironproj'), openedAt: 1 },
    project: { version: 1, id, name: id, revision: 2, updatedAt: 1, assets: [], types: [], entities: [], sequences: [], jobs: [] }
  }
}
async function files(...names: string[]) {
  return Promise.all(names.map(async name => {
    const path = join(root, name)
    await mkdir(dirname(path), { recursive: true })
    await writeFile(path, name)
    return path
  }))
}

it('逐项编辑多选标签，保留独有标签和空标签，工程改名与删除覆盖全部素材', async () => {
  const open = project('tags')
  await applyAssetEdit(open, 'assets.import', { paths: await files('a.png', 'b.png', 'c.png') })
  const [a, b, c] = open.project.assets
  a.tags = ['雨', '夜']
  b.tags = ['海']
  c.tags = ['雨']
  const ids = [a.id, b.id]
  const update = (tag: string, tagAction: string, newTag?: string) =>
    applyAssetEdit(open, 'assets.update', { ids, tag, tagAction, newTag })
  await applyAssetEdit(open, 'assets.update', { ids, tag: '雨', tagAction: 'add', tagColor: '#00abff' })
  expect(open.project.tagColors).toEqual({ 雨: '#00ABFF' })
  expect(a.tags).toEqual(['雨', '夜'])
  expect(b.tags).toEqual(['海', '雨'])
  await update('夜', 'remove')
  expect(open.project.libraryTags).toContain('夜')
  await update('雨', 'rename', '海')
  expect(open.project.assets.map(a => a.tags)).toEqual([['海'], ['海'], ['海']])
  expect(open.project.tagColors).toEqual({ 海: '#00ABFF' })
  await applyAssetEdit(open, 'assets.update', { tag: '海', tagAction: 'rename', newTag: '海', tagColor: '#000000' })
  expect(open.project.tagColors).toEqual({ 海: '#000000' })
  await update('海', 'delete')
  expect(open.project.tagColors).toBeUndefined()
  expect(open.project.assets.map(a => a.tags)).toEqual([[], [], []])
  expect(open.project.libraryTags).toEqual(['夜'])
})

it('imports same-name originals, organizes a batch and relinks one ID without overwriting its previous revision', async () => {
  const open = project('film')
  const [first, second, replacement, wrongKind] = await files('a/ref.png', 'b/ref.png', 'new.png', 'voice.wav')
  await expect(applyAssetEdit(open, 'assets.import', { paths: [first], entityKind: 'video' })).rejects.toThrow('请选择视频文件')
  await expect(applyAssetEdit(open, 'assets.import', { paths: [first], entityKind: 'audio' })).rejects.toThrow('请选择音频文件')
  expect(open.project.assets).toHaveLength(0)
  await applyAssetEdit(open, 'assets.import', { paths: [first, second] })
  const [a, b] = open.project.assets
  expect(a.id).not.toBe(b.id)
  expect(a.path).toBe('assets/ref.png')
  expect(b.path).toBe('assets/ref (2).png')
  expect(isAbsolute(a.path)).toBe(false)
  await applyAssetEdit(open, 'assets.update', { ids: [a.id, b.id], tags: ['雨', ' 夜 ', '雨'], folder: '序章/夜' })
  const input = { provider: 'codex' as const, kind: 'image' as const, prompt: '夜景', assetIds: [a.id] }
  open.project.jobs.push({ id: 'draft', status: 'draft', createdAt: 1, input, references: [{ ...a }] })
  await applyAssetEdit(open, 'assets.update', { ids: [a.id], name: '夜景' })
  expect(a.path).toBe('assets/夜景.png')
  const previews = { [a.previewKey!]: { thumbnail: 'Cache/first.png' }, 'assets/夜景.png': { thumbnail: 'Cache/old.png' } }
  expect(projectView(open, previews).project.assets[0].thumbnail).toBe(join(root, 'film/Cache/first.png'))
  expect(open.project.jobs[0].references![0].path).toBe(a.path)
  await expect(readFile(join(root, 'film/assets/ref.png'))).rejects.toMatchObject({ code: 'ENOENT' })
  expect(b).toMatchObject({ name: 'ref (2).png', tags: ['雨', '夜'], folder: '序章/夜' })
  const beforeLinks = a.updatedAt
  for (const link of ['image', 'folder:', 'folder:序章/夜']) await applyAssetEdit(open, 'assets.update', { ids: [a.id, b.id], link })
  expect(a.links).toEqual(['image', 'folder:'])
  expect(a.updatedAt).toBe(beforeLinks)
  await applyAssetEdit(open, 'assets.update', { ids: [b.id], folderId: 'image' })
  expect(b).toMatchObject({ folder: '图像/素材', folderId: 'image', links: ['folder:'] })
  a.height = 10
  await expect(applyAssetEdit(open, 'assets.relink', { id: a.id, path: wrongKind })).rejects.toThrow('类型')
  expect(open.project.assets[0]).toBe(a)
  await applyAssetEdit(open, 'assets.relink', { id: a.id, path: replacement })
  const updated = open.project.assets[0]
  expect(updated).toMatchObject({ id: a.id, name: 'new.png', width: 7, tags: ['雨', '夜'], folder: '序章/夜' })
  expect(updated.links).toEqual(['image', 'folder:'])
  expect(updated.height).toBeUndefined()
  expect(updated.path).not.toBe(a.path)
  expect(await readFile(join(root, 'film', updated.path), 'utf8')).toBe('new.png')
  expect(await readFile(join(root, 'film', a.path), 'utf8')).toBe('a/ref.png')
  expect(await readFile(first, 'utf8')).toBe('a/ref.png')
  expect(open.project.revision).toBe(2)
  expect(await readdir(dirname(open.entry.file))).not.toContain('project.oneironproj')
})

it('在线生成结果保留原件、版本、选择和原声；替换文件只接手普通编辑引用', async () => {
  const source = project('from'), target = project('to')
  const [result, after] = await importAssets(source, await files('take.mp4', 'after.mp4'))
  const p = source.project
  const input = { provider: 'dreamina' as const, kind: 'video' as const, prompt: '第一镜', assetIds: [] }
  p.jobs.push({ id: 'take', status: 'done', createdAt: 1, outputId: result.id, input },
    { id: 'next', status: 'done', createdAt: 2, outputId: after.id, input: { ...input, assetIds: [result.id] }, references: [{ ...result }] },
    { id: 'pending', status: 'quoted', createdAt: 3, input: { ...input, assetIds: [result.id] } })
  p.types = builtinTypes()
  applyEntityEdit(p, 'entities.save', { entity: { typeId: 'style', name: '晨光', assetIds: [result.id],
    values: { 画风: result.id }, variants: [{ name: '夏', values: { 运镜参考: result.id } }] } })
  const clip = { assetId: result.id, start: 0, offset: 0, duration: 12, link: 'edit' }
  p.sequences.push({ id: 's', name: '短片', fps: 24, fpsDen: 1, width: 640, height: 480, sampleRate: 48000, updatedAt: 1,
    tracks: [{ id: 't', name: '镜头', kind: 'aiVideo', start: 0, duration: 12, clips: [], director: { prompt: '', assetIds: [result.id] } },
      { id: 'v', name: '剪辑', kind: 'video', start: 0, duration: 12, clips: [{ ...clip, id: 'picture' }] },
      { id: 'a', name: '原声', kind: 'audio', start: 0, duration: 12, clips: [{ ...clip, id: 'audio' }] }] })
  selectVersion(p, 's', 't', result.id)
  const before = structuredClone(p)
  const [path] = await files('new.mp4')
  await applyAssetEdit(source, 'assets.relink', { id: result.id, path })
  expect(p.assets.slice(0, 2)).toEqual(before.assets)
  expect(p.jobs).toEqual(before.jobs)
  const replacement = p.assets[2]
  expect(replacement.id).not.toBe(result.id)
  expect(replacement.name).toBe('new.mp4')
  expect(replacement.jobId).toBeUndefined()
  expect(await readFile(join(root, 'from', replacement.path), 'utf8')).toBe('new.mp4')
  expect(p.entities[0]).toMatchObject({ assetIds: [replacement.id], values: { 画风: result.id },
    variants: [{ values: { 运镜参考: replacement.id } }] })
  const [ai, paired, video, audio] = p.sequences[0].tracks
  expect(ai).toMatchObject({ versions: [result.id], selectedId: result.id, director: { assetIds: [replacement.id] } })
  expect(paired).toEqual(before.sequences[0].tracks[1])
  for (const track of [video, audio]) expect(track.clips[0]).toMatchObject({ assetId: replacement.id, link: 'edit' })
  await transferAssets(source, target, { jobIds: ['next'] })
  const [next, take] = target.project.jobs
  expect(target.project.assets).toHaveLength(2)
  expect(next.references?.[0]).toMatchObject({ id: take.outputId, jobId: take.id })
  expect(await readFile(join(root, 'to', next.references![0].path), 'utf8')).toBe('take.mp4')
})

it('离线重连保原 ID，只修复同一原件的快照；无缓存的目标在源工程离线后独立冷开', async () => {
  const source = project('from'), target = project('to')
  const [result, next, earlier] = await importAssets(source, await files('lost.png', 'next.png', 'earlier.png'))
  const [file] = await files('recovered.png', 'from/assets/older.png')
  result.jobId = 'image'
  next.thumbnail = 'Cache/missing.png'
  const input = { provider: 'codex' as const, kind: 'image' as const, prompt: '定稿', assetIds: [result.id] }
  const old = { ...result, path: 'assets/older.png', jobId: undefined }
  source.project.jobs.push({ id: 'image', status: 'done', createdAt: 1, input: { ...input, assetIds: [] } },
    { id: 'next', status: 'done', createdAt: 2, input, outputId: next.id, references: [{ ...result }] },
    { id: 'earlier', status: 'done', createdAt: 3, input, outputId: earlier.id, references: [old] })
  await unlink(join(root, 'from', result.path))
  await applyAssetEdit(source, 'assets.relink', { id: result.id, path: file })
  expect(source.project.assets).toHaveLength(3)
  const repaired = source.project.assets[0]
  expect(repaired).toMatchObject({ id: result.id, jobId: 'image' })
  expect(source.project.jobs[0].outputId).toBe(result.id)
  expect(source.project.jobs[1].references![0].path).toBe(repaired.path)
  expect(source.project.jobs[2].references).toEqual([old])
  await transferAssets(source, target, { jobIds: ['next', 'earlier'] })
  await writeFile(target.entry.file, JSON.stringify(target.project))
  await rm(join(root, 'from'), { recursive: true })
  const cold = await new CreationProjects(join(root, 'profile')).register(target.entry.file)
  const [current, historical, producer] = cold.project.jobs
  const original = cold.project.assets.find(asset => asset.id === producer.outputId)!
  expect(current.references![0]).toMatchObject({ path: original.path, id: original.id, jobId: producer.id })
  expect(historical.references![0].jobId).toBeUndefined()
  expect(await readFile(join(root, 'to', historical.references![0].path), 'utf8')).toBe('from/assets/older.png')
  expect(await readFile(join(root, 'to', original.path), 'utf8')).toBe('recovered.png')
  const image = projectView(cold).project.assets.find(asset => asset.id === current.outputId)!
  expect(await readFile(image.thumbnail!, 'utf8')).toBe('next.png')
})

it.each([true, false])('嵌套机位、切点、声源和导演模板完整复制，重复使用的子序列只复制一次（同工程：%s）', async same => {
  const source = project('from'), target = same ? source : project('to')
  const [cover, still] = await importAssets(source, await files('role.png', 'still.png'))
  const p = source.project
  p.types = builtinTypes()
  applyEntityEdit(p, 'entities.save', { entity: { id: 'role', name: '主演', typeId: 'character', coverId: cover.id } })
  const base = { width: 640, height: 480, fps: 24, fpsDen: 1, sampleRate: 48000, tracks: [], updatedAt: 1 }
  const multiview = { id: 'group', name: '对话', start: 3, duration: 72, audioId: 'right',
    angles: [{ id: 'left', sequenceId: 'mid', offset: 3 }, { id: 'right', sequenceId: 'take', offset: 4 }],
    cuts: [{ at: 0, angleId: 'left' }, { at: 24, angleId: 'right' }] }
  const template = { name: '开场', fields: { 站位: '@主演靠右', 色调: '冷' } }
  p.sequences.push({ ...base, id: 'main', name: '总剪', directorTemplates: [template], compositions: [multiview] },
    { ...base, id: 'mid', name: '中景', compositions: [{ ...multiview, angles: [multiview.angles[1]], cuts: [{ at: 0, angleId: 'right' }] }] },
    { ...base, id: 'take', name: '底片', tracks: [{ id: 'right', kind: 'image', name: '静帧', start: 0, duration: 96,
      clips: [{ id: 'clip', assetId: still.id, offset: 0, start: 0, duration: 96 }] }] }, { ...base, id: 'other', name: '另片' })
  const count = target.project.sequences.length
  await transferAssets(source, target, { sequenceIds: ['main'] })
  const copied = target.project.sequences.slice(count)
  expect(copied).toHaveLength(3)
  const [main, mid, take] = copied
  expect(main.directorTemplates).toEqual([template])
  expect(main.directorTemplates![0].fields).not.toBe(template.fields)
  expect(target.project.entities.at(-1)!.coverId).not.toBe(cover.id)
  const [top] = main.compositions!, [nested] = mid.compositions!
  expect(top.id).not.toBe(multiview.id)
  expect(nested.id).not.toBe(top.id)
  expect(top.angles.map(a => a.sequenceId)).toEqual([mid.id, take.id])
  expect(top.angles.map(a => a.offset)).toEqual([3, 4])
  expect(top.cuts).toEqual([{ at: 0, angleId: top.angles[0].id }, { at: 24, angleId: top.angles[1].id }])
  expect(top.audioId).toBe(top.angles[1].id)
  expect(nested.audioId).not.toBe(top.audioId)
  expect(nested.angles[0]).toEqual({ id: nested.audioId, sequenceId: take.id, offset: 4 })
  expect(nested.cuts[0].angleId).toBe(nested.audioId)
  const frame = target.project.assets.find(a => a.id === take.tracks[0].clips[0].assetId)!
  expect(frame.id).not.toBe(still.id)
  expect(await readFile(join(dirname(target.entry.file), frame.path), 'utf8')).toBe('still.png')
})

it('transfers cyclic job, timeline and entity dependencies once, rewrites links and leaves the source independent', async () => {
  const source = project('from'), target = project('to')
  const [cover, still, voice, video, guide] = await importAssets(source, await files('face.png', 'still.png', 'note.wav', 'scene.mp4', 'guide.png', 'unused.png'))
  cover.thumbnail = 'Cache/thumb.png'
  await files(`from/${cover.thumbnail}`)
  const ref = { entityId: 'hero', variantId: 'night' }
  source.project.types.push({ id: 'person', name: '角色', fields: [{ name: '声音', kind: 'audio' }, { name: '原文', kind: 'text' }] })
  source.project.entities.push({
    id: 'hero', typeId: 'person', updatedAt: 1, name: '主角', description: '', assetIds: [], coverId: cover.id,
    values: { 原文: cover.id }, variants: [{ id: 'night', name: '夜', assetIds: [still.id], values: { 声音: voice.id } }]
  })
  const clip = { start: 0, offset: 0, duration: 360, assetId: video.id, link: 'group' }
  const track = { name: '轨道', start: 0, duration: 360 }
  const direction = { prompt: '白昼', entities: [ref], assetIds: [guide.id] }
  const shot = { id: 'cut', start: 0, prompt: '', fields: { 站位: '@主角·夜靠右' }, assetIds: [guide.id, still.id] }
  const frame = { id: 'key', at: 48, assetId: still.id, prompt: '入场', submit: true, entities: [ref], assetIds: [guide.id] }
  source.project.sequences.push({
    id: 'seq', name: '短片', fps: 24, fpsDen: 1, sampleRate: 48000, width: 1920, height: 1080, coverId: cover.id, updatedAt: 1,
    tracks: [
      { ...track, id: 'ai', kind: 'aiVideo', clips: [], director: direction, shots: [shot], frames: [frame],
        versions: [video.id], selectedId: video.id, linkedTrackId: 'sound' },
      { ...track, id: 'sound', kind: 'audio', clips: [{ ...clip, id: 'audio', stream: 0 }, { ...clip, id: 'backing', link: 'ai' }], linkedTrackId: 'ai' },
      { ...track, id: 'picture', kind: 'video', clips: [{ ...clip, id: 'picture-clip' }] },
      { ...track, id: 'voice', kind: 'aiAudio', clips: [], cues: [{ id: 'cue', at: 0, text: '喂', entity: ref }] }
    ]
  })
  video.jobId = 'render'
  await applyAssetEdit(source, 'assets.update', { ids: [video.id], folderId: 'video:seq' })
  await applyAssetEdit(source, 'assets.update', { ids: [still.id], folderId: 'canvas:default', link: 'video:seq' })
  await applyAssetEdit(source, 'assets.update', { ids: [still.id], link: 'image' })
  await expect(applyAssetEdit(source, 'assets.update', { ids: [guide.id, voice.id], link: 'image' })).rejects.toThrow('只接收图片')
  expect(guide.links).toBeUndefined()
  source.project.jobs.push({ id: 'render', createdAt: 1, status: 'done', outputId: video.id,
    input: { provider: 'dreamina', kind: 'video', prompt: '入场', assetIds: [still.id], entities: [ref], sequenceId: 'seq', trackId: 'ai' } })
  target.project.types.push({ id: 'person', name: '另一种角色', fields: [] })
  const before = structuredClone(source)
  await transferAssets(source, target, { assetIds: [video.id, video.id] })
  const { assets, types, entities: [hero], sequences: [seq], jobs: [job] } = target.project
  expect(assets).toHaveLength(5)
  expect(types).toHaveLength(2)
  expect(hero.typeId).toBe(types[1].id)
  expect(hero.typeId).not.toBe('person')
  const asset = (name: string) => assets.find(item => item.name === name)!
  for (const copied of assets) {
    expect(source.project.assets.some(item => item.id === copied.id)).toBe(false)
    expect(await readFile(join(root, 'to', copied.path), 'utf8')).toBe(copied.name)
  }
  expect(await readFile(join(root, 'to', asset(cover.name).thumbnail!), 'utf8')).toBe('from/Cache/thumb.png')
  expect(asset(video.name).folderId).toBe(`video:${seq.id}`)
  expect(asset(still.name)).toMatchObject({ folder: '', links: [`video:${seq.id}`, 'image'] })
  expect(asset(still.name).folderId).toBeUndefined()
  expect(hero.coverId).toBe(asset(cover.name).id)
  expect(seq.coverId).toBe(hero.coverId)
  expect(hero.values.原文).toBe(cover.id)
  const [variant] = hero.variants
  expect(variant.values?.声音).toBe(asset(voice.name).id)
  expect(variant.assetIds).toEqual([asset(still.name).id])
  const newRef = { entityId: hero.id, variantId: variant.id }
  expect(variant.id).not.toBe(ref.variantId)
  const [ai, sound, picture, speech] = seq.tracks
  const guideId = asset(guide.name).id
  expect(ai.director).toMatchObject({ entities: [newRef], assetIds: [guideId] })
  expect(ai.shots?.[0]).toMatchObject({ entities: [newRef], fields: shot.fields, assetIds: [guideId, asset(still.name).id] })
  expect(ai.frames?.[0]).toMatchObject({ at: 48, assetId: asset(still.name).id, entities: [newRef], assetIds: [guideId] })
  expect(speech.cues?.[0].entity).toEqual(newRef)
  expect(sound.linkedTrackId).toBe(ai.id)
  expect(sound.clips[1].link).toBe(ai.id)
  expect(ai.linkedTrackId).toBe(sound.id)
  expect(sound.clips[0].link).toBe(picture.clips[0].link)
  expect(sound.clips[0].link).not.toBe('group')
  expect(picture.clips[0].assetId).toBe(asset(video.name).id)
  expect(ai.versions).toEqual([asset(video.name).id])
  expect(ai.selectedId).toBe(asset(video.name).id)
  expect(job.id).toBe(asset(video.name).jobId)
  expect(job.outputId).toBe(asset(video.name).id)
  expect(job.input).toMatchObject({ trackId: ai.id, sequenceId: seq.id, entities: [newRef], assetIds: [asset(still.name).id] })
  expect(target.project.revision).toBe(2)
  expect(source).toEqual(before)
})

it('仅藏在裁首区的镜头、关键帧和台词仍占用实体及变体，跨工程复制后可独立拉回', async () => {
  const source = project('from'), target = project('to')
  const [guide, still, extra] = await importAssets(source, await files('shot.png', 'frame.png', 'extra.png'))
  const p = source.project
  p.types = builtinTypes()
  const refs = ['镜头', '关键帧', '台词'].map(name => {
    applyEntityEdit(p, 'entities.save', { entity: { id: name, name, typeId: 'character', variants: [{ id: 'look', name: '雨衣' }] } })
    return { entityId: name, variantId: 'look' }
  })
  const track = { start: 0, duration: 120, clips: [] }
  applyTimelineEdit(p, 'sequences.save', { sequence: { id: 'seq', fps: 24, tracks: [
    { ...track, id: 'v', kind: 'aiVideo', shots: [
      { id: 'opening', start: 0, prompt: '开场', entities: [refs[0]], assetIds: [guide.id] },
      { id: 'next', start: 24, prompt: '转场' }
    ], frames: [{ id: 'key', at: 12, assetId: still.id, submit: false, prompt: '', entities: [refs[1]], assetIds: [extra.id] }] },
    { ...track, id: 'a', kind: 'aiAudio', cues: [{ id: 'line', at: 36, text: '出发', entity: refs[2] }] }
  ] } })
  const resize = (open: OpenProject, duration: number) => {
    const [seq] = open.project.sequences
    applyTimelineEdit(open.project, 'timeline.edit', { sequenceId: seq.id, edits: seq.tracks.map(t =>
      ({ op: 'track.resize', args: { trackId: t.id, duration, head: true } })) })
  }
  resize(source, 72)
  expect(p.sequences[0].tracks).toMatchObject([{ shots: [{ id: 'next' }], frames: [] }, { cues: [] }])
  const before = structuredClone(source)
  for (const entity of p.entities) {
    expect(() => applyEntityEdit(p, 'entities.remove', { id: entity.id })).toThrow('仍在引用')
    expect(() => applyEntityEdit(p, 'entities.save', { entity: { ...entity, variants: [] } })).toThrow('仍在引用')
  }
  await transferAssets(source, target, { sequenceIds: ['seq'] })
  expect(source).toEqual(before)
  const { entities, assets, sequences: [seq] } = target.project
  expect(entities).toHaveLength(3)
  const copied = refs.map(ref => {
    const entity = entities.find(e => e.name === ref.entityId)!
    expect(entity.id).not.toBe(ref.entityId)
    expect(entity.variants[0].id).not.toBe(ref.variantId)
    return { entityId: entity.id, variantId: entity.variants[0].id }
  })
  expect(assets).toHaveLength(3)
  for (const asset of assets) {
    expect(asset.id).not.toBe(p.assets.find(a => a.name === asset.name)!.id)
    expect(await readFile(join(root, 'to', asset.path), 'utf8')).toBe(asset.name)
  }
  const [shotId, stillId, extraId] = [guide, still, extra].map(a => assets.find(b => b.name === a.name)!.id)
  const [video, audio] = seq.tracks
  const shot = video.headTrim!.shots![0], frame = video.headTrim!.frames![0], cue = audio.headTrim!.cues![0]
  expect(shot.id).not.toBe('opening')
  expect(frame.id).not.toBe('key')
  expect(cue.id).not.toBe('line')
  expect(shot).toMatchObject({ start: -48, entities: [copied[0]], assetIds: [shotId] })
  expect(frame).toMatchObject({ at: -36, assetId: stillId, entities: [copied[1]], assetIds: [extraId] })
  expect(cue).toMatchObject({ at: -12, entity: copied[2] })
  resize(target, 120)
  expect(target.project.sequences[0].tracks).toMatchObject([
    { shots: [{ ...shot, start: 0 }, { start: 24 }], frames: [{ ...frame, at: 12 }] }, { cues: [{ ...cue, at: 36 }] }
  ])
})

it('carries all versions and frozen references after a look was deleted, reusing equivalent target templates', async () => {
  const source = project('from'), target = project('to')
  const [portrait, first, last, drawing] = await importAssets(source, await files('face.png', 'first.mp4', 'last.mp4', 'drawing.png'))
  const p = source.project
  p.types = builtinTypes()
  target.project.types = builtinTypes()
  applyEntityEdit(p, 'entities.save', { entity: { id: 'old', typeId: 'character', name: '旧角色', description: '长发',
    values: { 三视图: portrait.id } } })
  const frozen = resolveGenerationInput(p, { provider: 'dreamina', kind: 'video', prompt: '@旧角色挥手',
    assetIds: [], sequenceId: 'seq', trackId: 'ai' })
  applyEntityEdit(p, 'entities.remove', { id: 'old' })
  applyEntityEdit(p, 'entities.save', { entity: { id: 'actor', typeId: 'character', name: '主角', values: { 三视图: portrait.id },
    variants: [{ id: 'stage', name: '舞台', coverId: portrait.id }] } })
  p.sequences.push({ id: 'seq', name: '短片', fps: 24, fpsDen: 1, sampleRate: 48000, width: 1280, height: 720, updatedAt: 1,
    tracks: [{ id: 'ai', kind: 'aiVideo', name: '主镜头', start: 0, duration: 360, clips: [],
      director: { prompt: '挥手', entities: [{ entityId: 'actor', variantId: 'stage' }] } }] })
  selectVersion(p, 'seq', 'ai', first.id)
  selectVersion(p, 'seq', 'ai', last.id)
  last.jobId = 'j2'
  p.jobs.push({ id: 'j1', createdAt: 1, status: 'done', outputId: first.id, input: frozen, quote: 'private-price',
    origin: 'private-user', remote: { id: 'private-handle' }, error: 'private-error' },
    { id: 'j2', createdAt: 2, status: 'done', input: { ...frozen, prompt: '第二版', entities: [
      { entityId: 'actor', variantId: 'deleted' }, { entityId: 'actor', variantId: 'stage' }
    ] } },
    { id: 'portrait', createdAt: 0, status: 'done', outputId: portrait.id,
      input: { kind: 'image', provider: 'codex', prompt: '肖像', assetIds: [drawing.id], trackId: 'old-track' } })
  const before = structuredClone(source)
  await transferAssets(source, target, { sequenceIds: ['seq'] })
  const { assets, jobs, entities, sequences: [seq], types } = target.project
  expect(source).toEqual(before)
  expect(types).toEqual(builtinTypes())
  expect(entities).toHaveLength(1)
  expect(entities[0].typeId).toBe('character')
  expect(assets).toHaveLength(4)
  const asset = (name: string) => assets.find(a => a.name === name)!
  const [a, b, face] = [first, last, portrait].map(item => asset(item.name))
  expect(entities[0].values.三视图).toBe(face.id)
  expect(entities[0].variants[0].coverId).toBe(face.id)
  const [track, sound] = seq.tracks
  expect(track.versions).toEqual([a.id, b.id])
  expect(track.selectedId).toBe(b.id)
  expect(sound.linkedTrackId).toBe(track.id)
  expect(sound.clips[0]).toMatchObject({ link: track.id, assetId: b.id })
  expect(jobs).toHaveLength(3)
  expect(jobs.find(job => job.id === face.jobId)?.input).toEqual({ kind: 'image', provider: 'codex',
    prompt: '肖像', assetIds: [asset(drawing.name).id] })
  const link = { sequenceId: seq.id, trackId: track.id, assetIds: [face.id] }
  expect(jobs.find(job => job.id === a.jobId)).toEqual({ id: a.jobId, createdAt: 1, status: 'done', outputId: a.id,
    input: { ...frozen, ...link, entities: [] } })
  expect(jobs.find(job => job.id === b.jobId)).toMatchObject({ outputId: b.id, input: { ...link, prompt: '第二版',
    entities: [{ entityId: entities[0].id, variantId: entities[0].variants[0].id }] } })
  expect(JSON.stringify(target.project)).not.toContain('private-')
  selectVersion(target.project, seq.id, track.id, a.id)
  expect(target.project.sequences[0].tracks[1].clips[0].assetId).toBe(a.id)
})

it('跨工程复制实体与关联成片，按逻辑 ID 重映射并按原件复用不同任务的历史参考', async () => {
  const source = project('from'), target = project('to')
  const [ref, still, film] = await importAssets(source, await files('ref.png', 'still.png', 'film.mp4'))
  const p = source.project
  p.types = builtinTypes()
  const actor = { id: 'actor', name: '主演', typeId: 'character', assetIds: [film.id] }
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, variants: [{ id: 'look', name: '夏天', coverId: ref.id }] } })
  const input = resolveGenerationInput(p, { kind: 'image', provider: 'codex', prompt: '@主演·夏天', assetIds: [] })
  still.jobId = 'portrait'
  p.jobs.push({ id: still.jobId, createdAt: 1, status: 'done', input, references: [{ ...ref }] },
    { id: 'film', createdAt: 2, status: 'done', outputId: film.id, input: { kind: 'video', provider: 'dreamina',
      prompt: '远景', assetIds: [still.id, ref.id], sequenceId: 's', trackId: 't' } })
  p.sequences.push({ id: 's', name: '短片', width: 1280, height: 720, fps: 24, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
    tracks: [{ id: 't', name: '镜头', kind: 'aiVideo', start: 0, duration: 360, clips: [], versions: [film.id] }] })
  applyEntityEdit(p, 'entities.save', { entity: actor })
  for (const path of await files('ref-2.png', 'ref-3.png')) await applyAssetEdit(source, 'assets.relink', { id: ref.id, path })
  expect(p.jobs[1].references?.map(a => a.path)).toEqual([still.path, ref.path])
  p.jobs[1].references!.reverse()
  const before = structuredClone(source)
  await transferAssets(source, target, { entityIds: [actor.id] })
  expect(source).toEqual(before)
  const { assets, jobs, sequences: [sequence] } = target.project
  const [result, portrait] = jobs
  expect(result.input).toMatchObject({ sequenceId: sequence.id, trackId: sequence.tracks[0].id })
  expect(portrait.input).toMatchObject({ prompt: input.prompt, entities: [] })
  const [image, old] = result.references!
  expect(result.input.assetIds).toEqual([image.id, old.id])
  expect(image).toMatchObject({ id: portrait.outputId, jobId: portrait.id, path: assets.find(a => a.id === image.id)!.path })
  expect(portrait.references).toEqual([old])
  expect(old.id).not.toBe(ref.id)
  const current = assets.find(a => a.id === old.id)!
  expect(await readFile(join(root, 'to', old.path), 'utf8')).toBe('ref.png')
  expect(await readFile(join(root, 'to', current.path), 'utf8')).toBe('ref-3.png')
  expect(await readdir(join(root, 'to', 'assets'))).toHaveLength(4)
})

it('leaves pending payments behind and discards an incomplete copy batch if an original is missing', async () => {
  const source = project('from'), target = project('to')
  const [a, b, unused] = await importAssets(source, await files('a.png', 'b.png', 'private.png'))
  source.project.types.push({ id: 'prop', name: '道具', fields: [] })
  source.project.entities.push({ id: 'e', typeId: 'prop', name: '手套', description: '', values: {}, assetIds: [a.id], variants: [], updatedAt: 1 })
  source.project.sequences.push({ id: 's', name: '片段', fps: 24, fpsDen: 1, sampleRate: 48000, width: 640, height: 480, tracks: [], updatedAt: 1 })
  a.thumbnail = 'Cache/expired.png'
  b.jobId = 'j'
  source.project.jobs.push({ id: 'j', createdAt: 1, status: 'quoted', quote: 'source quote', remote: { projectId: 'from' },
    input: { kind: 'image', provider: 'dreamina', prompt: '已展开描述', assetIds: [unused.id], entities: [{ entityId: 'deleted' }] } })
  const args = { jobIds: ['j'], assetIds: [a.id, b.id], entityIds: ['e'], sequenceIds: ['s'] }
  await transferAssets(source, target, args)
  expect(target.project.assets).toHaveLength(2)
  expect(target.project.sequences[0].id).not.toBe('s')
  expect(target.project.entities[0].id).not.toBe('e')
  expect(target.project.jobs).toEqual([])
  expect(target.project.assets.some(item => item.jobId)).toBe(false)
  expect(source.project.jobs[0].status).toBe('quoted')
  expect(target.project.assets.find(item => item.name === 'a.png')?.thumbnail).toBeUndefined()
  const before = structuredClone(target)
  const folder = dirname(join(root, 'to', target.project.assets[0].path))
  const originals = await readdir(folder)
  await unlink(join(root, 'from', b.path))
  await expect(transferAssets(source, target, args)).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await readdir(folder)).toEqual(originals)
  expect(target).toEqual(before)
})
