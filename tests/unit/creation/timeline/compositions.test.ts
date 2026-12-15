import { expect, it } from 'vitest'
import type { Clip, CreationProject, Sequence, Track } from '../../../../src/shared/creation'
import { compose } from '../../../../src/main/creation/compositions'
import { mixAudio } from '../../../../src/main/creation/mix'
import { sourceFrame, videoRetime } from '../../../../src/main/creation/retime'

function lane(assetId: string, kind: Track['kind'] = 'video', props: Partial<Clip> = {}): Track {
  const clip = { id: assetId, assetId, start: 0, duration: 60, offset: 0, ...props }
  return { id: assetId, name: assetId, kind, start: clip.start, duration: clip.duration, clips: [clip] }
}
function movie(id: string, tracks: Track[] = [], fps = 24, fpsDen = 1): Sequence {
  return { id, name: id, tracks, width: 1920, height: 1080, fps, fpsDen, sampleRate: 48000, updatedAt: 0 }
}
function project(...sequences: Sequence[]): CreationProject {
  return { version: 1, id: 'p', name: 'p', revision: 1, updatedAt: 0, assets: [], entities: [], jobs: [], types: [], sequences }
}
function nest(parent: Sequence, ...children: Sequence[]) {
  const part: NonNullable<Sequence['compositions']>[number] = { id: 'n', name: '嵌套', start: 0, duration: 24,
    angles: children.map(({ id }) => ({ id: `cam-${id}`, sequenceId: id, offset: 0 })), cuts: [] }
  parent.compositions ??= []
  parent.compositions.push(part)
  return part
}
const clips = (seq: Sequence, kind: Track['kind'] = 'video') => seq.tracks.filter(t => t.kind === kind).flatMap(t => t.clips)
const timings = (list: Clip[]) => list.map(c => [c.assetId, c.start, c.duration, c.offset])

it('按段内切点取画面、声音和字幕，同帧改切保最后一次选择，源短片保持引用', () => {
  const a = movie('a', [lane('A', 'video', { start: 2, offset: 3 }), lane('A声', 'audio'), { ...lane('隐藏'), hidden: true }])
  a.captions = [{ id: 'm', text: '早安', start: 10, duration: 18 }]
  const b = movie('b', [lane('B', 'video', { offset: 4 }), lane('B声', 'audio')], 12)
  const root = movie('root', [lane('底片')])
  const part = nest(root, a, b)
  part.start = 20
  part.angles[0].offset = 6
  part.angles[1].offset = -2
  part.cuts = [{ at: 16, angleId: 'cam-a' }, { at: 8, angleId: 'cam-a' }, { at: 8, angleId: 'cam-b' }]
  const p = project(root, a, b), saved = structuredClone(p)
  const out = compose(p, root)
  expect(timings(clips(out))).toEqual([['A', 20, 8, 7], ['B', 28, 8, 14], ['A', 36, 8, 23], ['底片', 0, 60, 0]])
  expect(timings(clips(out, 'audio'))).toEqual([['A声', 20, 8, 6], ['B声', 28, 8, 6], ['A声', 36, 8, 22]])
  expect(out.captions?.map(c => [c.start, c.duration, c.text])).toEqual([[24, 4, '早安'], [36, 6, '早安']])
  expect(new Set(clips(out).map(c => c.id)).size).toBe(4)
  expect(compose(p, out)).toBe(out)
  expect(p).toEqual(saved)
  a.tracks[0].clips[0].assetId = '新版本'
  expect(clips(compose(p, root))[0].assetId).toBe('新版本')
})

it('固定声源跨切点连续取样，独奏限本短片，静音和父轨独奏保留原混音范围', () => {
  const a = movie('a', [lane('A'), lane('A声', 'audio')])
  const recording = { ...lane('录音', 'audio', { stream: 1, volume: 0.6, pan: -0.2 }), solo: true }
  const b = movie('b', [lane('B'), recording, lane('环境', 'audio'), { ...lane('静音', 'audio'), solo: true, muted: true }])
  const root = movie('root', [lane('配乐', 'audio')])
  const part = nest(root, a, b)
  part.audioId = 'cam-b'
  part.angles[1].offset = 5
  part.cuts = [{ at: 8, angleId: 'cam-b' }, { at: 16, angleId: 'cam-a' }]
  const p = project(root, a, b), out = compose(p, root)
  expect(timings(clips(out, 'audio'))).toEqual([['录音', 0, 24, 5], ['配乐', 0, 60, 0]])
  expect(out.tracks.some(t => t.solo)).toBe(false)
  const graph = mixAudio(out, clips(out, 'audio'), 60, () => 0)
  expect(graph).toContain('[0:a:1]')
  expect(graph).toContain('atrim=start_sample=10000:end_sample=58000')
  expect(graph).toContain('volume=0.6')
  part.audioId = ''
  expect(clips(compose(p, root), 'audio').map(c => c.assetId)).toEqual(['配乐'])
  delete part.audioId
  root.tracks[0].solo = true
  expect(clips(compose(p, root), 'audio').map(c => c.assetId)).toEqual(['配乐'])
})

it('跨多层有理帧率只在成片的绝对边界取整，保变速点和源入点相位', () => {
  const leaf = movie('leaf', [lane('片源', 'video', { start: 24, duration: 24000, offset: 2400, speedKeys: [{ at: 24, speed: 2 }] })])
  const middle = movie('middle', [], 24000, 1001), root = movie('root', [], 30000, 1001)
  const inner = nest(middle, leaf), outer = nest(root, middle)
  inner.start = 16; inner.duration = 30000; inner.angles[0].offset = 4
  outer.start = 12; outer.duration = 35000; outer.angles[0].offset = 9
  const out = compose(project(root, middle, leaf), root)
  const [clip] = clips(out)
  expect(clip).toMatchObject({ start: 48, duration: 29970, speedKeys: [{ at: 30, speed: 2 }] })
  expect(clip.offset).toBeCloseTo(3000000 / 1001, 8)
  expect(videoRetime(out, clip, 0, 31)).toContain('trim=start_frame=3029:end_frame=3030')
  expect(Math.max(...out.tracks.map(t => t.start + t.duration))).toBe(35012)
})

it('转场先按源片长收口，再换算实际首尾帧；嵌套裁切和再次截取保原进度', () => {
  const source = movie('s', [
    lane('A', 'video', { start: 2, duration: 3, transition: { kind: 'dissolve', duration: 8 } }),
    lane('B', 'video', { start: 2, duration: 6, transition: { kind: 'zoom', duration: 3 } }),
    lane('C', 'video', { start: 2, duration: 2, transition: { kind: 'pushLeft', duration: 4, elapsed: 1 } })
  ], 24000, 1001)
  const root = movie('root', [], 30000, 1001), part = nest(root, source)
  part.angles[0].offset = 4
  part.duration = 1
  // At 5/4 rate the three entrances cover [-1, 2), [-1, 2), [-3, 2). Only [0, 1) is visible.
  const p = project(root, source)
  expect(clips(compose(p, root)).map(c => c.transition)).toEqual([
    { kind: 'dissolve', duration: 3, elapsed: 1 }, { kind: 'zoom', duration: 3, elapsed: 1 },
    { kind: 'pushLeft', duration: 5, elapsed: 3 }
  ])
  part.angles[0].offset = 6
  expect(clips(compose(p, root)).map(c => c.transition)).toEqual([undefined])
})

it('切回倒放与折返片段按同一源时钟继续，保留效果和音画关联', () => {
  const source = { speed: -1.5, offset: 10, link: 'pair', duration: 15,
    speedKeys: [{ at: 6, speed: 0.5 }, { at: 10, speed: 2 }, { at: 14, speed: -1 }] }
  const a = movie('a', [lane('A', 'video', { ...source, effects: [{ kind: 'grayscale', value: 1 }] }), lane('A声', 'audio', source)])
  const b = movie('b', [lane('B')]), root = movie('root')
  const part = nest(root, a, b)
  part.duration = 13; part.angles[0].offset = 2
  part.cuts = [{ at: 3, angleId: 'cam-b' }, { at: 5, angleId: 'cam-a' }]
  const out = compose(project(a, b, root), root)
  const back = clips(out)[2]
  expect(back.effects).toEqual(a.tracks[0].clips[0].effects)
  expect(back.link).toBe(clips(out, 'audio')[1].link)
  for (let i = 0; i < back.duration; i++) expect(sourceFrame(back, i)).toBe(sourceFrame(a.tracks[0].clips[0], i + 7))
})

it('本机分镜纳入未勾选帧，AI 原声沿独立音轨，收尾空段保留时长', () => {
  const source = movie('s', [{ ...lane('画', 'aiVideo'), start: 1, duration: 10, clips: [], preview: true,
    selectedId: '成片', frames: [{ id: 'f', at: 2, assetId: '分镜', submit: false, prompt: '' }] },
    { ...lane('声', 'aiAudio'), duration: 8, clips: [], selectedId: '旁白' }])
  const root = movie('root'), part = nest(root, source)
  part.angles[0].offset = -3
  const p = project(root, source), out = compose(p, root)
  expect(timings(clips(out, 'image'))).toEqual([['分镜', 6, 8, 0]])
  expect(timings(clips(out, 'audio'))).toEqual([['旁白', 3, 8, 0]])
  expect(Math.max(...out.tracks.map(t => t.start + t.duration))).toBe(24)
  source.tracks[0].preview = false
  expect(timings(clips(compose(p, root)))).toEqual([['成片', 4, 10, 0]])
})

it('同一源可在多处使用，活动链路遇循环或丢失源时给出短片错误', () => {
  const root = movie('root'), child = movie('child', [lane('源')]), p = project(root, child)
  nest(root, child)
  nest(root, child).start = 24
  expect(clips(compose(p, root))).toHaveLength(2)
  nest(child, root)
  expect(() => compose(p, root)).toThrow('循环嵌套')
  expect(() => compose(project(root), root)).toThrow('child')
})
