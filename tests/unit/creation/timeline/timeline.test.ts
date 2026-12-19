import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { hasFFmpeg, mediaCommand, mediaRoot } from '../fixtures'
import type { Asset, CreationCommand, CreationProject } from '../../../../src/shared/creation'
import { trackClips } from '../../../../src/main/creation/compositions'
import { renderSequence } from '../../../../src/main/creation/render'
import { sourceFrame } from '../../../../src/main/creation/retime'
import { compileTrack } from '../../../../src/main/creation/storyboard'
import { applyTimelineEdit, framesToSeconds, previewFrame, secondsToFrames, selectVersion, shotPlan, snapDuration } from '../../../../src/main/creation/timeline'

const marks = [0, 4, 6, 8, 10, 14]
function asset(id: string, kind: Asset['kind'], audioStreams = 0): Asset {
  return { id, kind, name: id, path: id, tags: [], folder: '', duration: 15, audioStreams, updatedAt: 0 }
}
function fixture(fps = 24, fpsDen = 1) {
  const project: CreationProject = {
    id: 'p', name: '练习', version: 1, updatedAt: 0, revision: 7, sequences: [], entities: [], types: [], jobs: [],
    assets: [asset('film', 'video', 2), asset('silent', 'video'), asset('music', 'audio', 1), ...marks.map(t => asset(`f${t}`, 'image'))]
  }
  applyTimelineEdit(project, 'sequences.save', { sequence: { id: 's', name: '片头', fps, fpsDen, tracks: [] } })
  const seq = () => project.sequences[0]
  const edit = (...edits: CreationCommand[]) => applyTimelineEdit(project, 'timeline.edit', { sequenceId: 's', edits })
  return { project, seq, edit }
}
const video = { op: 'track.add', args: { id: 'v', kind: 'aiVideo', duration: 360, start: 48 } }
const cmd = (op: string, args: Record<string, unknown>) => ({ op, args: { trackId: 'v', ...args } })
const ordinary = { op: 'track.add', args: { kind: 'video', id: 'v' } }
const fine = (op: string, clipId: string, delta: number, trackId = 'v') => cmd(`clip.${op}`, { trackId, clipId, delta })

function cuts() {
  const { project, seq, edit } = fixture()
  edit(ordinary,
    cmd('clip.add', { id: 'a', assetId: 'film', start: 20, duration: 60, offset: 8 }),
    cmd('clip.add', { id: 'b', assetId: 'film', start: 80, duration: 50, offset: 12 }),
    cmd('clip.add', { id: 'c', assetId: 'film', start: 130, duration: 40, offset: 18 }),
    cmd('clip.add', { id: 'd', assetId: 'silent', start: 190, duration: 20 }),
    { op: 'track.add', args: { id: 'score', kind: 'audio' } },
    cmd('clip.add', { trackId: 'score', assetId: 'music', start: 180 }))
  const picture = () => seq().tracks[0].clips
  const ranges = () => picture().map(c => [c.start, c.duration, c.offset])
  const sounds = (i: number) => seq().tracks.filter(t => t.kind === 'audio' && t.clips[0].link === picture()[i].link)
  return { project, seq, edit, picture, ranges, sounds }
}

describe('创作时间线', () => {
  it('新视频默认一对空轨，拖到边缘建轨和移入片段共用一次编辑', () => {
    const { project, seq } = fixture()
    expect(seq().tracks).toEqual([])
    applyTimelineEdit(project, 'sequences.save', { sequence: { id: 'new' } })
    expect(project.sequences[1].name).toBe('视频')
    const lanes = () => project.sequences[1].tracks
    expect(lanes().map(t => [t.kind, t.duration, t.clips])).toEqual([['video', 0, []], ['audio', 0, []]])
    const [video, audio] = lanes()
    const edit = (...edits: CreationCommand[]) => applyTimelineEdit(project, 'timeline.edit', { sequenceId: 'new', edits })
    edit(cmd('clip.add', { trackId: video.id, id: 'c', assetId: 'silent' }),
      cmd('generation.add', { trackId: audio.id, id: 'g', mode: 'music' }))
    const drop = (kind: string, index: number, id: string) => edit(
      { op: 'track.add', args: { id: kind, kind, index } },
      cmd('clips.move', { trackId: kind, ids: [id], delta: 0 }))
    drop('video', 0, 'c')
    drop('audio', 3, 'g')
    expect(lanes().map(t => t.id)).toEqual(['video', video.id, audio.id, 'audio'])
    expect(lanes()[0].clips[0]).toMatchObject({ id: 'c', start: 0 })
    expect(lanes()[3].generations?.[0]).toMatchObject({ id: 'g', start: 0 })
    expect(lanes().slice(1, 3).map(t => t.duration)).toEqual([0, 0])
    const before = structuredClone(lanes())
    expect(() => edit({ op: 'track.add', args: { id: 'extra', kind: 'audio', index: 1 } },
      cmd('clips.move', { trackId: 'extra', ids: ['c'] }))).toThrow('类型不匹配')
    expect(lanes()).toEqual(before)
    applyTimelineEdit(project, 'sequences.save', { sequence: { id: 'new', name: '旅行短片', tracks: [] } })
    expect(project.sequences[1].name).toBe('旅行短片')
    expect(lanes()).toEqual([])
  })

  it('生成片段的效果沿局部时钟进入预演、换版和素材，声音混音只作用于本段', () => {
    const { edit, project, seq } = fixture()
    edit(ordinary, cmd('generation.add', { id: 'story', start: 20, duration: 96 }),
      cmd('frame.set', { trackId: 'story', at: 12, assetId: 'f0', submit: true }),
      cmd('frame.set', { trackId: 'story', at: 30, assetId: 'f4', submit: true }),
      { op: 'track.add', args: { kind: 'audio', id: 'a' } },
      cmd('generation.add', { trackId: 'a', id: 'voice', mode: 'tts' }),
      cmd('version.select', { trackId: 'voice', assetId: 'music' }))
    const sequence = structuredClone(seq())
    const effects = [{ kind: 'blur' as const, value: 3, keys: [{ at: 30, value: 5 }] }]
    const mix = { pan: -0.5, treble: 2, bass: 1, denoise: true }
    sequence.tracks[0].generations![0].effects = effects
    Object.assign(sequence.tracks[1].generations![0], mix)
    applyTimelineEdit(project, 'sequences.save', { sequence })
    const video = () => trackClips(seq().tracks[0])
    expect(video()).toMatchObject([{ start: 32, effects, animationShift: 12 }, { start: 50, effects, animationShift: 30 }])
    expect(trackClips(seq().tracks[1])[0]).toMatchObject({ assetId: 'music', ...mix })
    edit(cmd('version.select', { trackId: 'story', assetId: 'film' }))
    expect(video()[0]).toMatchObject({ assetId: 'film', effects })
    edit(cmd('version.select', { trackId: 'story', assetId: 'silent' }),
      cmd('track.resize', { trackId: 'story', head: true, snap: false, duration: 80 }))
    expect(video()[0]).toMatchObject({ assetId: 'silent', effects, offset: 16, animationShift: -16 })
    edit(cmd('version.convert', { trackId: 'story', id: 'picture' }))
    expect(seq().tracks.find(t => t.id === 'picture')!.clips[0]).toMatchObject({ effects, offset: 16, animationShift: -16 })
  })

  it('跨轨联动：分镜和素材整体换轨，原声音轨只随时间移动，版本保持独立', () => {
    const { seq, edit, project } = fixture()
    edit(ordinary, cmd('track.add', { id: 'other', kind: 'video' }),
      cmd('generation.add', { id: 'g', start: 0, duration: 48, snap: false }),
      cmd('frame.set', { trackId: 'g', at: 2, assetId: 'f4', submit: false }),
      cmd('version.select', { trackId: 'g', assetId: 'film' }),
      cmd('clip.add', { id: 'c', assetId: 'film', start: 48, duration: 24 }))
    const sounds = () => seq().tracks.filter(t => t.kind === 'audio').map(t => [t.id, t.clips[0].start])
    const original = sounds()
    edit(cmd('clips.move', { trackId: 'other', ids: ['g','c'], delta: 0 }))
    expect(sounds()).toEqual(original)
    expect(seq().tracks[0].duration).toBe(0)
    const dest = () => seq().tracks.find(t => t.id === 'other')!
    expect(dest().generations?.[0]).toMatchObject({ id: 'g', selectedId: 'film', frames: [{ at: 2 }] })
    edit(cmd('clips.move', { trackId: 'v', ids: ['g','c'], delta: 9 }))
    expect(sounds()).toEqual(original.map(([id, at]) => [id, Number(at) + 9]))
    expect(dest().duration).toBe(0)
    edit(cmd('track.set', { trackId: 'other', locked: true }))
    const snapshot = structuredClone(project)
    expect(() => edit(cmd('clips.move', { trackId: 'other', ids: ['g'] }))).toThrow('解锁')
    expect(project).toEqual(snapshot)
  })

  it('复制混排选区重建片段、标记和原声关联；转为素材只替换该段画面', () => {
    const { seq, edit } = fixture()
    edit(ordinary, cmd('generation.add', { id: 'g', duration: 24 }),
      cmd('frame.set', { trackId: 'g', at: 4, assetId: 'f0' }),
      cmd('version.select', { trackId: 'g', assetId: 'film' }),
      cmd('clip.add', { id: 'still', start: 24, duration: 24, assetId: 'f4' }))
    const [picture, first] = seq().tracks
    edit(cmd('clips.copy', { ids: ['g', first.clips[0].id, 'still'], delta: 48 }))
    const [source, copy] = seq().tracks[0].generations!
    expect(source).toEqual(picture.generations![0])
    expect(copy.id).not.toBe('g')
    expect(copy.frames![0].id).not.toBe(source.frames![0].id)
    expect(copy.frames![0].at).toBe(4)
    expect(seq().tracks[0].clips.map(c => c.start)).toEqual([24, 72])
    for (const t of seq().tracks.slice(1)) expect(t.clips.map(c => c.link)).toEqual(['g', copy.id])
    edit(cmd('version.convert', { trackId: 'g', id: 'converted' }))
    expect(seq().tracks[0].hidden).toBeUndefined()
    expect(trackClips(seq().tracks[0]).map(c => c.start)).toEqual([24, 48, 72])
    const link = seq().tracks[1].clips[0].link
    expect(link).not.toBe('g')
    for (const t of seq().tracks.slice(2)) expect(t.clips.map(c => c.link)).toEqual([link, copy.id])
  })

  it('同轨混排：两份分镜、静帧和成片各自保留来源，音频提示独立计时', () => {
    const { seq, edit, project } = fixture()
    edit(ordinary,
      cmd('clip.add', { id: 'still', assetId: 'f0', start: 0, duration: 24 }),
      cmd('generation.add', { id: 'one', start: 24, duration: 48, snap: false }),
      cmd('generation.add', { id: 'two', start: 72, duration: 24, snap: false, director: { prompt: '海面' } }),
      cmd('frame.set', { trackId: 'one', at: 0, assetId: 'f4', submit: true }),
      cmd('version.select', { trackId: 'two', assetId: 'silent' }),
      cmd('clip.add', { id: 'film', assetId: 'silent', start: 96, duration: 24 }),
      cmd('track.add', { id: 'a', kind: 'audio' }),
      cmd('clip.add', { trackId: 'a', id: 'music', assetId: 'music', start: 0, duration: 24 }),
      cmd('generation.add', { trackId: 'a', id: 'voice', start: 24, mode: 'tts', duration: 72 }),
      cmd('cue.set', { trackId: 'voice', at: 10, text: '你好' }))
    const [video, audio] = seq().tracks
    expect(seq().tracks.map(t => t.kind)).toEqual(['video', 'audio'])
    expect(trackClips(video).map(c => [c.assetId, c.start])).toEqual([['f0', 0], ['f4', 24], ['silent', 72], ['silent', 96]])
    expect(video.duration).toBe(120)
    expect(video.generations?.map(g => g.selectedId)).toEqual([undefined, 'silent'])
    expect(compileTrack(project, 's', 'one')).toMatchObject({ assetIds: ['f4'], duration: 2 })
    expect(compileTrack(project, 's', 'two')).toMatchObject({ prompt: expect.stringContaining('海面'), assetIds: [], duration: 1 })
    expect(compileTrack(project, 's', 'voice')).toMatchObject({ prompt: '你好', duration: 3 })
    expect(audio.generations?.[0].cues).toMatchObject([{ at: 10, text: '你好' }])
    expect(audio.duration).toBe(96)
    edit(cmd('track.set', { trackId: 'one', locked: true }), cmd('track.set', { trackId: 'voice', solo: true }))
    expect(seq().tracks[0].locked).toBe(true)
    expect(seq().tracks[1].solo).toBe(true)
    expect(seq().tracks[1].generations![0].solo).toBeUndefined()
    expect(() => edit(cmd('shot.set', { trackId: 'two', start: 4 }))).toThrow('解锁')
  })

  it('15 秒整轨：六幅图在 4、10 秒切出三镜；关闭提交的帧仍参与预演，缩短后拉回恢复', () => {
    const { seq, edit } = fixture()
    edit(video, cmd('shot.set', { start: 240 }), cmd('shot.set', { start: 96 }),
      ...marks.toReversed().map(t => cmd('frame.set', { at: t * 24, assetId: `f${t}`, submit: t !== 8 })))
    const track = () => seq().tracks[0]
    const plan = () => shotPlan(track()).map(s => [s.start, s.duration, s.frames.map(f => f.assetId)])
    const shots = [[0, 96, ['f0']], [96, 144, ['f4', 'f6', 'f8']], [240, 120, ['f10', 'f14']]]
    expect(plan()).toEqual(shots)
    expect([95, 96, 144, 239, 240, 359, 360].map(at => previewFrame(track(), at)?.assetId))
      .toEqual(['f0', 'f4', 'f6', 'f8', 'f10', 'f14', undefined])
    edit(cmd('track.resize', { duration: 196 }))
    expect(plan()).toEqual([[0, 96, ['f0']], [96, 96, ['f4', 'f6']]])
    expect(track().frames).toHaveLength(6)
    edit(cmd('track.resize', { duration: 360 }))
    expect(plan()).toEqual(shots)
    edit(cmd('track.resize', { duration: 720, scale: true }), cmd('track.move', { start: 300 }))
    expect(track().frames?.map(f => f.at)).toEqual(marks.map(s => s * 48))
    expect(track().shots?.map(s => s.start)).toEqual([0, 192, 480])
    expect(track().start).toBe(300)
  })

  it('新增和调整 AI 轨按当前模型秒档吸附，保留时点与等比缩放共用同一目标帧数', () => {
    const { seq, edit } = fixture(30000, 1001)
    const modelSpec = { model: 'fixture', mode: 'm2v', durations: [5, 10, 15], resolutions: ['1080p'] }
    const track = () => seq().tracks[0]
    edit({ ...video, args: { ...video.args, duration: 420, model: modelSpec.model, modelSpec } },
      cmd('shot.set', { start: 150 }), cmd('frame.set', { at: 300, assetId: 'f10' }))
    expect(track()).toMatchObject({ duration: 450, modelSpec })
    const original = structuredClone(track())
    edit(cmd('track.resize', { duration: 330 }))
    expect(track()).toMatchObject({ duration: 300, shots: [{ start: 0 }, { start: 150 }], frames: [{ at: 300 }] })
    expect(shotPlan(track()).at(-1)?.frames).toEqual([])
    edit(cmd('track.resize', { duration: 420 }))
    expect(track()).toEqual(original)
    edit(cmd('track.resize', { duration: 330, scale: true }))
    expect(track()).toMatchObject({ duration: 300, shots: [{ start: 0 }, { start: 100 }], frames: [{ at: 200 }] })
    edit(cmd('track.resize', { duration: 420, scale: true }))
    expect(track()).toEqual(original)
    edit(cmd('track.resize', { duration: 333, snap: false }))
    expect(track().duration).toBe(333)
    edit(cmd('track.resize', { duration: 333, snap: [6, 12] }))
    expect(track().duration).toBe(360)
    edit(cmd('track.set', { model: 'free' }), cmd('track.resize', { duration: 333 }))
    expect(track().duration).toBe(333)
    expect(track().modelSpec).toBeUndefined()
  })

  it('同名模型从文生切到多模态时，预演和手选图均停用旧秒档', () => {
    const { seq, edit } = fixture(30000, 1001)
    const modelSpec = { model: 'fixture', mode: 't2v', durations: [5, 10] }
    edit({ ...video, args: { ...video.args, duration: 240, model: modelSpec.model, modelSpec } })
    expect(seq().tracks[0].duration).toBe(300)
    edit(cmd('frame.set', { at: 0, assetId: 'f10' }), cmd('track.resize', { duration: 240 }))
    expect(seq().tracks[0].duration).toBe(240)
    edit(cmd('track.set', { mode: 'animatic' }), cmd('track.resize', { duration: 237 }))
    expect(seq().tracks[0].duration).toBe(237)
    expect(seq().tracks[0].modelSpec).toBeUndefined()
  })

  it('连续裁首尾、整体保存和等比缩放后，拉回恢复镜头、关键帧、台词及裁后编辑', () => {
    const { project, seq, edit } = fixture()
    const resize = (duration: number, head = false, scale = false) => edit(
      ...['v', 'a'].map(trackId => cmd('track.resize', { trackId, duration, head, scale, snap: false })))
    edit(video, cmd('shot.set', { id: 'bridge', start: 96, prompt: '过桥' }), cmd('shot.set', { start: 240 }),
      ...marks.map(t => cmd('frame.set', { at: t * 24, assetId: `f${t}` })),
      { op: 'track.add', args: { id: 'a', kind: 'aiAudio', start: 48, duration: 360, mode: 'tts' } },
      ...[24, 144, 312].map(at => cmd('cue.set', { trackId: 'a', at, duration: 24, text: `台词 ${at}` })))
    const original = structuredClone(seq().tracks)
    resize(264, true)
    expect(seq().tracks[0].shots?.[0]).toMatchObject({ id: 'bridge', start: 0 })
    expect(previewFrame(seq().tracks[0], 0)?.assetId).toBe('f4')
    resize(240, true)
    expect(seq().tracks[0]).toMatchObject({ start: 168, headTrim: { opening: -24, shots: [{ start: -120 }],
      frames: [{ at: -120 }, { at: -24 }] } })
    expect(previewFrame(seq().tracks[0], 0)).toBeUndefined()
    edit(cmd('shot.set', { id: 'bridge', prompt: '回头' }))
    original[0].shots![1].prompt = '回头'
    resize(120)
    applyTimelineEdit(project, 'sequences.save', { sequence: seq() })
    resize(60, false, true)
    const [picture, speech] = seq().tracks
    expect(picture.headTrim).toMatchObject({ opening: -12, shots: [{ start: -60 }], frames: [{ at: -60 }, { at: -12 }] })
    expect(shotPlan(picture)).toMatchObject([{ start: 0, prompt: '回头', frames: [{ at: 12 }, { at: 36 }] }])
    expect(speech.headTrim?.cues).toMatchObject([{ at: -48, duration: 12 }])
    expect(speech.cues).toMatchObject([{ at: 12, duration: 12 }, { at: 96, duration: 12 }])
    resize(120, false, true)
    resize(240)
    resize(360, true)
    expect(seq().tracks).toEqual(original)
  })

  it('配乐按目录档位吸附，切到配音或音效可逐帧调整，切回配乐沿用原规格', () => {
    const { seq, edit } = fixture()
    edit({ op: 'track.add', args: { id: 'v', kind: 'aiAudio', mode: 'music', model: 'score', duration: 213,
      modelSpec: { model: 'score', mode: 'music', durations: [5, 10] } } })
    expect(seq().tracks[0].duration).toBe(240)
    for (const mode of ['tts', 'sfx', 'music']) {
      edit(cmd('track.set', { mode }), cmd('track.resize', { duration: 151 }))
      expect(seq().tracks[0].duration).toBe(mode === 'music' ? 120 : 151)
    }
  })

  it('切镜隔离上一镜；旧工程开关也保留镜头开头空白，批次失败保留原工程', () => {
    const { project, seq, edit } = fixture()
    edit(video, cmd('shot.set', { id: 'b', start: 96 }), cmd('frame.set', { at: 0, assetId: 'f0' }),
      cmd('frame.set', { at: 144, assetId: 'f6' }))
    expect(previewFrame(seq().tracks[0], 96)).toBeUndefined()
    edit(cmd('shot.set', { id: 'b', extendFirst: true }))
    expect(previewFrame(seq().tracks[0], 143)).toBeUndefined()
    expect(previewFrame(seq().tracks[0], 144)?.assetId).toBe('f6')
    const before = structuredClone(project)
    expect(() => edit(cmd('shot.remove', { id: 'b' }), cmd('clip.add', { assetId: 'film' }))).toThrow('素材片段')
    expect(project).toEqual(before)
  })

  it('切点与首帧恰好裁在右端时隐藏，拉回后恢复本镜全部内容', () => {
    const { seq, edit } = fixture()
    edit(video, cmd('shot.set', { id: 'b', start: 96, prompt: '过桥' }),
      cmd('shot.set', { id: 'c', start: 180 }), cmd('frame.set', { at: 0, assetId: 'f0' }),
      cmd('frame.set', { at: 144, assetId: 'f6', submit: false }), cmd('frame.set', { at: 180, assetId: 'f8' }))
    const track = () => seq().tracks[0]
    const original = shotPlan(track())
    edit(cmd('track.resize', { duration: 144, snap: false }))
    expect(shotPlan(track()).at(-1)).toMatchObject({ id: 'b', end: 144, frames: [] })
    expect(previewFrame(track(), 100)).toBeUndefined()
    edit(cmd('track.resize', { duration: 180, snap: false }))
    expect(shotPlan(track())).toHaveLength(2)
    expect(previewFrame(track(), 96)).toBeUndefined()
    expect(previewFrame(track(), 144)?.assetId).toBe('f6')
    edit(cmd('track.resize', { duration: 360 }))
    expect(shotPlan(track())).toEqual(original)
    const draft = { ...track(), frames: track().frames!.toReversed(), shots: track().shots!.toReversed() }
    expect(previewFrame(draft, 96)).toBeUndefined()
    expect(previewFrame(draft, 144)?.assetId).toBe('f6')
    expect(previewFrame(draft, 180)?.assetId).toBe('f8')
  })

  it('导入的视频逐流拆音，下方配对轨同步移动、裁切、切分；解绑和整体保存保留独立编辑', () => {
    const { seq, project, edit } = fixture()
    edit(ordinary, cmd('clip.add', { id: 'c', assetId: 'film', start: 36 }),
      cmd('track.move', { start: 48 }), cmd('clip.trim', { id: 'c', start: 60, duration: 200 }), cmd('clip.split', { id: 'c', at: 160 }))
    const tracks = seq().tracks
    expect(tracks.map(t => t.kind)).toEqual(['video', 'audio', 'audio'])
    expect(tracks.map(t => t.clips[0].stream)).toEqual([undefined, 0, 1])
    expect(tracks[0].clips[0].link).not.toBe(tracks[0].clips[1].link)
    for (const track of tracks) {
      expect(track.clips.map(c => [c.start, c.duration, c.offset, c.link])).toEqual([
        [60, 100, 12, tracks[0].clips[0].link], [160, 100, 112, tracks[0].clips[1].link]
      ])
    }
    edit(cmd('clip.unlink', { id: 'c' }), cmd('clip.move', { id: 'c', start: 0 }))
    applyTimelineEdit(project, 'sequences.save', { sequence: seq() })
    expect(seq().tracks.map(t => t.clips[0].start)).toEqual([0, 60, 60])
    expect(seq().tracks.every(t => !t.clips[0].link)).toBe(true)
  })

  it('跨轨多选按链接去重，音画和独立配乐一起平移，从任一路原声可整组删除', () => {
    const { seq, edit, ranges, sounds } = cuts()
    const a = sounds(0)[0].clips[0], c = sounds(2)[1].clips[0]
    const score = seq().tracks.at(-1)!.clips[0].id
    edit({ op: 'clips.move', args: { ids: ['a', a.id, 'a', c.id, score], delta: -20 } })
    expect(ranges()).toEqual([[0, 60, 8], [80, 50, 12], [110, 40, 18], [190, 20, 0]])
    expect([0, 2].map(i => sounds(i).map(t => t.start))).toEqual([[0, 0], [110, 110]])
    expect(seq().tracks.at(-1)?.start).toBe(160)
    edit({ op: 'clips.remove', args: { ids: [a.id, 'a', c.id, score] } })
    expect(seq().tracks.flatMap(t => t.clips.map(clip => clip.start))).toEqual([80, 190, 80, 80])
    expect(seq().tracks.filter(t => !t.clips.length).every(t => !t.duration)).toBe(true)
  })

  it('同轨复制保特效和各路混音，副本使用独立链接，跨轨移动只换画面轨', () => {
    const { seq, edit, picture, sounds } = cuts()
    picture()[0].effects = [{ kind: 'blur', value: 2 }]
    const audio = sounds(0)[1].clips[0]
    audio.volume = 0.4
    const originals = structuredClone(picture())
    edit({ op: 'clips.copy', args: { ids: ['a', audio.id, 'b'], delta: 220 } })
    const [first, second] = picture().slice(4)
    expect(first).toMatchObject({ start: 240, duration: 60, offset: 8, effects: originals[0].effects })
    expect(first.effects).not.toBe(picture()[0].effects)
    expect(new Set(picture().map(c => c.id)).size).toBe(6)
    expect(new Set(picture().map(c => c.link)).size).toBe(6)
    const copy = seq().tracks.flatMap(t => t.clips).filter(c => c.link === first.link)
    expect(copy.map(c => c.stream)).toEqual([undefined, 0, 1])
    expect(copy[2]).toMatchObject({ start: 240, offset: 8, volume: 0.4 })
    expect(copy[2].id).not.toBe(audio.id)
    edit({ op: 'track.add', args: { id: 'upper', kind: 'video' } },
      { op: 'clips.move', args: { ids: [copy[2].id, second.id], trackId: 'upper', delta: -10 } })
    expect(picture()).toEqual(originals)
    expect(seq().tracks.at(-1)).toMatchObject({ start: 230, duration: 110, clips: [
      { id: first.id, start: 230, link: first.link }, { id: second.id, start: 290, link: second.link }
    ] })
    expect(seq().tracks.filter(t => t.kind === 'audio').flatMap(t => t.clips.filter(c => c.link === first.link).map(c => c.start)))
      .toEqual([230, 230])
  })

  it('明确给出目标时跨轨复制，解绑后的音流可单独换轨，原画面保持独立', () => {
    const { seq, edit, sounds } = cuts()
    const audio = sounds(0)[1].clips[0]
    edit(cmd('clip.unlink', { id: 'a' }), { op: 'track.add', args: { id: 'upper', kind: 'video' } },
      { op: 'clips.copy', args: { ids: ['a', 'b'], trackId: 'upper', delta: 200 } },
      { op: 'clips.move', args: { ids: [audio.id], trackId: 'score' } })
    const [independent, paired] = seq().tracks.at(-1)!.clips
    expect(independent).toMatchObject({ assetId: 'film', start: 220 })
    expect(independent.link).toBeUndefined()
    expect(seq().tracks.flatMap(t => t.clips).filter(c => c.link === paired.link).map(c => c.start)).toEqual([280, 280, 280])
    expect(seq().tracks.find(t => t.id === 'score')?.clips[0]).toMatchObject({ id: audio.id, start: 20, stream: 1 })
  })

  it('来源、配对原声或目标锁定，轨道不兼容、缺片、越过零帧和非整帧时整批回滚', () => {
    const { project, seq, edit, sounds } = cuts()
    edit({ op: 'track.add', args: { id: 'upper', kind: 'video', locked: true } },
      { op: 'track.add', args: { id: 'ai', kind: 'aiVideo' } }, cmd('version.select', { trackId: 'ai', assetId: 'film' }),
      cmd('track.set', { trackId: sounds(1)[1].id, locked: true }))
    const aiSound = seq().tracks.find(t => t.linkedTrackId === 'ai')!
    const before = structuredClone(project)
    for (const op of ['clips.move', 'clips.copy', 'clips.remove']) {
      for (const ids of [['a', 'b'], [aiSound.clips[0].id], ['a', 'missing'], []]) {
        expect(() => edit(cmd('clip.move', { id: 'd', start: 15 }), { op, args: { ids } })).toThrow()
      }
    }
    for (const args of [{ trackId: 'upper' }, { trackId: 'score' }, { trackId: 'ai' }, { delta: -21 }, { delta: 0.5 }]) {
      expect(() => edit({ op: 'clips.copy', args: { ids: ['a'], ...args } })).toThrow()
    }
    expect(() => edit({ op: 'clips.move', args: { ids: ['a'], trackId: 'upper' } })).toThrow('解锁')
    expect(() => edit({ op: 'clips.copy', args: { ids: [seq().tracks.find(t => t.id === 'score')!.clips[0].id], trackId: aiSound.id } }))
      .toThrow('解绑')
    expect(project).toEqual(before)
  })

  it('整体保存只补新视频原声，保 GPUI 的配对和时间线的分数帧率', () => {
    const { project, seq } = fixture(30000, 1001)
    const clip = { id: 'c', assetId: 'film', offset: 0, start: 3, duration: 450 }
    const sequence = { ...seq(), tracks: [{ id: 'v', kind: 'video', clips: [clip] }] }
    applyTimelineEdit(project, 'sequences.save', { sequence })
    expect(clip).not.toHaveProperty('link')
    const before = structuredClone(seq().tracks)
    expect(before).toHaveLength(3)
    applyTimelineEdit(project, 'sequences.save', { sequence: seq() })
    expect(seq().tracks).toEqual(before)
    expect(secondsToFrames(seq(), 60)).toBe(1798)
    expect(snapDuration(seq(), 1802)).toBe(1798)
    expect(snapDuration(seq(), 420, [5, 10, 15])).toBe(450)
    expect(snapDuration(seq(), 420, false)).toBe(420)
    expect(framesToSeconds(seq(), 300)).toBeCloseTo(10.01)
  })

  it('混合源帧率沿短片时基取整一次，入点、切分、尾帧和每路原声保持一致', () => {
    const { project, seq, edit } = fixture(30000, 1001)
    Object.assign(project.assets[0], { fps: 24000 / 1001, duration: 10.01 })
    Object.assign(project.assets[1], { fps: 60, duration: 10.01 })
    project.assets.push({ ...asset('flash', 'video'), fps: 120, duration: 1 / 120 })
    edit(ordinary, cmd('clip.add', { id: 'a', assetId: 'film', start: 100, offset: 9 }),
      cmd('clip.split', { id: 'a', at: 200 }), cmd('clip.add', { assetId: 'silent', start: 391 }),
      cmd('clip.add', { assetId: 'flash', start: 691 }))
    const [v, a, b] = seq().tracks
    expect(v.clips.map(c => [c.start, c.duration, c.offset])).toEqual([[100, 100, 9], [200, 191, 109], [391, 300, 0], [691, 1, 0]])
    for (const t of [a, b]) expect(t.clips.map(c => [c.duration, c.offset])).toEqual([[100, 9], [191, 109]])
    expect(() => edit(fine('slip', v.clips[1].id, 1))).toThrow('超出素材时长')
  })

  it('整体保存逐流补齐配对，移除单路保留其余链接，更换静音素材撤下旧原声', () => {
    const { project, seq, edit } = fixture()
    const clip = { id: 'c', assetId: 'film', offset: 8, start: 30, duration: 50, link: 'g' }
    applyTimelineEdit(project, 'sequences.save', { sequence: { ...seq(), tracks: [
      { id: 'v', kind: 'video', clips: [clip] }, { id: 'second', kind: 'audio', clips: [{ ...clip, stream: 1, id: 'sound' }] }
    ] } })
    expect(seq().tracks.map(t => t.clips[0].stream)).toEqual([undefined, 0, 1])
    edit(cmd('track.remove', { trackId: 'second' }), cmd('clip.move', { id: 'c', start: 40 }))
    expect(seq().tracks.map(t => [t.clips[0].link, t.start])).toEqual([['g', 40], ['g', 40]])
    const sequence = structuredClone(seq())
    Object.assign(sequence.tracks[0].clips[0], { start: 60, offset: 9, duration: 42 })
    applyTimelineEdit(project, 'sequences.save', { sequence })
    expect(seq().tracks[1].clips[0]).toMatchObject({ start: 60, offset: 9, duration: 42, stream: 0 })
    sequence.tracks[0].clips[0].assetId = 'silent'
    applyTimelineEdit(project, 'sequences.save', { sequence })
    expect(seq().tracks).toHaveLength(1)
    expect(seq().tracks[0].clips[0].link).toBeUndefined()
  })

  it('滚动右切点、滑移源入点、滑动整段、波纹右端逐次衔接，跨原声轨同步并保留空隙', () => {
    const { seq, edit, ranges, sounds, picture } = cuts()
    edit(fine('roll', 'a', 4), fine('slip', 'b', -6))
    expect(ranges()).toEqual([[20, 64, 8], [84, 46, 10], [130, 40, 18], [190, 20, 0]])
    const audio = sounds(1)[1]
    edit(fine('slide', audio.clips[0].id, -3, audio.id))
    expect(ranges()).toEqual([[20, 61, 8], [81, 46, 10], [127, 43, 15], [190, 20, 0]])
    edit(fine('ripple', 'b', 9))
    expect(ranges()).toEqual([[20, 61, 8], [81, 55, 10], [136, 43, 15], [199, 20, 0]])
    expect(seq().tracks.at(-1)).toMatchObject({ id: 'score', start: 180 })
    for (let i = 0; i < 3; i++) {
      const { link, start, duration, offset } = picture()[i]
      expect(sounds(i).map(t => t.clips[0].stream)).toEqual([0, 1])
      for (const t of sounds(i)) expect(t).toMatchObject({ start, duration, clips: [{ link, start, duration, offset }] })
    }
  })

  it('精剪缺少相邻片段、源余量不足、非整帧和下游原声锁定时整批回滚', () => {
    const { project, edit, sounds } = cuts()
    const before = structuredClone(project)
    for (const bad of [fine('roll', 'c', 1), fine('slide', 'a', 1), fine('roll', 'a', -13), fine('slide', 'b', 40),
      fine('slip', 'b', 299), fine('ripple', 'b', -50), fine('ripple', 'b', 0.5)]) {
      expect(() => edit(fine('slip', 'a', 1), bad)).toThrow()
      expect(project).toEqual(before)
    }
    edit(cmd('track.set', { trackId: sounds(2)[1].id, locked: true }))
    const locked = structuredClone(project)
    expect(() => edit(fine('roll', 'a', 1), fine('ripple', 'b', -2))).toThrow('解锁')
    expect(project).toEqual(locked)
  })

  it('成片左裁与缩放共用源时钟，恢复、保存、切换静音版和转普通轨保留两路原声的源相位', () => {
    const { project, seq, edit } = fixture()
    const resize = (duration: number, head = true, scale = false) => cmd('track.resize', { duration, head, scale, snap: false })
    const ranges = () => seq().tracks.filter(t => !t.hidden).flatMap(trackClips).map(c =>
      [c.start, c.duration, c.offset, c.speed ?? 1, sourceFrame(c, 0), sourceFrame(c, c.duration - 1)])
    edit(video, cmd('version.select', { assetId: 'film' }))
    const original = structuredClone(seq().tracks)
    edit(resize(240))
    expect(ranges()).toEqual(Array(3).fill([168, 240, 120, 1, 120, 359]))
    edit(resize(160, true, true), resize(159))
    const cut = [249, 159, 121.5, 1.5, 121, 358]
    expect(ranges()).toEqual(Array(3).fill(cut))
    applyTimelineEdit(project, 'sequences.save', { sequence: JSON.parse(JSON.stringify(seq())) })
    edit(resize(160), resize(240, true, true), resize(360))
    expect(seq().tracks).toEqual(original)
    edit(resize(240), resize(160, false, true), cmd('track.move', { start: 248 }), resize(159),
      cmd('version.select', { assetId: 'silent' }))
    expect(ranges()).toEqual([cut])
    edit(cmd('version.select', { assetId: 'film' }))
    expect(ranges()).toEqual(Array(3).fill(cut))
    edit(cmd('version.convert', { id: 'copy' }))
    expect(ranges()).toEqual(Array(3).fill(cut))
    edit(cmd('clip.trim', { trackId: 'copy', id: seq().tracks[1].clips[0].id, start: 250 }))
    expect(ranges()).toEqual(Array(3).fill([250, 158, 123, 1.5, 123, 358]))
  })

  it.runIf(hasFFmpeg)('成片左裁一秒后压缩至一半，导出画面与原声同时跳过开头并在中点切换', async () => {
    const { project, seq, edit } = fixture()
    const cwd = await mediaRoot('oneiron-cut-', 'ffmpeg')
    const media = mediaCommand({ cwd })
    await media('-f', 'lavfi', '-i', "color=red:s=16x16:r=24:d=3,drawbox=w=iw:h=ih:c=lime:t=fill:enable='between(n,24,47)'",
      '-f', 'lavfi', '-i', "sine=f=480:r=48000:d=3,volume=0:enable='not(between(t,1,2))'", '-c:v', 'ffv1', '-c:a', 'pcm_s16le', 'take.mkv')
    Object.assign(project.assets[0], { path: 'take.mkv', duration: 3, audioStreams: 1 })
    Object.assign(seq(), { width: 16, height: 16 })
    edit({ ...video, args: { ...video.args, start: 0, duration: 72 } }, cmd('version.select', { assetId: 'film' }),
      cmd('track.resize', { duration: 48, head: true }), cmd('track.resize', { duration: 24, scale: true }), cmd('track.move', { start: 0 }))
    const entry = { id: 'p', name: 'p', file: join(cwd, 'p.oneironproj'), openedAt: 0 }
    await renderSequence({ project, entry }, 's', 'out.mp4')
    const rgb = await media('-i', 'out.mp4', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
    const pcm = await media('-i', 'out.mp4', '-ac', '1', '-ar', '48000', '-f', 'u8', '-')
    expect(rgb.length).toBe(24 * 16 * 16 * 3)
    for (const frame of [1, 10, 13, 22]) {
      expect(rgb[frame * 16 * 16 * 3 + 1] > 200).toBe(frame < 12)
      const samples = pcm.subarray(frame * 2000, (frame + 1) * 2000)
      expect(samples.some(v => Math.abs(v - 128) > 4)).toBe(frame < 12)
    }
  })

  it('分镜编排独立于成片源入点，AI 音频选版后才随裁切和等比缩放变速', () => {
    const { seq, edit } = fixture()
    edit(video, cmd('track.resize', { duration: 240, head: true }), cmd('version.select', { assetId: 'film' }),
      cmd('track.set', { preview: true }), cmd('track.resize', { duration: 120, head: true }),
      cmd('track.resize', { duration: 60, scale: true, snap: false }), cmd('frame.set', { at: 0, assetId: 'f0' }))
    expect(trackClips(seq().tracks[0])).toMatchObject([{ assetId: 'f0', offset: 0, duration: 60 }])
    edit(cmd('track.set', { preview: false }))
    for (const c of seq().tracks.flatMap(trackClips)) expect([c.offset, sourceFrame(c, 59)]).toEqual([0, 59])
    edit({ op: 'track.add', args: { id: 'a', kind: 'aiAudio', duration: 240 } },
      cmd('version.select', { trackId: 'a', assetId: 'music' }), cmd('track.resize', { trackId: 'a', duration: 192, head: true }),
      cmd('track.resize', { trackId: 'a', duration: 96, scale: true }))
    const audio = { start: 48, duration: 96, offset: 48, speed: 2 }
    expect(trackClips(seq().tracks.at(-1)!)).toMatchObject([audio])
    edit(cmd('version.convert', { trackId: 'a' }))
    expect(seq().tracks.at(-1)?.clips).toMatchObject([audio])
  })

  it('AI 结果按素材 ID 切换，静音版本撤下配对，转普通保留分镜并交接音轨', () => {
    const { project, seq, edit } = fixture()
    edit(video, cmd('frame.set', { at: 0, assetId: 'f0' }))
    selectVersion(project, 's', 'v', 'film')
    selectVersion(project, 's', 'v', 'film')
    expect(seq().tracks).toHaveLength(3)
    edit(cmd('track.move', { start: 200 }), cmd('track.resize', { duration: 240 }))
    expect(seq().tracks[2].clips[0]).toMatchObject({ start: 200, duration: 240, stream: 1, assetId: 'film' })
    selectVersion(project, 's', 'v', 'silent')
    expect(seq().tracks).toHaveLength(1)
    edit(cmd('version.select', { assetId: 'film' }), cmd('version.convert', { id: 'copy' }))
    const [draft, copy, a, b] = seq().tracks
    expect(draft).toMatchObject({ hidden: true, selectedId: 'film', versions: ['film', 'silent'], frames: [{ assetId: 'f0' }] })
    expect(copy).toMatchObject({ id: 'copy', kind: 'video', clips: [{ assetId: 'film', start: 200, duration: 240 }] })
    expect([a, b].map(t => t.clips[0].link)).toEqual([copy.clips[0].link, copy.clips[0].link])
    expect(a.linkedTrackId).toBeUndefined()
  })

  it('同批移动、裁短、转普通沿最新切点交接；显式重选补原声，保存与重复选版保现有配对', () => {
    const { project, seq, edit } = fixture()
    edit(video, cmd('version.select', { assetId: 'film' }), cmd('track.move', { start: 30 }),
      cmd('track.resize', { duration: 120 }), cmd('version.convert', { id: 'copy' }))
    for (const t of seq().tracks.slice(1)) expect(t.clips[0]).toMatchObject({ start: 30, duration: 120 })
    const copy = structuredClone(seq().tracks.slice(1))
    applyTimelineEdit(project, 'sequences.save', { sequence: seq() })
    expect(seq().tracks.slice(1)).toEqual(copy)
    selectVersion(project, 's', 'v', 'film')
    const selected = structuredClone(seq().tracks)
    expect(selected.filter(t => t.linkedTrackId === 'v')).toHaveLength(2)
    selectVersion(project, 's', 'v', 'film')
    expect(seq().tracks).toEqual(selected)
    edit(cmd('version.select', { assetId: 'silent' }))
    expect(seq().tracks.slice(1)).toEqual(copy)
  })

  it('重连同一版本按真实流数保留现有轨，原声锁定时整批换版回滚', () => {
    const { project, seq, edit } = fixture()
    edit(video, cmd('version.select', { assetId: 'film' }))
    const [, first, second] = seq().tracks
    edit(cmd('track.set', { trackId: second.id, locked: true }))
    const before = structuredClone(project)
    expect(() => selectVersion(project, 's', 'v', 'silent')).toThrow('解锁')
    expect(project).toEqual(before)
    project.assets[0].audioStreams = 1
    edit(cmd('track.set', { trackId: second.id, locked: false }), cmd('version.select', { assetId: 'film' }))
    expect(seq().tracks.slice(1)).toEqual([first])
  })

  it('AI 原声跟随源轨锁，解除关联后可独立精剪，换版保留已解绑音轨', () => {
    const { project, seq, edit } = fixture()
    edit(video, cmd('version.select', { assetId: 'film' }), cmd('track.set', { locked: true }))
    const audio = seq().tracks[1]
    const unlink = cmd('clip.unlink', { trackId: audio.id, id: audio.clips[0].id })
    const ripple = fine('ripple', audio.clips[0].id, -10, audio.id)
    const before = structuredClone(project)
    expect(() => edit(unlink)).toThrow('解锁')
    expect(() => edit(ripple)).toThrow('解绑')
    expect(project).toEqual(before)
    edit(cmd('track.set', { locked: false }), unlink, ripple, cmd('version.select', { assetId: 'silent' }))
    expect(seq().tracks.map(t => t.duration)).toEqual([360, 350, 360])
    expect(seq().tracks.slice(1).every(t => !t.linkedTrackId && !t.clips[0].link)).toBe(true)
  })

  it('AI 配音以轨内帧保存台词、音色及长度，缩放后可转普通音轨', () => {
    const { seq, project, edit } = fixture()
    edit({ op: 'track.add', args: { kind: 'aiAudio', id: 'v', duration: 240 } }, cmd('track.set', { mode: 'tts' }),
      cmd('cue.set', { id: 'line', at: 48, duration: 96, text: '晚安', voice: '轻声' }), cmd('track.resize', { duration: 120, scale: true }))
    selectVersion(project, 's', 'v', 'music')
    edit(cmd('version.convert', {}))
    expect(seq().tracks[0]).toMatchObject({ muted: true, mode: 'tts', cues: [{ at: 24, duration: 48, text: '晚安', voice: '轻声' }] })
    expect(seq().tracks[1]).toMatchObject({ kind: 'audio', clips: [{ assetId: 'music', duration: 120 }] })
  })
})
