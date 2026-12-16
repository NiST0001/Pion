import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { exec, ffmpeg, hasFFmpeg, mediaCommand, mediaRoot } from '../fixtures'
import { CommandRunner } from '../../../../src/main/command-runner'
import { livePlan, renderPreview, renderSequence } from '../../../../src/main/creation/render'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'
import type { OpenProject, Sequence } from '../../../../src/shared/creation'

const movie = '音画 ; [2].mkv', lut = 'swap.png', tile = 'tile.png'
function project(root: string): OpenProject {
  const cut = { start: 2, duration: 6, offset: 0, assetId: movie }
  const sequence: Sequence = { id: 's', name: '', width: 64, height: 48, fps: 24000, fpsDen: 1001, sampleRate: 48000, updatedAt: 1,
    captions: [{ id: 'c', text: 'M', start: 4, duration: 1, size: 14 }], bus: { volume: 0.5 }, tracks: [
      { id: 'i', name: '', kind: 'image', ...cut, clips: [{ ...cut, id: 'i', assetId: tile, scale: 0.25,
        animation: { opacity: [{ at: 0, value: 0 }, { at: 4, value: 1 }] } }] },
      { id: 'v', name: '', kind: 'video', ...cut, clips: [{ ...cut, id: 'v', grade: { lutId: lut }, speed: 2, speedKeys: [{ at: 3, speed: -2 }] }] },
      { id: 'a', name: '', kind: 'audio', ...cut, clips: [{ ...cut, id: 'l', duration: 3, pan: -1 },
        { ...cut, id: 'r', start: 5, duration: 3, pan: 1, volume: 0.5 }] }
    ] }
  return {
    entry: { id: 'p', name: '', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: '', version: 1, revision: 1, updatedAt: 1, types: [], entities: [], jobs: [], sequences: [sequence],
      assets: [movie, lut, tile].map(path => ({ id: path, name: path, path, kind: path === movie ? 'video' : 'image',
        width: 8, height: 8, tags: [], folder: '', updatedAt: 1 })) }
  }
}

it('只编排本地输入，按通道去重；隐藏、静音和旁路省去相应输入', () => {
  const root = join(tmpdir(), 'oneiron-live'), open = project(root)
  const run = vi.spyOn(CommandRunner.prototype, 'run')
  const seq = open.project.sequences[0]
  Object.assign(seq, { width: 1080, height: 1920 })
  const plan = livePlan(open, seq.id)
  expect(plan).toMatchObject({ width: 540, height: 960 })
  expect(plan.video.sources).toEqual([movie, lut, tile].map(file => join(root, file)))
  expect(plan.video.graph).toMatch(/drawtext=.*scale=540:960,setsar=1,settb=1001\/24000,setpts=N,format=rgba$/)
  expect(plan.audio?.sources).toEqual([join(root, movie)])
  expect(plan.audio?.graph).toMatch(/\[stereo\];\[stereo\]anull$/)
  seq.tracks[0].hidden = true
  seq.tracks[1].clips[0].grade!.enabled = false
  seq.tracks[2].muted = true
  const silent = livePlan(open, seq.id)
  expect(silent.video.sources).toEqual([join(root, movie)])
  expect(silent).not.toHaveProperty('audio')
  expect(run).not.toHaveBeenCalled()
})

it.runIf(hasFFmpeg)('缩放和顺时针旋转共用剪辑时钟，逐帧、切开、换机位和区间成片保持同一画心', async () => {
  const root = await mediaRoot('oneiron-motion-', 'ffmpeg'), open = project(root)
  const media = mediaCommand({ cwd: root })
  await media('-f', 'lavfi', '-i', 'color=white:s=64x32,format=rgba,drawbox=w=32:h=32:c=red:t=fill', '-frames:v', '1', tile)
  const [seq] = open.project.sequences
  delete seq.captions
  seq.tracks.splice(1)
  const [c] = seq.tracks[0].clips
  c.offset = 4
  c.animation = { scale: [{ at: 4, value: 0.5, ease: 'smooth' }, { at: 8, value: 1 }],
    rotation: [{ at: 4, value: 0 }, { at: 6, value: 90, ease: 'hold' }, { at: 8, value: 0 }] }
  const raw = ['-pix_fmt', 'rgb24', '-f', 'rawvideo', '-']
  async function playback(id: string) {
    const { video } = livePlan(open, id)
    return media('-i', tile, '-filter_complex', video.graph + ',format=rgb24[out]', '-map', '[out]', ...raw)
  }
  const bytes = 64 * 48 * 3
  const frame = (data: Buffer, n: number) => data.subarray(n * bytes, (n + 1) * bytes)
  const original = await playback(seq.id)
  expect(original.length).toBe(8 * bytes)
  const bounds = (data: Buffer) => {
    const xs: number[] = [], ys: number[] = []
    for (let p = 0; p < 64 * 48; p++) if (data[p * 3] > 128) { xs.push(p % 64); ys.push(Math.floor(p / 64)) }
    return [Math.max(...xs) - Math.min(...xs) + 1, Math.max(...ys) - Math.min(...ys) + 1]
  }
  for (const [n, w, h] of [[2, 32, 16], [4, 24, 48], [6, 64, 32]]) {
    const [width, height] = bounds(frame(original, n))
    expect(Math.abs(width - w), '帧宽 ' + n).toBeLessThanOrEqual(1)
    expect(Math.abs(height - h)).toBeLessThanOrEqual(1)
  }
  expect(frame(original, 4)[(12 * 64 + 32) * 3 + 1]).toBeLessThan(5)
  expect(frame(original, 4)[(36 * 64 + 32) * 3 + 1]).toBeGreaterThan(245)
  applyTimelineEdit(open.project, 'timeline.edit', { sequenceId: seq.id,
    edits: [{ op: 'clip.split', args: { trackId: 'i', id: c.id, at: 5 } }] })
  expect((await playback(seq.id)).equals(original)).toBe(true)
  open.project.sequences.push({ ...seq, id: 'program', tracks: [], compositions: [{ id: 'n', name: '', start: 0,
    duration: 4, angles: [{ id: 'a', sequenceId: seq.id, offset: 3 }, { id: 'b', sequenceId: seq.id, offset: 3 }],
    cuts: [{ at: 1, angleId: 'b' }] }] })
  expect((await playback('program')).equals(original.subarray(3 * bytes, 7 * bytes))).toBe(true)
  await renderSequence(open, seq.id, 'cut.mp4', { start: 3, end: 7 })
  const cut = await media('-i', 'cut.mp4', ...raw)
  for (let n = 3; n < 7; n++) {
    const still = await media('-i', await renderPreview(open, seq.id, n), ...raw)
    expect(still.equals(frame(original, n)), '预览帧 ' + n).toBe(true)
    const exported = bounds(frame(cut, n - 3))
    bounds(still).forEach((size, i) => expect(Math.abs(size - exported[i])).toBeLessThanOrEqual(1))
  }
})

it.runIf(hasFFmpeg)('切台用一条同步画面带和原混音，三路共用原片并逐帧匹配已保存切点', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-switch-')), open = project(root)
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const media = (...args: string[]) => exec(ffmpeg, ['-nostdin', '-v', 'error', '-filter_complex_threads', '1', ...args],
    { cwd: root, encoding: 'buffer' })
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=24:d=1,drawbox=w=iw:h=ih:t=fill:c=lime:enable='gte(n,8)',"
    + "drawbox=w=iw:h=ih:t=fill:c=blue:enable='gte(n,16)'", '-f', 'lavfi', '-i', 'sine=f=550:r=48000:d=1',
    '-c:v', 'ffv1', '-c:a', 'pcm_s16le', movie)
  const [src] = open.project.sequences
  const clip = { id: 'x', start: 0, duration: 24, offset: 0, assetId: movie }
  Object.assign(src, { fps: 24, fpsDen: 1, captions: [], tracks: ['video', 'audio'].map(kind =>
    ({ ...clip, id: kind, name: '', kind, clips: [{ ...clip, id: kind }] })) })
  const angles = ['A', 'B', 'C'].map((id, i) => ({ id, sequenceId: src.id, offset: i * 8 }))
  const part = { id: 'take', start: 2, duration: 6, name: '三机', angles, cuts: [{ at: 2, angleId: 'C' }, { at: 4, angleId: 'B' }] }
  open.project.sequences.push({ ...src, id: 'master', tracks: [], compositions: [part] })
  const original = structuredClone(open)
  const bank = livePlan(open, 'master', 'take'), program = livePlan(open, 'master')
  expect(open).toEqual(original)
  expect(bank).toMatchObject({ width: 64, height: 144, viewHeight: 48, audio: program.audio })
  expect(bank.video.sources).toEqual([join(root, movie)])
  // At frame 6 camera B is on source frame 12; the switcher also needs A at frame 4.
  expect(livePlan(open, 'master', undefined, 6).video.seeks).toEqual([11 / 24])
  expect(livePlan(open, 'master', 'take', 6).video.seeks).toEqual([3 / 24])
  expect(() => livePlan(open, 'master', 'gone')).toThrow('机位')
  const stream = async (plan: typeof bank) => (await media('-i', movie, '-filter_complex',
    `${plan.video.graph}[out]`, '-map', '[out]', '-fps_mode', 'passthrough', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')).stdout
  const strip = await stream(livePlan(open, 'master', 'take', 1)), saved = await stream(livePlan(open, 'master', undefined, 1))
  const bytes = 64 * 48 * 4
  expect(strip.length).toBe(7 * bytes * 3)
  for (let n = 0; n < 7; n++) {
    const index = [0, 0, 0, 2, 2, 1, 1][n]
    const offset = (n * 3 + index) * bytes
    expect(strip.subarray(offset, offset + bytes).equals(saved.subarray(n * bytes, (n + 1) * bytes))).toBe(true)
    for (let camera = 0; camera < 3; camera++) {
      expect(strip[(n * 3 + camera) * bytes + camera] > 240).toBe(n > 0)
    }
  }
})

it.runIf(hasFFmpeg)('独立管道从指定帧播放，变速、调色、字幕和透明动画对齐预览，声像和音量对齐成片', async () => {
  const root = await mediaRoot('oneiron live-', 'ffmpeg'), open = project(root)
  const media = (...args: string[]) => exec(ffmpeg, ['-nostdin', '-hide_banner', '-v', 'error', ...args], { cwd: root, encoding: 'buffer' })
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=24000/1001:d=0.5,drawbox=w=iw:h=ih:t=fill:c=lime:enable='gte(n,3)'",
    '-f', 'lavfi', '-i', 'sine=f=1000:r=48000:d=0.5,pan=stereo|c0=c0|c1=c0', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', movie)
  await media('-f', 'lavfi', '-i', 'haldclutsrc=level=2,colorchannelmixer=rr=0:rg=1:gr=1:gg=0', '-frames:v', '1', lut)
  await media('-f', 'lavfi', '-i', 'color=white@0.5:s=8x8,format=rgba', '-frames:v', '1', tile)
  const { video, audio } = livePlan(open, 's')
  const pipe = ({ sources, graph }: typeof video, tail: string) => [
    ...sources.flatMap(file => ['-protocol_whitelist', 'file', '-i', `file:${file}`]), '-filter_complex', `${graph},${tail}[out]`, '-map', '[out]']
  const { stdout: frames, stderr } = await media('-v', 'info', ...pipe(video, 'trim=start_frame=3,showinfo'),
    '-fps_mode', 'passthrough', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
  expect(stderr.toString()).toContain('time_base: 1001/24000, frame_rate: 24000/1001')
  expect([...stderr.toString().matchAll(/\bn:\s*\d+\s+pts:\s*(\d+)/g)].map(m => Number(m[1]))).toEqual([3, 4, 5, 6, 7])
  const stride = 64 * 48 * 4
  expect(frames).toHaveLength(5 * stride)
  // Starting the canvas at the playhead must match a linear decode, including timed captions.
  const seek = livePlan(open, 's', undefined, 3)
  expect(seek.video.graph).toContain('trim=end_frame=5,setpts=PTS+3[v0]')
  expect(seek.audio).toEqual(audio)
  expect(seek.video.seeks).toBeUndefined() // The reverse half of this shot still needs source frame zero.
  const resumed = await media('-v', 'info', ...pipe(seek.video, 'showinfo'),
    '-fps_mode', 'passthrough', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
  expect(resumed.stderr.toString()).toMatch(/\bn:\s*0\s+pts:\s*3\b/)
  expect(resumed.stdout.equals(frames)).toBe(true)
  const hues = (bytes: Buffer) => [0, 1, 2, 3, 4].map(n => bytes[n * stride] > 200 ? 'R' : 'G').join('')
  expect(hues(frames)).toBe('GRRRG')
  const still = await renderPreview(open, 's', 4)
  const preview = await media('-i', still, '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
  expect(frames.subarray(stride, 2 * stride).equals(preview.stdout)).toBe(true)

  const time = (frame: number) => frame * 1001 / 24000
  const { stdout: wav } = await media(...pipe(audio!, `atrim=start=${time(1)}:end=${time(7)},asetpts=N/SR/TB`), '-c:a', 'pcm_s16le', '-f', 'wav', '-')
  const pcm = wav.subarray(wav.indexOf('data') + 8)
  expect(pcm).toHaveLength(6 * 2002 * 4)
  await renderSequence(open, 's', 'export.mp4')
  const { stdout: film } = await media('-i', 'export.mp4', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
  expect(hues(film.subarray(3 * stride))).toBe(hues(frames))
  const center = (24 * 64 + 32) * 4 + 2
  for (let n = 0; n < 5; n++) {
    const blue = frames[n * stride + center]
    expect(Math.abs(blue - 32 * Math.min(4, n + 1))).toBeLessThan(4)
    // The 4:2:0 export may quantize the tile; keep its error below half an animation step.
    expect(Math.abs(film[(n + 3) * stride + center] - blue)).toBeLessThan(16)
  }
  const { stdout: mix } = await media('-i', 'export.mp4', '-map', '0:a', '-f', 's16le', '-')
  for (const [frame, left, right] of [[1, 0, 0], [3, 2048, 0], [6, 0, 1024]]) {
    for (const [channel, level] of [left, right].entries()) {
      const peak = (bytes: Buffer, n: number) => Math.max(...Array.from({ length: 96 }, (_, i) =>
        Math.abs(bytes.readInt16LE((n * 2002 + 1000 + i) * 4 + channel * 2))))
      expect(Math.abs(peak(pcm, frame - 1) - level)).toBeLessThan(3)
      expect(Math.abs(peak(mix, frame) - level)).toBeLessThan(120)
    }
  }
})
