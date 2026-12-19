import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { applyAssetEdit, transferAssets } from '../../../../src/main/creation/assets'
import { trackSelection } from '../../../../src/main/creation/assets-track'
import { runVisual } from '../../../../src/main/creation/providers'
import { applyEntityEdit } from '../../../../src/main/creation/entities'
import { runGeneration } from '../../../../src/main/creation/generation'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { compileTrack } from '../../../../src/main/creation/storyboard'
import { applyTimelineEdit, selectVersion } from '../../../../src/main/creation/timeline'
import { CreationWorkspace } from '../../../../src/main/creation/workspace'
import type { CreationProject, MediaKind } from '../../../../src/shared/creation'

vi.mock('../../../../src/main/creation/media', () => ({ describeMedia: async () => ({ kind: 'image' }) }))
vi.mock('../../../../src/main/creation/providers', async original => ({
  ...await original<typeof import('../../../../src/main/creation/providers')>(), runVisual: vi.fn()
}))

function resize(project: CreationProject, trackId: string, duration: number) {
  applyTimelineEdit(project, 'timeline.edit', { sequenceId: project.sequences[0].id,
    edits: [{ op: 'track.resize', args: { trackId, duration, head: true, snap: false } }] })
}

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-track-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const projects = new CreationProjects(join(root, 'profile'))
  const source = await projects.create(root, '素材库'), target = await projects.create(root, '目标')
  const p = source.project
  async function asset(id: string, kind: MediaKind, audioStreams?: number) {
    await writeFile(join(dirname(source.entry.file), id), id)
    p.assets.push({ id, kind, name: id, path: id, updatedAt: 1, tags: [], folder: '', audioStreams })
  }
  await asset('opening.png', 'image')
  await asset('first.mp4', 'video')
  await asset('last.mp4', 'video', 2)
  await asset('voice.wav', 'audio')
  await asset('guide.png', 'image')
  await asset('unused.png', 'image')
  applyEntityEdit(p, 'entities.save', { entity: { id: 'hero', name: '主角', typeId: 'character',
    variants: [{ id: 'look', name: '夜', coverId: 'guide.png' }] } })
  const base = { start: 0, duration: 120, clips: [] }
  applyTimelineEdit(p, 'sequences.save', { sequence: { id: 'main', name: '序章', fps: 30000, fpsDen: 1001,
    width: 1280, height: 720, sampleRate: 44100, coverId: 'unused.png', captions: [{ id: 'c', start: 0, duration: 1, text: '序章' }],
    directorTemplates: [{ name: '其他', fields: { 角色: '@未使用' } }, { name: '动作', fields: { 速度: '跑' } }],
    compositions: [{ id: 'part', angles: [{ id: 'angle', sequenceId: 'other', offset: 0 }], cuts: [] }], tracks: [
      { ...base, id: 'v', kind: 'aiVideo', name: '追逐', versions: ['first.mp4'], selectedId: 'last.mp4',
        shots: [{ id: 'open', start: 0, prompt: '@主角·夜奔跑', fields: { 速度: '跑' } }, { id: 'end', start: 20, prompt: '远景' }],
        frames: [{ id: 'still', at: 8, prompt: '', submit: false, assetId: 'opening.png' }] },
      { ...base, id: 'a', kind: 'aiAudio', name: '配音', mode: 'tts', selectedId: 'voice.wav',
        cues: [{ id: 'line', at: 10, text: '出发', entity: { entityId: 'hero', variantId: 'look' } }] },
      { ...base, id: 'detached', kind: 'audio', clips: [{ id: 'edit', assetId: 'last.mp4', start: 0, offset: 0, duration: 20 }] }
    ] } })
  resize(p, 'v', 90)
  resize(p, 'a', 90)
  p.sequences.push({ ...p.sequences[0], id: 'other', tracks: [], compositions: [] })
  const input = { kind: 'video' as const, provider: 'dreamina' as const, sequenceId: 'main', trackId: 'v', prompt: '第一版', assetIds: [] }
  p.jobs.push({ id: 'one', input, createdAt: 1, status: 'done', outputId: 'first.mp4' },
    { id: 'two', input: { ...input, prompt: '第二版', assetIds: ['first.mp4'] }, createdAt: 2, status: 'done',
      outputId: 'last.mp4', references: [p.assets.find(a => a.id === 'first.mp4')!], remote: { id: 'remote' } },
    { id: 'draft', input, createdAt: 3, status: 'draft' })
  async function send(trackId: string) {
    const before = structuredClone(source)
    const from = trackSelection(source, { sequenceId: 'main', trackId })
    await transferAssets(from, target, { sequenceIds: ['main'] })
    expect(source).toEqual(before)
    expect(target.project.sequences).toHaveLength(1)
    return target.project
  }
  return { send, target, source, root, projects }
}

it('跨工程复制导演字段中单独引用的素材并改写编号', async () => {
  const { send, source } = await fixture()
  const track = source.project.sequences[0].tracks.find(t => t.id === 'v')!
  track.director = { ...track.director, prompt: '取景 @【海#unused.png】 @〔主角·夜#hero/look〕' }
  const p = await send('v')
  const image = p.assets.find(a => a.name === 'unused.png')!
  expect(image.id).not.toBe('unused.png')
  const [hero] = p.entities
  expect(p.sequences[0].tracks[0].director?.prompt).toBe(
    `取景 @【海#${image.id.slice(0, 8)}】 @〔主角·夜#${hero.id.slice(0, 8)}/${hero.variants[0].id.slice(0, 8)}〕`)
})

it('单发 AI 视频保留裁首区、版本来源与两路原声，排除无关剪辑、短片和工程任务', async () => {
  const { send, target, source } = await fixture()
  source.project.sequences[0].tracks[1].clips.push({ id: 'extra', assetId: 'voice.wav', start: 130, duration: 8, offset: 0 })
  const p = await send('v')
  const [seq] = p.sequences, [video, ...sounds] = seq.tracks
  expect(seq).toEqual({ id: expect.any(String), name: '序章 · 追逐', width: 1280, height: 720, fps: 30000, fpsDen: 1001,
    sampleRate: 44100, updatedAt: expect.any(Number), tracks: seq.tracks, directorTemplates: [{ name: '动作', fields: { 速度: '跑' } }] })
  expect(seq.id).not.toBe('main')
  expect(video.id).not.toBe('v')
  expect(p.assets.map(a => a.name).sort()).toEqual(['first.mp4', 'guide.png', 'last.mp4', 'opening.png'])
  const get = (name: string) => p.assets.find(a => a.name === name)!
  const first = get('first.mp4'), last = get('last.mp4')
  expect(video).toMatchObject({ versions: [first.id, last.id], selectedId: last.id, start: 30, duration: 90, resultTiming: { offset: 30 } })
  expect(sounds.map(t => t.clips.map(c => [t.linkedTrackId, c.link, c.stream, c.assetId, c.offset]))).toEqual(
    [0, 1].map(stream => [[video.id, video.id, stream, last.id, 30]]))
  expect(p.jobs).toHaveLength(2)
  expect(p.jobs.find(j => j.id === last.jobId)).toMatchObject({ outputId: last.id,
    input: { sequenceId: seq.id, trackId: video.id, prompt: '第二版', assetIds: [first.id] },
    references: [{ id: first.id, jobId: first.jobId, path: first.path }] })
  expect(p.jobs.every(j => !j.remote)).toBe(true)
  await rm(dirname(source.entry.file), { recursive: true })
  for (const a of p.assets) expect(await readFile(join(dirname(target.entry.file), a.path), 'utf8')).toBe(a.name)
  const [hero] = p.entities
  expect(hero.variants[0].coverId).toBe(get('guide.png').id)
  resize(p, video.id, 120)
  expect(p.sequences[0].tracks[0]).toMatchObject({ frames: [{ at: 8, assetId: get('opening.png').id }],
    shots: [{ start: 0, entities: [{ entityId: hero.id, variantId: hero.variants[0].id }] }, { start: 20 }] })
  selectVersion(p, seq.id, video.id, first.id)
  expect(p.sequences[0].tracks).toHaveLength(1)
})

it.each([
  { mode: '手选', assetIds: ['unused.png', 'opening.png', 'unused.png'], sent: ['unused.png', 'opening.png', 'guide.png'] },
  { mode: '实体补图', assetIds: [], sent: ['guide.png'] }
])('单发三镜轨保留成图的$mode草案与发送快照，移走源工程后按目标当前内容重新建稿', async ({ assetIds, sent }) => {
  const { source, target, root, projects } = await fixture()
  const profile = join(root, 'profile'), sdk = join(root, 'sdk')
  source.project.entities[0].variants[0].description = '白袍'
  const prompt = '@主角·夜回望'
  const input = { kind: 'image', provider: 'jimeng-novel', model: 'fixture', prompt, assetIds, ratio: '16:9' }
  let open = await runGeneration(projects, source, 'generate.prepare', { inputs: [input] }, 'session:source', sdk, () => {})
  const draft = open.project.jobs.at(-1)!
  expect(draft.draft).toEqual({ prompt, assetIds })
  expect(draft.input).toMatchObject({ prompt: `主角·夜回望\n【角色】主角·夜\n描述：白袍\n参考：主参考图：参考图 ${sent.length}`, assetIds: sent,
    entities: [{ entityId: 'hero', variantId: 'look' }] })

  // Reconnecting after preparation changes the library original, not the approved upload.
  const path = join(root, '新版.png'), file = join(dirname(source.entry.file), '成图.png')
  await writeFile(path, '新版')
  await writeFile(file, '成图')
  await applyAssetEdit(open, 'assets.relink', { id: sent[0], path })
  const remote = { ...draft.remote, threadId: 'original', runId: 'source-result' }
  const ready = { ...remote, ready: 'true' }
  vi.mocked(runVisual).mockResolvedValueOnce({ status: 'submitted', remote })
    .mockResolvedValueOnce({ status: 'submitted', remote: ready })
    .mockResolvedValueOnce({ status: 'submitted', remote: ready, file })
  for (const op of ['confirm', 'status', 'confirm']) {
    open = await runGeneration(projects, open, `generate.${op}`, { ids: [draft.id] }, 'window', sdk, () => {})
  }
  const [upload] = vi.mocked(runVisual).mock.calls[0]
  expect(upload.project.assets.map(a => [a.id, a.path])).toEqual(sent.map(id => [id, id]))
  const done = open.project.jobs.at(-1)!
  expect(done).toMatchObject({ status: 'done', origin: 'session:source', remote: ready })
  const [sequence] = open.project.sequences
  applyTimelineEdit(open.project, 'sequences.save', { sequence: { ...sequence, tracks: [...sequence.tracks, {
    id: 'board', kind: 'aiVideo', model: 'fixture', duration: 90, shots: ['出门', '回望', '远去'].map((prompt, i) => ({ id: `s${i}`, prompt, start: i * 30 })),
    frames: [{ id: 'middle', at: 30, prompt: '', assetId: done.outputId, submit: true }]
  }] } })
  const { id, revision } = (await projects.checkpoint(open)).project
  await new CreationWorkspace(profile, sdk).run({ op: 'transfer', args: { projectId: id, revision,
    sequenceId: sequence.id, trackId: 'board', targetId: target.entry.id } }, () => {})
  await rename(dirname(source.entry.file), join(root, '已移走'))

  const cold = new CreationProjects(profile)
  const { project: p } = await cold.open(target.entry.id)
  const [job] = p.jobs, [hero] = p.entities, [film] = p.sequences, [track] = film.tracks
  // The library follows the relinked filename; the upload receipt retains its original name.
  const currentName = (id: string) => open.project.assets.find(a => a.id === id)?.name ?? id
  const asset = (id: string) => p.assets.find(a => a.name === currentName(id))!
  const remap = (name: string) => asset(name).id
  const bytes = (path: string) => readFile(join(dirname(target.entry.file), path), 'utf8')
  const image = asset('成图.png'), [look] = hero.variants
  expect(p.jobs).toHaveLength(1)
  expect(p.assets.map(a => a.name).sort()).toEqual([...new Set([...sent, 'guide.png', image.name].map(currentName))].sort())
  for (const a of p.assets) expect(open.project.assets.some(old => old.id === a.id)).toBe(false)
  expect(film.tracks).toHaveLength(1)
  expect(film.id).not.toBe(sequence.id)
  expect(track.id).not.toBe('board')
  expect(track.frames).toMatchObject([{ at: 30, assetId: image.id, submit: true }])
  expect(await bytes(image.path)).toBe('成图')
  expect(image.jobId).toBe(job.id)
  expect(job.id).not.toBe(done.id)
  expect(hero.id).not.toBe('hero')
  expect(look.id).not.toBe('look')
  expect(look.coverId).toBe(remap('guide.png'))
  const entities = [{ entityId: hero.id, variantId: look.id }]
  expect(job).toEqual({ id: image.jobId, createdAt: done.createdAt, status: 'done', outputId: image.id,
    input: { ...done.input, entities, assetIds: sent.map(remap) }, draft: { prompt, assetIds: assetIds.map(remap) },
    references: done.references!.map(ref => ({ ...ref, id: remap(ref.name), path: expect.any(String) })) })
  expect(await Promise.all(job.references!.map(a => bytes(a.path)))).toEqual(sent)
  expect(await bytes(asset(sent[0]).path)).toBe('新版')

  const edited = await cold.edit(p.id, p.revision, 'window', project => {
    applyEntityEdit(project, 'entities.save', { entity: { ...hero, variants: [{ ...look, description: '红衣', coverId: image.id }] } })
    applyTimelineEdit(project, 'timeline.edit', { sequenceId: film.id, edits: [
      { op: 'shot.set', args: { trackId: track.id, start: 30, prompt: '回眸一笑' } }
    ] })
  })
  // Same payloads as images/redraft.rs: restore the image draft, recompile the saved video track.
  const inputs = [{ ...job.input, ...job.draft },
    { kind: 'video', provider: 'jimeng-novel', sequenceId: film.id, trackId: track.id, prompt: '', assetIds: [] }]
  const result = await runGeneration(cold, edited, 'generate.prepare', { inputs }, 'window', sdk, () => {})
  const [original, next, video] = result.project.jobs
  expect(original).toEqual(job)
  const current = [...new Set(assetIds)].map(asset).concat(image)
  expect(next).toMatchObject({ status: 'draft', draft: job.draft, references: current,
    input: { entities, prompt: `主角·夜回望\n【角色】主角·夜\n描述：红衣\n参考：主参考图：参考图 ${current.length}`, assetIds: current.map(a => a.id) } })
  expect(next.remote).toEqual({ mode: 'i2i' })
  expect(next.remote!.runId).toBeUndefined()
  expect(next.quote).toBeUndefined()
  expect(video).toMatchObject({ status: 'draft', references: [image], input: { assetIds: [image.id],
    prompt: expect.stringMatching(/镜头 1 .*出门\n镜头 2 .*回眸一笑\n  关键帧 .*参考图 1\n镜头 3 .*远去/) } })
  expect(runVisual).toHaveBeenCalledTimes(3)
})

it('跨工程保留裁首前后的就近选角及另附原件，改镜头选角后关键帧仍跟随', async () => {
  const { send, source, target } = await fixture()
  const p = source.project
  applyEntityEdit(p, 'entities.save', { entity: { id: 'other', name: '主角', typeId: 'character',
    variants: [{ id: 'other-look', name: '昼' }] } })
  const t = p.sequences[0].tracks[0]
  t.director = { prompt: '', entities: [{ entityId: 'other', variantId: 'other-look' }],
    assetIds: ['guide.png'], animaticAssetIds: ['opening.png', 'voice.wav'] }
  t.headTrim!.shots![0].entities = [{ entityId: 'hero', variantId: 'look' }]
  t.headTrim!.frames![0].prompt = '@主角奔跑'
  t.headTrim!.frames!.push({ id: 'boundary', at: -10, assetId: 'opening.png', prompt: '@主角转身', submit: false })
  t.shots![0].prompt = '@主角远景'
  const copy = await send('v')
  await rm(dirname(source.entry.file), { recursive: true })
  const [seq] = copy.sequences
  const assetId = (name: string) => copy.assets.find(a => a.name === name)!.id
  expect(seq.tracks[0].director).toMatchObject({ assetIds: [assetId('guide.png')],
    animaticAssetIds: [assetId('opening.png'), assetId('voice.wav')] })
  expect(await readFile(join(dirname(target.entry.file), copy.assets.find(a => a.name === 'voice.wav')!.path), 'utf8')).toBe('voice.wav')
  const id = seq.tracks[0].id
  resize(copy, id, 120)
  const request = () => compileTrack(copy, seq.id, id).prompt
  expect(request()).toContain('@主角·夜奔跑')
  expect(request()).toContain('@主角·昼转身')
  expect(request()).toContain('@主角·昼远景')
  const track = copy.sequences[0].tracks[0]
  track.shots![0].entities = track.director!.entities
  track.shots![0].prompt = '换角'
  expect(request()).toContain('@主角·昼奔跑')
})

it('单发 AI 配音可恢复隐藏台词和变体，普通轨道与失效选择不触发复制', async () => {
  const { send, source } = await fixture()
  expect(() => trackSelection(source, { sequenceId: 'main', trackId: 'detached' })).toThrow('生成片段')
  expect(() => trackSelection(source, { sequenceId: 'other', trackId: 'v' })).toThrow('生成片段')
  expect(() => trackSelection(source, { sequenceId: 'missing', trackId: 'v' })).toThrow('视频')
  const p = await send('a')
  const [voice] = p.sequences[0].tracks, [hero] = p.entities
  expect(p.sequences[0].tracks).toHaveLength(1)
  expect(p.jobs).toEqual([])
  expect(p.assets.map(a => a.name).sort()).toEqual(['guide.png', 'voice.wav'])
  expect(voice.headTrim?.cues?.[0].at).toBe(-20)
  resize(p, voice.id, 120)
  expect(p.sequences[0].tracks[0].cues).toMatchObject([
    { at: 10, text: '出发', entity: { entityId: hero.id, variantId: hero.variants[0].id } }
  ])
})
