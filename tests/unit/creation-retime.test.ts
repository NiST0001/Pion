import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import type { Asset, CreationCommand, CreationProject } from '../../src/shared/creation'
import { importAssets } from '../../src/main/creation/assets'
import { proxyAction, withProxies } from '../../src/main/creation/proxies'
import { livePlan, renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import { audioRetime, retimePlan, retimeRange, sourceFrame, videoRetime } from '../../src/main/creation/retime'
import { applyTimelineEdit, shotPlan } from '../../src/main/creation/timeline'
import { compileTrack, storyboardFrames } from '../../src/main/creation/storyboard'

const seq = { fps: 30000, fpsDen: 1001, sampleRate: 48000 }
const cut = { start: 19, duration: 15, offset: 10, speed: -1.5,
  speedKeys: [{ at: 10, speed: 2 }, { at: 6, speed: 0.5 }, { at: 14, speed: -1 }] }
const frames = (clip: Parameters<typeof sourceFrame>[0]) => Array.from({ length: clip.duration }, (_, i) => sourceFrame(clip, i))

it('速度按片段相对帧换挡，倒放和折返共享最早源入点', () => {
  const { segments, sourceEnd } = retimePlan(cut)
  expect(segments.map(s => [s.at, s.from, s.to])).toEqual([[0, 19, 10], [6, 10, 12], [10, 12, 20], [14, 20, 19]])
  expect(sourceEnd).toBe(20)
  expect(frames(cut)).toEqual([18, 17, 15, 14, 12, 11, 10, 10, 11, 11, 12, 14, 16, 18, 19])
  expect(cut.speedKeys[0].at).toBe(10)
  expect(frames({ ...cut, speed: 1, speedKeys: [{ at: 0, speed: -1 }] })).toEqual(frames({ ...cut, speedKeys: [], speed: -1 }))
  for (const speed of [0, NaN, Infinity]) expect(() => retimePlan({ ...cut, speed })).toThrow('倍速')
  expect(() => retimePlan({ ...cut, speedKeys: [{ at: 0.5, speed: 1 }] })).toThrow('整数帧')
})

it('每个切点重定位速度点，含半帧源相位；延伸时沿用边界倍速', () => {
  for (let i = 1; i < cut.duration; i++) {
    const left = retimeRange(cut, 0, i), right = retimeRange(cut, i, cut.duration - i)
    expect(right.start).toBe(left.start + left.duration)
    expect([...frames(left), ...frames(right)]).toEqual(frames(cut))
    expect(retimePlan(right).segments[0].from).toBe(retimePlan(left).segments.at(-1)!.to)
  }
  expect(retimeRange(cut, 7, 5)).toMatchObject({ offset: 10.5, speed: 0.5, speedKeys: [{ at: 3, speed: 2 }] })
  expect(frames(retimeRange(cut, -2, 4))).toEqual([21, 20, 18, 17])
  expect(frames(retimeRange(cut, 14, 3))).toEqual([19, 18, 17])
})

const cmd = (op: string, args: Record<string, unknown>, trackId = 'v') => ({ op, args: { trackId, ...args } })
function timeline() {
  const asset = (id: string, kind: Asset['kind']): Asset => ({ id, name: id, kind, duration: 10, audioStreams: 2,
    path: id, folder: '', tags: [], updatedAt: 0 })
  const project: CreationProject = { id: 'p', name: '', version: 1, revision: 1, updatedAt: 0,
    assets: [asset('film', 'video'), asset('a', 'image'), asset('b', 'image')], entities: [], types: [], sequences: [], jobs: [] }
  const save = (sequence: unknown) => applyTimelineEdit(project, 'sequences.save', { sequence })
  save({ ...seq, id: 's', tracks: [] })
  const edit = (...edits: CreationCommand[]) => applyTimelineEdit(project, 'timeline.edit', { sequenceId: 's', edits })
  const track = (id = 'v') => project.sequences[0].tracks.find(t => t.id === id)!
  return { project, save, edit, track }
}

it('两路原声跟随画面分段变速、切分、移轨和裁边，解绑后互相独立', () => {
  const { project, edit, track, save } = timeline()
  edit(cmd('track.add', { id: 'v', kind: 'video' }), cmd('track.add', { id: 'other', kind: 'video' }),
    cmd('clip.add', { ...cut, id: 'c', assetId: 'film' }), cmd('clip.split', { id: 'c', at: cut.start + 7 }))
  const right = track().clips[1]
  const linked = () => project.sequences[0].tracks.flatMap(t => t.clips.filter(c => c.link === right.link))
  expect(track().clips.flatMap(frames)).toEqual(frames(cut))
  expect(linked().map(c => c.offset)).toEqual([10.5, 10.5, 10.5])
  const sound = project.sequences[0].tracks[1]
  edit(cmd('clips.move', { ids: [right.id, sound.clips[1].id], delta: 20 }, 'other'),
    cmd('clip.trim', { id: sound.clips[1].id, start: right.start + 21, duration: 6 }, sound.id))
  expect(track('other').clips[0].start).toBe(right.start + 21)
  for (const clip of linked()) expect(frames(clip)).toEqual(frames(cut).slice(8, 14))
  const sequence = structuredClone(project.sequences[0])
  sequence.tracks.find(t => t.id === 'other')!.clips[0].speed = -0.3
  save(sequence)
  expect(linked().map(c => c.speed)).toEqual([-0.3, -0.3, -0.3])
  edit(cmd('clip.unlink', { id: right.id }, 'other'))
  track('other').clips[0].speedKeys![0].speed = 4
  expect(track(sound.id).clips[1].speedKeys![0].speed).toBe(2)
  const moved = structuredClone(project.sequences[0])
  moved.tracks[0].clips.push(moved.tracks.find(t => t.id === 'other')!.clips.pop()!)
  save(moved)
  expect(track().clips[1].link).toBeUndefined()
  expect(project.sequences[0].tracks).toHaveLength(4)
})

it('变速导入按折返后的可用源区间定长，跨段波纹与裁边同步多路原声', () => {
  const { project, edit, track } = timeline()
  edit(cmd('track.add', { id: 'v', kind: 'video' }),
    cmd('clip.add', { id: 'a', assetId: 'film', start: 0, offset: 290, speed: -2, speedKeys: [{ at: 2, speed: 1 }] }),
    cmd('clip.add', { ...cut, id: 'b', assetId: 'film' }))
  expect(track().clips[0].duration).toBe(12)
  const link = track().clips[1].link
  edit(cmd('clip.ripple', { id: 'a', delta: -3 }), cmd('clip.trim', { id: 'b', start: 23, duration: 6 }))
  const group = project.sequences[0].tracks.flatMap(t => t.clips.filter(c => c.link === link))
  expect(group).toHaveLength(3)
  for (const clip of group) {
    expect(clip).toMatchObject({ start: 23, offset: 10.5, duration: 6, speed: 0.5, speedKeys: [{ at: 3, speed: 2 }] })
    expect(frames(clip)).toEqual(frames(cut).slice(7, 13))
  }
})

it('十进制倒放裁到零帧时消除浮点残差，普通移动保留分数入点', () => {
  const { edit, track } = timeline()
  edit(cmd('track.add', { id: 'v', kind: 'video' }),
    cmd('clip.add', { id: 'c', assetId: 'film', start: 0, duration: 3, speed: -0.3 }),
    cmd('clip.split', { id: 'c', at: 1 }), cmd('clip.move', { id: 'c', start: 4 }))
  const [right, first] = track().clips
  expect(right.offset).toBe(0)
  expect(first.offset).toBeCloseTo(0.6)
  expect(frames(first).concat(frames(right))).toEqual([0, 0, 0])
})

it('左裁 AI 轨固定尾部；跨镜往返、右裁拉回和整轨缩放保留分镜和原声', () => {
  const { project, edit, track, save } = timeline()
  const resize = (duration: number, extra = {}) => cmd('track.resize', { duration, head: true, snap: false, ...extra })
  edit(cmd('track.add', { id: 'v', kind: 'aiVideo', start: 20, duration: 120, snap: false }),
    cmd('shot.set', { id: 'start', start: 0, prompt: '开场' }), cmd('shot.set', { id: 'mid', start: 30, prompt: '桥上' }),
    cmd('shot.set', { id: 'end', start: 90, prompt: '回家' }), cmd('frame.set', { id: 'a', at: 15, assetId: 'a' }),
    cmd('frame.set', { id: 'b', at: 50, assetId: 'b' }), cmd('version.select', { assetId: 'film' }))
  const original = structuredClone(track())
  edit(resize(75))
  expect(track()).toMatchObject({ start: 65, duration: 75, frames: [{ id: 'b', at: 5 }],
    shots: [{ id: 'mid', start: 0, prompt: '桥上' }, { id: 'end', start: 45 }] })
  for (const t of project.sequences[0].tracks.slice(1)) expect(t.clips[0]).toMatchObject({ start: 65, duration: 75 })
  expect(storyboardFrames(track())).toEqual([{ start: 0, duration: 5 }, { start: 5, duration: 40, assetId: 'b' }, { start: 45, duration: 30 }])
  expect(compileTrack(project, 's', 'v').assetIds).toEqual(['b'])
  expect(compileTrack(project, 's', 'v').prompt).not.toContain('开场')
  edit(resize(28, { snap: [1, 2] }))
  expect(track()).toMatchObject({ start: 110, duration: 30, frames: [], shots: [{ id: 'end', start: 0 }] })
  save(JSON.parse(JSON.stringify(project.sequences[0])))
  edit(resize(100), resize(60, { head: false }), resize(100, { head: false }), resize(120))
  expect(track()).toEqual(original)
  edit(resize(90, { scale: true }))
  expect(track().start).toBe(50)
  expect(shotPlan(track()).map(s => s.start)).toEqual([0, 23, 68])
  expect(track().frames?.map(f => f.at)).toEqual([11, 38])
})

it('左裁配音保留同帧台词顺序，已裁内容只在拉回后参与编排', () => {
  const { project, edit, track } = timeline()
  edit(cmd('track.add', { id: 'v', kind: 'aiAudio', duration: 90, mode: 'tts', snap: false }),
    ...['甲', '乙', '丙'].map((text, i) => cmd('cue.set', { id: text, text, at: i === 2 ? 60 : 10, duration: 4 })),
    cmd('track.resize', { duration: 31, head: true, snap: false }))
  expect(track().cues).toMatchObject([{ text: '丙', at: 1 }])
  expect(compileTrack(project, 's', 'v').prompt).toBe('丙')
  edit(cmd('track.resize', { duration: 90, head: true, snap: false }))
  expect(track().cues?.map(c => c.at)).toEqual([10, 10, 60])
  expect(compileTrack(project, 's', 'v').prompt).toBe('甲\n乙\n丙')
})

const ffmpeg = '/usr/bin/ffmpeg'
const local = it.runIf(existsSync(ffmpeg))
const sample = (frame: number) => Math.round(frame * seq.sampleRate * seq.fpsDen / seq.fps)
async function run(...args: string[]) {
  return (await promisify(execFile)(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
}
function media(source: string, graph: string, format: string) {
  return run('-f', 'lavfi', '-i', source, '-filter_complex', `[0]${graph}[out]`, '-map', '[out]', '-f', format, '-')
}

local('FFmpeg 成片逐帧匹配静帧预览，含慢放尾帧、快速跳帧和倒放', async () => {
  const source = 'nullsrc=s=8x8:r=30000/1001:d=2,geq=lum=N:cb=128:cr=128'
  for (const clip of [cut, retimeRange(cut, 1, 5), retimeRange(cut, 7, 8), { ...cut, speed: 0.25, speedKeys: [] },
    { ...cut, speed: 0.1, offset: 0.7, speedKeys: [{ at: 3, speed: -0.3 }, { at: 6, speed: 2.2 }] },
    { ...cut, speed: -1.4, offset: 0.2, speedKeys: [{ at: 4, speed: 1.3 }] }]) {
    const graph = [...videoRetime(seq, clip, 0), 'extractplanes=y'].join(',')
    const pixels = await media(source, graph, 'rawvideo')
    expect([...pixels.filter((_, i) => i % 64 === 0)]).toEqual(frames(clip))
  }
  const preview = await media(source, [...videoRetime(seq, cut, 0, 4), 'extractplanes=y'].join(','), 'rawvideo')
  expect(preview).toHaveLength(64)
  expect(preview[0]).toBe(sourceFrame(cut, 4))
})

local('原声先按正负 PTS 对齐到样本，再裁头和分段变速', async () => {
  const clip = { start: 3, duration: 30, offset: 4 }
  const graph = audioRetime(seq, clip, 0).join(',')
  for (const shift of [-17616, -1, 0, 1, 17616]) {
    const pcm = await media(`aevalsrc='eq(n,${sample(17)})':s=48000:d=1.5`, `asetpts=PTS+(${shift}),${graph}`, 'f32le')
    const pulse = sample(17) + shift - sample(clip.offset)
    expect(pcm.readFloatLE(pulse * 8)).toBeGreaterThan(0.5)
  }
  const rates = audioRetime(seq, { ...clip, speed: 2, speedKeys: [{ at: 10, speed: -1 }] }, 0).join(',')
  const tone = (delay: string) => media('sine=f=1000:r=48000:d=1.5', `${delay},${rates}`, 'f32le')
  expect((await tone('asetpts=PTS+17616')).equals(await tone('adelay=17616S:all=1'))).toBe(true)
})

local('原声比画面晚或早 367 ms，裁头后原片导出与 AAC 代理回放的声画切点一致', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-delay-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  for (const shift of [0.367, -0.367]) {
    const { project, save, edit } = timeline()
    const film = project.assets[0]
    film.path = `${shift}.mkv`
    film.audioStreams = 1
    // With early audio, Matroska shifts both streams forward: the picture starts at 367 ms.
    const change = shift > 0 ? 11 : 22
    await run('-f', 'lavfi', '-i', "color=red:s=64x32:r=30000/1001:d=1.001,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,11)'",
      '-itsoffset', String(shift), '-f', 'lavfi', '-i', `sine=f=1000:r=48000:d=1.1,aeval='val(0)*gte(n,${shift > 0 ? 0 : 35232})'`,
      '-c:v', 'ffv1', '-c:a', 'pcm_s16le', join(root, film.path))
    save({ ...seq, id: 's', width: 64, height: 32, tracks: [{ id: 'v', kind: 'video', clips: [
      { id: 'c', assetId: film.id, start: 0, duration: 27, offset: 0 }
    ] }] })
    edit(cmd('clip.trim', { id: 'c', start: 4 }))
    const open = { entry: { id: project.id, name: '', file: join(root, 'p.oneironproj'), openedAt: 1 }, project }
    const original = join(root, `${shift}.mp4`)
    await renderSequence(open, 's', original)
    await proxyAction(open, 'proxies.build', { ids: [film.id] })
    const proxy = await withProxies(open)
    expect(proxy.project.assets[0].path).not.toBe(film.path)
    for (const file of [original, (await renderPlayback(proxy, 's')).file]) {
      const rgb = await run('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
      const pcm = await run('-i', file, '-map', '0:a', '-ac', '1', '-f', 'f32le', '-')
      for (const n of [change - 1, change]) {
        const blue = rgb[n * 64 * 32 * 3 + 2] > 200
        const mid = sample(n + 0.5)
        const audible = Array.from({ length: 100 }, (_, i) => Math.abs(pcm.readFloatLE((mid + i) * 4))).some(v => v > 0.04)
        expect([blue, audible]).toEqual([n === change, n === change])
      }
    }
  }
})

it.runIf(existsSync(ffmpeg) && existsSync('/usr/bin/ffprobe'))('MPEG-TS 隐藏画面、静音最早声流、单帧及独立播放管道共用容器起点', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-ts-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', '/usr/bin/ffprobe')
  for (const earlySound of [false, true]) {
    const { project, save, track } = timeline()
    const open = { entry: { id: project.id, name: '', file: join(root, 'p.oneironproj'), openedAt: 1 }, project }
    const path = join(root, earlySound ? 'lead.MTS' : 'delay.ts')
    // Red turns blue 10 frames into the picture. The tone starts at that cut;
    // an optional earlier stream shifts both by another 10 frames even when muted.
    await run('-itsoffset', earlySound ? '0.4' : '0', '-f', 'lavfi', '-i',
      "color=red:s=64x32:r=25:d=1.2,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,10)'",
      '-f', 'lavfi', '-i', 'sine=f=440:r=48000:d=1.5', '-itsoffset', earlySound ? '0.8' : '0.4',
      '-f', 'lavfi', '-i', 'sine=f=1000:r=48000:d=0.6', '-map', '0:v', ...(earlySound ? ['-map', '1:a'] : []),
      '-map', '2:a', '-c:v', 'mpeg2video', '-bf', '0', '-c:a', 'mp2', '-f', 'mpegts', path)
    const [asset] = await importAssets(open, [path])
    expect(asset.audioStreams).toBe(earlySound ? 2 : 1)
    const peaks = asset.waveforms!.at(-1)!
    const first = peaks.findIndex(peak => peak > 0.05)
    expect(first * asset.duration! / 256).toBeCloseTo(earlySound ? 0.8 : 0.4, 1)
    save({ ...seq, id: 's', fps: 25, fpsDen: 1, width: 64, height: 32, tracks: [{ id: 'v', kind: 'video', clips: [
      { id: 'c', assetId: asset.id, start: 0, duration: 23, offset: 2 }
    ] }] })
    if (earlySound) project.sequences[0].tracks[1].muted = true
    const change = (earlySound ? 20 : 10) - 2
    const { video, audio } = livePlan(open, 's')
    const pipe = ({ sources, graph }: typeof video) => [...sources.flatMap(file => ['-i', file]), '-filter_complex', `${graph}[out]`, '-map', '[out]']
    const rgb = (...args: string[]) => run(...args, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
    const sound = (...args: string[]) => run(...args, '-ac', '1', '-f', 'f32le', '-')
    const live = await rgb(...pipe(video))
    const mix = await sound(...pipe(audio!))
    track().hidden = true
    const file = join(root, `${asset.id}.mp4`)
    await renderSequence(open, 's', file)
    const hidden = await sound('-i', file, '-map', '0:a')
    track().hidden = false
    for (const n of [change - 1, change]) {
      const still = await rgb('-i', await renderPreview(open, 's', n))
      const audible = (pcm: Buffer) => Array.from({ length: 96 }, (_, i) =>
        Math.abs(pcm.readFloatLE(((n + 0.5) * 1920 + i) * 4))).some(v => v > 0.04)
      expect([live[n * 64 * 32 * 3 + 2] > 200, still[2] > 200, audible(mix), audible(hidden)]).toEqual(Array(4).fill(n === change))
    }
  }
})

local('变速原声逐段折返，按有理帧率的绝对边界对齐双声道样本', async () => {
  const clip = { start: 3, duration: 31, offset: 4, speed: 2, speedKeys: [{ at: 9, speed: -1 }, { at: 21, speed: 0.5 }] }
  const source = `aevalsrc=if(lt(n\\,${sample(16)})\\,0.1\\,0.5):s=48000:d=2`
  const pcm = await media(source, audioRetime(seq, clip, 0).join(','), 'f32le')
  expect(pcm).toHaveLength((sample(34) - sample(3)) * 8)
  const loud = (at: number) => pcm.readFloatLE((sample(3 + at) - sample(3)) * 8) > 0.2
  expect([2, 8, 10, 18, 27].map(loud)).toEqual([false, true, true, false, false])
  for (const [duration, speed] of [[1, -0.25], [10, 0.25], [6, -0.5], [1, 4]]) {
    const short = { start: 3, duration, offset: 18.5, speed }
    const held = await media(source, audioRetime(seq, short, 0).join(','), 'f32le')
    expect(held).toHaveLength((sample(3 + duration) - sample(3)) * 8)
    expect(held.readFloatLE(held.length - 8)).toBeGreaterThan(0.2)
  }
})
