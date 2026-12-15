import { execFileSync } from 'node:child_process'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { ffmpeg, hasFFmpeg } from '../fixtures'
import { compose } from '../../../../src/main/creation/compositions'
import { exchange } from '../../../../src/main/creation/exchange'
import { livePlan, renderPreview, renderSequence } from '../../../../src/main/creation/render'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'
import type { OpenProject, Sequence } from '../../../../src/shared/creation'

const movie = '原片.nut'
const format = { width: 16, height: 16, fps: 30000, fpsDen: 1001, sampleRate: 44100, updatedAt: 0 }
async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-fades-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  const range = { start: 1, duration: 16 }
  const sequence: Sequence = { ...format, id: 's', name: '', tracks: (['video', 'audio'] as const).map(kind => ({
    ...range, id: kind, name: kind, kind, clips: [{ ...range, id: kind, assetId: movie, link: 'av', offset: 1, fadeIn: 5, fadeOut: 5 }]
  })) }
  const open: OpenProject = {
    entry: { id: 'p', name: '', file: join(root, 'p.oneironproj'), openedAt: 0 },
    project: { id: 'p', version: 1, name: '', revision: 1, updatedAt: 0, sequences: [sequence], types: [], jobs: [], entities: [],
      assets: [{ id: movie, name: movie, path: movie, kind: 'video', tags: [], folder: '', updatedAt: 0, audioStreams: 1 }] }
  }
  function split(...points: number[]) {
    applyTimelineEdit(open.project, 'timeline.edit', { sequenceId: 's', edits: points.map(at => ({
      op: 'clip.split', args: { trackId: 'video', id: 'video', at }
    })) })
    return open.project.sequences[0]
  }
  function nest(child: Sequence, ...points: number[]) {
    const parent: Sequence = { ...format, id: `parent-${child.id}`, name: '', tracks: [], compositions: [{
      id: 'part', name: '', start: 0, duration: 17, angles: ['A', 'B'].map(id => ({ id, sequenceId: child.id, offset: 0 })),
      cuts: points.map((at, i) => ({ at, angleId: i % 2 ? 'A' : 'B' }))
    }] }
    open.project.sequences.push(parent)
    return parent
  }
  return { open, sequence, split, nest, root }
}

it('嵌套和 OTIO 按绝对边界换算音画淡变，手动修改只重置所改的一端', async () => {
  const { open, sequence, split, nest, root } = await fixture()
  for (const t of sequence.tracks) Object.assign(t.clips[0], { fadeIn: 12, fadeOut: 12 })
  const edited = split(12, 6)
  const parent = nest(edited, 8, 10)
  // [6, 12) is inside both ramps: [1, 13) and [5, 17). Repeat the cut at a 5:4 rate.
  const fields = { fadeIn: 12, fadeInElapsed: 5, fadeOut: 12, fadeOutTail: 5 }
  for (const track of edited.tracks) expect(track.clips[1]).toMatchObject(fields)
  const file = join(root, '交换.otio')
  await exchange(open, 'exchange.export', { file, sequenceId: edited.id })
  parent.fps = 37500
  await exchange(open, 'exchange.import', { file, sequenceId: parent.id })
  const scaled = { start: 8, duration: 7, fadeIn: 15, fadeInElapsed: 7, fadeOut: 15, fadeOutTail: 6 }
  for (const track of open.project.sequences.at(-1)!.tracks) expect(track.clips[1]).toMatchObject(scaled)
  const middle = compose(open.project, parent).tracks.flatMap(t => t.clips).filter(c => c.start === 8)
  expect(middle).toHaveLength(2)
  for (const clip of middle) expect(clip).toMatchObject({ ...scaled, duration: 2, fadeOutTail: 11 })
  const change = structuredClone(edited)
  change.tracks[0].clips[1].fadeIn = 2
  change.tracks[1].clips[1].fadeOut = 2
  applyTimelineEdit(open.project, 'sequences.save', { sequence: change })
  const [picture, sound] = open.project.sequences[0].tracks.map(t => t.clips[1])
  expect(picture.fadeInElapsed).toBeUndefined()
  expect(picture.fadeOutTail).toBe(5)
  expect(sound.fadeOutTail).toBeUndefined()
  expect(sound.fadeInElapsed).toBe(5)
})

it('转场切开后保留原相位，旁路与效果重排保留相位，改时长从本段开头起算', async () => {
  const { sequence, open, split } = await fixture()
  const clip = sequence.tracks[0].clips[0]
  clip.transition = { kind: 'dissolve', duration: 12 }
  clip.effects = [{ kind: 'saturation', value: 0.5 }, { kind: 'brightness', value: 0.2 }]
  const changed = split(7)
  const save = (seq: Sequence) => {
    applyTimelineEdit(open.project, 'sequences.save', { sequence: seq })
    return structuredClone(open.project.sequences[0])
  }
  const edit = structuredClone(changed)
  const right = edit.tracks[0].clips[1]
  right.effects!.reverse()
  right.transition!.enabled = false
  const saved = save(edit)
  expect(saved.tracks[0].clips[1].transition).toMatchObject({ elapsed: 6, enabled: false })
  expect(saved.tracks[0].clips[1].effects![0].kind).toBe('brightness')
  Object.assign(saved.tracks[0].clips[1].transition!, { duration: 4, enabled: true })
  const [left, revised] = save(saved).tracks[0].clips
  expect(revised.transition).toEqual({ kind: 'dissolve', duration: 4, enabled: true })
  expect(left.transition).toEqual({ kind: 'dissolve', duration: 12, elapsed: 0 })
})

it.runIf(hasFFmpeg)('逐帧、逐采样核对切分和两层机位切点，预览及区间成片延续淡变', async () => {
  const { open, sequence, split, nest, root } = await fixture()
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  const media = (...args: string[]) => execFileSync(ffmpeg, ['-nostdin', '-v', 'error', ...args], { cwd: root })
  media('-f', 'lavfi', '-i', 'color=white:s=16x16:r=30000/1001:d=1', '-f', 'lavfi', '-i', 'aevalsrc=0.5|0.5:s=44100:d=1',
    '-c:v', 'ffv1', '-c:a', 'pcm_f32le', movie)
  const stride = 16 * 16 * 4
  function read(seq: Sequence) {
    const { video, audio } = livePlan(open, seq.id)
    const pipe = ({ sources, graph }: typeof video) => [...sources.flatMap(file => ['-i', file]), '-filter_complex', `${graph}[out]`, '-map', '[out]']
    const frames = media(...pipe(video), '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
    const samples = media(...pipe(audio!), '-f', 'f32le', '-')
    expect(frames).toHaveLength(17 * stride)
    expect(samples).toHaveLength(Math.round(17 * 44100 * 1001 / 30000) * 8)
    return { levels: Array.from({ length: 17 }, (_, i) => frames[i * stride]), samples }
  }
  const whole = read(sequence)
  for (let n = 1; n < 17; n++) {
    const amount = Math.min(n - 1, 5, 17 - n) / 5
    expect(Math.abs(whole.levels[n] - 255 * amount)).toBeLessThan(2)
    expect(whole.samples.readFloatLE(Math.round(n * 44100 * 1001 / 30000) * 8)).toBeCloseTo(amount / 2, 4)
  }
  const parent = nest(nest(sequence, 3, 14), 5, 7, 11, 13, 16)
  function compare(seq: Sequence, reference = whole) {
    const cut = read(seq)
    expect(cut.levels).toEqual(reference.levels)
    expect(cut.samples.equals(reference.samples)).toBe(true)
  }
  compare(parent)
  compare(split(15, 13, 5, 3))
  compare(parent)
  const output = '区间.mp4'
  await renderSequence(open, parent.id, output, { start: 4, end: 16 })
  const decode = (file: string) => media('-i', file, '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
  const excerpt = decode(output)
  expect(excerpt).toHaveLength(12 * stride)
  for (let n = 4; n < 16; n++) expect(Math.abs(excerpt[(n - 4) * stride] - whole.levels[n])).toBeLessThan(5)
  for (const n of [4, 15]) expect(decode(await renderPreview(open, parent.id, n))[0]).toBe(whole.levels[n])

  // A slice can start inside both ramps and an independent incoming transition.
  open.project.sequences[0] = sequence
  for (const t of sequence.tracks) Object.assign(t.clips[0], { fadeIn: 12, fadeOut: 12 })
  sequence.tracks[0].clips[0].transition = { kind: 'dissolve', duration: 10 }
  const layered = read(sequence)
  split(12, 6)
  compare(parent, layered)
})
