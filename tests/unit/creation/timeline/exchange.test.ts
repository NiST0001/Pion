import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { exchange } from '../../../../src/main/creation/exchange'
import type { OpenProject, Sequence } from '../../../../src/shared/creation'

let root: string, file: string, open: OpenProject, seq: Sequence
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron 剪辑-'))
  file = join(root, '时间线.otio')
  seq = { id: 's', name: '首剪', width: 1280, height: 720, fps: 30000, fpsDen: 1001, sampleRate: 44100, tracks: [], updatedAt: 0 }
  open = {
    entry: { id: 'p', name: '工程', file: join(root, 'project.oneironproj'), openedAt: 0 },
    project: { id: 'p', name: '工程', version: 1, revision: 1, updatedAt: 0, sequences: [seq], entities: [], types: [], jobs: [],
      assets: [{ id: 'a', name: '原片.mov', kind: 'video', path: 'assets/镜头 #1.mov', duration: 60, audioStreams: 2,
        folder: '', tags: [], updatedAt: 0 }] }
  }
})
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

it('exports a standard OTIO stack and recovers fractional-rate gaps, cuts and audio streams after relink', async () => {
  const first = { id: 'c', assetId: 'a', start: 30, offset: 12, duration: 90 }
  seq.tracks = [
    { id: 'v', name: '画面', kind: 'video', start: 30, duration: 151, clips: [first, { ...first, id: 'd', start: 121, offset: 115, duration: 60 }] },
    { id: 'a', name: '原声', kind: 'audio', muted: true, start: 30, duration: 90, clips: [{ ...first, id: 'e', stream: 1 }] }
  ]
  const args = { sequenceId: seq.id, file }
  const before = structuredClone(seq)
  const notice = await exchange(open, 'exchange.export', args)
  expect(notice).toContain('素材路径')
  expect(notice).not.toMatch(/字幕|转场|调色|AI|音画联动|变速|总线/)
  const otio = JSON.parse(await readFile(file, 'utf8'))
  const rate = 30000 / 1001
  expect(otio).toMatchObject({ OTIO_SCHEMA: 'Timeline.1', global_start_time: { OTIO_SCHEMA: 'RationalTime.1', value: 0, rate },
    tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', kind: 'Audio', enabled: false }, { kind: 'Video' }] } })
  expect(otio.tracks.children[1].children).toMatchObject([
    { OTIO_SCHEMA: 'Gap.1', source_range: { duration: { value: 30, rate } } },
    { OTIO_SCHEMA: 'Clip.2', active_media_reference_key: 'DEFAULT_MEDIA',
      media_references: { DEFAULT_MEDIA: { OTIO_SCHEMA: 'ExternalReference.1', target_url: pathToFileURL(join(root, 'assets/镜头 #1.mov')).href } },
      source_range: { OTIO_SCHEMA: 'TimeRange.1', start_time: { value: 12, rate }, duration: { value: 90, rate } } },
    { OTIO_SCHEMA: 'Gap.1', source_range: { duration: { value: 1, rate } } },
    { OTIO_SCHEMA: 'Clip.2', source_range: { start_time: { value: 115, rate }, duration: { value: 60, rate } } }
  ])
  await expect(exchange(open, 'exchange.export', args)).rejects.toMatchObject({ code: 'EEXIST' })
  Object.assign(open.project.assets[0], { path: 'assets/relinked.mov', name: '新名称' })
  await exchange(open, 'exchange.import', args)
  const [original, movie] = open.project.sequences
  expect(original).toEqual(before)
  expect(movie.id).not.toBe(seq.id)
  expect(movie).toMatchObject({ width: 1280, height: 720, fps: 30000, fpsDen: 1001, sampleRate: 44100, tracks: [
    { kind: 'video', name: '画面', start: 30, duration: 151, clips: [
      { assetId: 'a', start: 30, offset: 12, duration: 90 }, { assetId: 'a', start: 121, offset: 115, duration: 60 }] },
    { kind: 'audio', muted: true, clips: [{ assetId: 'a', start: 30, offset: 12, duration: 90, stream: 1 }] }
  ] })
})

it('relinks the Hald table independently and conforms nested animation phase and effect keys', async () => {
  const lut = { id: 'table', kind: 'image' as const, name: 'film.png', path: 'assets/table.png', tags: [], folder: '', updatedAt: 1 }
  open.project.assets.push(lut)
  seq.tracks = [{ id: 'v', name: '画面', kind: 'video', start: 0, duration: 20, clips: [
    { id: 'c', assetId: 'a', start: 0, offset: 3, duration: 20, grade: { lutId: lut.id }, animationShift: 0.25,
      transition: { kind: 'dissolve', duration: 10, elapsed: 4 },
      effects: [{ kind: 'contrast', value: 1, keys: [{ at: 5, value: 0.7 }] }] }
  ] }]
  const args = { sequenceId: seq.id, file }
  expect(await exchange(open, 'exchange.export', args)).toContain('Hald')
  lut.id = 'new-table'; lut.path = 'assets/copied.png'
  seq.fps *= 2
  await exchange(open, 'exchange.import', args)
  expect(open.project.sequences.at(-1)!.tracks[0].clips[0]).toMatchObject({
    grade: { lutId: lut.id }, animationShift: 0.5, transition: { duration: 20, elapsed: 8 },
    effects: [{ keys: [{ at: 10, value: 0.7 }] }]
  })
})

it('round-trips Oneiron edits separately from OTIO cut duration, conforming frame settings to the target rate', async () => {
  seq.fps = 24; seq.fpsDen = 1
  const clip = { id: 'c', assetId: 'a', start: 12, offset: 0.375, duration: 48, speed: -1.5,
    speedKeys: [{ at: 12, speed: 0.5 }], grade: { lift: 0.1, gain: 0, curve: '0/0 1/1' },
    mask: { shape: 'box' as const, x: 0, y: 0, width: 0.5, height: 1 },
    key: { enabled: false, color: '#123456', similarity: 0.5, blend: 0 },
    transition: { kind: 'pushLeft' as const, duration: 6 }, animation: { x: [{ at: 3, value: 12 }] }, fadeOut: 4 }
  seq.tracks = [{ id: 'v', kind: 'video', name: '镜头', start: 12, duration: 48, clips: [clip] }]
  seq.bus = { volume: 0, normalize: true, limit: 0.9 }
  seq.captions = [{ id: 'caption', start: 3, duration: 6, text: '第一行\n第二行', size: 14, color: '#FFFFFF' }]
  const args = { sequenceId: seq.id, file }
  const notice = await exchange(open, 'exchange.export', args)
  for (const label of ['Oneiron', '变速', '倒放', '调色', '蒙版', '抠像', '转场', '字幕', '总线']) expect(notice).toContain(label)
  const saved = JSON.parse(await readFile(file, 'utf8'))
  expect(saved.tracks.children[0].children[1]).toMatchObject({ source_range: { start_time: { value: 0.375 }, duration: { value: 48 } }, effects: [] })
  expect(await exchange(open, 'exchange.import', args)).toContain('Oneiron')
  const movie = open.project.sequences[1]
  expect(movie.tracks[0].clips[0]).toMatchObject({ ...clip, id: expect.any(String) })
  expect(movie.bus).toEqual(seq.bus)
  expect(movie.captions?.[0]).toMatchObject({ ...seq.captions[0], id: expect.any(String) })
  expect(movie.captions?.[0].id).not.toBe('caption')
  seq.fps = 48
  await exchange(open, 'exchange.import', args)
  expect(open.project.sequences[2]).toMatchObject({ captions: [{ start: 6, duration: 12 }], tracks: [{ clips: [
    { start: 24, duration: 96, offset: 0.75, speed: -1.5, speedKeys: [{ at: 24, speed: 0.5 }],
      transition: { duration: 12 }, animation: { x: [{ at: 6, value: 12 }] }, fadeOut: 8 }
  ] }] })
})

it('keeps a mixed lane in order and exchanges only the chosen take, with a gap for previews', async () => {
  open.project.assets.push({ ...open.project.assets[0], id: 'still', name: '静帧.png', kind: 'image', path: 'assets/photo.png' })
  seq.tracks = [{ id: 'v', name: '画面', kind: 'video', start: 0, duration: 60, clips: [
    { id: 'pic', assetId: 'still', start: 0, duration: 10, offset: 0 },
    { id: 'media', assetId: 'a', start: 30, duration: 10, offset: 3 }
  ], generations: [
    { id: 'take', kind: 'aiVideo', name: '选用', start: 10, duration: 20, selectedId: 'a', clips: [] },
    { id: 'work', kind: 'aiVideo', name: '草稿', start: 40, duration: 20, clips: [],
      frames: [{ id: 'mark', assetId: 'still', at: 0, prompt: '仅本机', submit: false }] }
  ] }]
  const args = { sequenceId: seq.id, file }
  await exchange(open, 'exchange.export', args)
  const otio = JSON.parse(await readFile(file, 'utf8'))
  expect(otio.tracks.children).toHaveLength(1)
  expect(otio.tracks.children[0].children.at(-1)).toMatchObject({ OTIO_SCHEMA: 'Gap.1', source_range: { duration: { value: 20 } } })
  await exchange(open, 'exchange.import', args)
  expect(open.project.sequences[1].tracks[0]).toMatchObject({ kind: 'video', clips: [
    { assetId: 'still', start: 0 }, { assetId: 'a', start: 10 }, { assetId: 'a', start: 30, offset: 3 }
  ] })
})

it('flattens only selected AI results, reporting draft gaps and omitted links without exposing prompts', async () => {
  seq.tracks = [
    { id: 'v', kind: 'aiVideo', name: '选用', selectedId: 'a', start: 0, duration: 24, clips: [], director: { prompt: '未公开的提示词' } },
    { id: 'd', kind: 'aiVideo', name: '预演', selectedId: 'a', preview: true, start: 0, duration: 36, clips: [], versions: ['未选版本'] },
    { id: 's', kind: 'audio', name: '原声', linkedTrackId: 'v', start: 0, duration: 24,
      clips: [{ id: 'c', assetId: 'a', start: 0, duration: 24, offset: 0, link: 'v' }] }
  ]
  const args = { sequenceId: seq.id, file }
  const notice = await exchange(open, 'exchange.export', args)
  for (const label of ['AI', '普通片段', '空隙', '音画联动']) expect(notice).toContain(label)
  expect(await readFile(file, 'utf8')).not.toMatch(/未公开的提示词|未选版本/)
  await exchange(open, 'exchange.import', args)
  expect(open.project.sequences[1].tracks).toMatchObject([
    { kind: 'video', clips: [{ assetId: 'a' }] }, { kind: 'video', start: 36, clips: [] }, { kind: 'audio', clips: [{ assetId: 'a' }] }
  ])
})

it('exports the chosen camera cuts and intersecting captions, leaving the nested references and private storyboard in the project', async () => {
  const camera = (id: string, offset: number): Sequence => ({ ...seq, id, tracks: [
    { id, name: id, kind: 'video', start: 0, duration: 48, clips: [{ id, assetId: 'a', start: 0, duration: 48, offset }] }
  ] })
  const a = camera('A', 2), b = camera('B', 30)
  a.captions = [{ id: 'sub', start: 8, duration: 12, text: '机位 A' }]
  a.tracks.push({ id: 'private', kind: 'aiVideo', name: '分镜', start: 0, duration: 48, clips: [],
    frames: [{ id: 'f', assetId: 'private-image', at: 0, submit: false, prompt: '' }] })
  open.project.sequences.push(a, b)
  seq.compositions = [{ id: 'p', name: '双机位', start: 10, duration: 24,
    angles: [a, b].map(s => ({ id: s.id, sequenceId: s.id, offset: 0 })), cuts: [{ at: 12, angleId: 'B' }] }]
  const before = structuredClone(open.project)
  const args = { sequenceId: seq.id, file }
  const notice = await exchange(open, 'exchange.export', args)
  expect(notice).toMatch(/嵌套.*展平.*多机位/)
  expect(notice).not.toContain('总线')
  expect(open.project).toEqual(before)
  await exchange(open, 'exchange.import', args)
  const movie = open.project.sequences.at(-1)!
  expect(movie.compositions).toBeUndefined()
  expect(movie.tracks.flatMap(t => t.clips)).toMatchObject([
    { start: 10, duration: 12, offset: 2 }, { start: 22, duration: 12, offset: 42 }
  ])
  expect(movie.captions).toMatchObject([{ text: '机位 A', start: 18, duration: 4 }])
})

// Independent fixture: Clip.1, alternate Clip.2 references and camera timecode, with no Oneiron metadata.
const at = (value: number) => ({ OTIO_SCHEMA: 'RationalTime.1', value, rate: 24 })
const span = (start: number, length: number) => ({ OTIO_SCHEMA: 'TimeRange.1', start_time: at(start), duration: at(length) })
const gap = { OTIO_SCHEMA: 'Gap.1', source_range: span(0, 12) }
const reference = { OTIO_SCHEMA: 'ExternalReference.1', target_url: './原片.mov', available_range: span(86400, 1440) }
const cut = { OTIO_SCHEMA: 'Clip.1', media_reference: reference, source_range: span(86424, 1) }
const timeline = (children: unknown[]) => ({ OTIO_SCHEMA: 'Timeline.1', name: '外部', global_start_time: at(172800),
  tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 'V1', kind: 'Video', children }] } })

it('按唯一文件名重连来自不同桌面的 OTIO 原件，保留盘符和 URL 转义的文件名', async () => {
  const clips = ['C:\\镜头\\镜头 #1.mov', 'file:///D:/剪辑/镜头%20%231.mov', 'file:///Users/editor/镜头%20%231.mov']
    .map(target_url => ({ ...cut, media_reference: { ...reference, target_url } }))
  await writeFile(file, JSON.stringify(timeline(clips)))
  expect(await exchange(open, 'exchange.import', { sequenceId: 's', file })).toContain('按名称重连')
  expect(open.project.sequences[1].tracks[0].clips.map(clip => clip.assetId)).toEqual(['a', 'a', 'a'])
})

it('conforms absolute boundaries once, preserving timeline and camera clocks across independent OTIO reads', async () => {
  seq.fps = 30; seq.fpsDen = 1
  const alternate = { OTIO_SCHEMA: 'Clip.2', source_range: cut.source_range, active_media_reference_key: 'master',
    media_references: { master: reference, proxy: { ...reference, target_url: 'absent.mov' } } }
  await writeFile(file, JSON.stringify(timeline([gap, cut, cut, alternate, cut, gap])))
  const notice = await exchange(open, 'exchange.import', { sequenceId: 's', file })
  expect(notice).toContain('按名称重连')
  const [, movie] = open.project.sequences
  expect(movie.tracks[0].clips.map(c => [c.start, c.duration, c.offset])).toEqual([[15, 1, 30], [16, 2, 30], [18, 1, 30], [19, 1, 30]])
  expect(movie.tracks[1]).toMatchObject({ start: 35, clips: [] })
  const out = join(root, '新时间线.otio')
  await exchange(open, 'exchange.export', { sequenceId: movie.id, file: out })
  const saved = JSON.parse(await readFile(out, 'utf8'))
  expect(saved.global_start_time).toEqual(at(172800))
  expect(saved.tracks.children).toHaveLength(1)
  expect(saved.tracks.children[0].children.at(-1)).toMatchObject({ OTIO_SCHEMA: 'Gap.1', source_range: { duration: { value: 15, rate: 30 } } })
  expect(saved.tracks.children[0].children[1]).toMatchObject({ source_range: { start_time: { value: 108030, rate: 30 } },
    media_references: { DEFAULT_MEDIA: { available_range: reference.available_range } } })
})

it('rejects unresolved or ambiguous sources and unsupported edits without appending a partial sequence', async () => {
  const args = { sequenceId: seq.id, file }
  const check = async (entry: unknown, error: string) => {
    await writeFile(file, JSON.stringify(timeline([gap, entry])))
    await expect(exchange(open, 'exchange.import', args)).rejects.toThrow(error)
    expect(open.project.sequences).toEqual([seq])
  }
  await check({ ...cut, media_reference: { ...reference, target_url: 'missing.mov' } }, '尚未入库')
  await check({ OTIO_SCHEMA: 'Transition.1' }, '转场')
  await check({ OTIO_SCHEMA: 'Stack.1' }, '嵌套')
  await check({ ...cut, effects: [{ OTIO_SCHEMA: 'LinearTimeWarp.1', time_scalar: 2 }] }, '变速')
  await check({ ...cut, source_range: span(86399, 1) }, '入点')
  open.project.assets.push({ ...open.project.assets[0], id: 'b', path: 'assets/b.mov' })
  await check(cut, '重名')
  expect(open.project.assets).toHaveLength(2)
})
