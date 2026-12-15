import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readdir, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { CommandRunner } from '../../src/main/command-runner'
import { renderAnimatic, renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import type { Asset, Clip, OpenProject, Sequence, Track } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg'
const ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg))
let root: string
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron 剪辑-'))
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
})
afterEach(async () => {
  vi.unstubAllEnvs()
  await rm(root, { recursive: true, force: true })
})

function project(tracks: Track[], files: Record<string, Asset['kind']>, fps = 10, fpsDen = 1): OpenProject {
  const sequence: Sequence = { id: 's', name: '短片', tracks, width: 64, height: 48, fps, fpsDen, sampleRate: 48000, updatedAt: 1 }
  const assets = Object.entries(files).map(([path, kind]) => ({ id: path, name: path, path, kind, updatedAt: 1, tags: [], folder: '' }))
  return {
    entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: 'p', version: 1, revision: 1, updatedAt: 1, assets, types: [], entities: [], sequences: [sequence], jobs: [] }
  }
}

async function media(...args: string[]) {
  const { stdout } = await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { cwd: root, encoding: 'buffer' })
  return stdout
}

async function pixels(file: string, width = 64, height = 48) {
  const bytes = await media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
  return Array.from({ length: bytes.length / (width * height * 3) }, (_, frame) => (x = width / 2, y = height / 2) => {
    const at = ((frame * height + y) * width + x) * 3
    return [...bytes.subarray(at, at + 3)]
  })
}

local('按帧裁切视频，在上层合成旋转半透明图；单独选声流、调整音量和淡变，混入 AI 音频', async () => {
  const source = '双声流 ; [1].mkv'
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=10:d=2,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,8)'",
    '-f', 'lavfi', '-i', 'anullsrc=r=48000:d=2', '-f', 'lavfi', '-i', 'sine=f=1000:r=48000:d=2,pan=stereo|c0=c0|c1=c0',
    '-map', '0:v', '-map', '1:a', '-map', '2:a', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', source, '-map', '2:a', 'voice.wav')
  await media('-f', 'lavfi', '-i', 'color=lime:s=16x16,setsar=2', '-frames:v', '1', 'top.png')
  const clip = { id: 'v', assetId: source, start: 2, duration: 10, offset: 4 }
  const open = project([
    { id: 'top', name: '', kind: 'image', start: 4, duration: 4, clips: [{ id: 'top', assetId: 'top.png',
      start: 4, duration: 4, offset: 0, x: 12, y: -4, scale: 0.5, rotation: 90, opacity: 0.5, fadeIn: 2 }] },
    { id: 'v', name: '', kind: 'video', start: 2, duration: 10, clips: [clip] },
    { id: 'a', name: '', kind: 'audio', start: 2, duration: 10, clips: [{ ...clip, id: 'a', stream: 1, volume: 0.5, fadeIn: 3, fadeOut: 3 }] },
    { id: 'm', name: '', kind: 'audio', start: 2, duration: 10, muted: true, clips: [{ ...clip, id: 'm', stream: 1 }] },
    { id: 'ai', name: '', kind: 'aiAudio', start: 12, duration: 2, clips: [], selectedId: 'voice.wav' }
  ], { [source]: 'video', 'voice.wav': 'audio', 'top.png': 'image' })
  const file = join(root, '成片.mp4')
  await renderSequence(open, 's', file)
  const frames = await pixels(file)
  expect(frames).toHaveLength(14)
  expect(Math.max(...frames[1]())).toBeLessThan(10)
  expect(frames[2]()[0]).toBeGreaterThan(230)
  expect(frames[4](44, 20)[0]).toBeGreaterThan(230)
  expect(frames[5](32, 20)[0]).toBeGreaterThan(230)
  const [red, green, blue] = frames[6](44, 8)
  expect(red).toBeLessThan(20)
  expect(Math.abs(green - 127)).toBeLessThan(10)
  expect(Math.abs(blue - 127)).toBeLessThan(10)
  expect(frames[8](44, 8)[2]).toBeGreaterThan(230)
  expect(Math.max(...frames[12]())).toBeLessThan(10)

  const pcm = await media('-i', file, '-map', '0:a', '-af', 'pan=mono|c0=c0', '-f', 'f32le', '-')
  const peak = (frame: number) => {
    let value = 0
    for (let i = frame * 4800; i < frame * 4800 + 960; i++) value = Math.max(value, Math.abs(pcm.readFloatLE(i * 4)))
    return value
  }
  expect(peak(1)).toBeLessThan(0.001)
  expect(peak(2)).toBeLessThan(0.01)
  expect(peak(6)).toBeCloseTo(0.0625, 2)
  expect(peak(11)).toBeLessThan(0.025)
  expect(peak(13)).toBeCloseTo(0.125, 2)
})

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('按序列帧导出区间，叠图、淡入、字幕和双声道混音沿原时钟，合成后改尺寸与帧率', async () => {
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=10:d=1,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,6)'",
    '-f', 'lavfi', '-i', 'sine=f=1000:r=48000:d=1,pan=stereo|c0=c0|c1=c0', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', 'source.mkv')
  await media('-f', 'lavfi', '-i', 'color=lime:s=64x48', '-frames:v', '1', 'layer.png')
  const cut = { start: 2, duration: 8, offset: 2, assetId: 'source.mkv' }
  const before = { id: 'left', start: 0, duration: 4, offset: 0, assetId: 'offline' }
  const after = { ...before, id: 'right', start: 9 }
  const open = project([
    { id: 'i', name: '', kind: 'image', ...cut, clips: [{ ...cut, id: 'i', assetId: 'layer.png', x: 12, y: -6, scale: 0.25, fadeIn: 4 }] },
    { id: 'v', name: '', kind: 'video', ...cut, clips: [{ ...cut, id: 'v' }] },
    { id: 'l', name: '', kind: 'audio', ...cut, clips: [{ ...cut, id: 'l', pan: -1, fadeIn: 4 }] },
    { id: 'r', name: '', kind: 'audio', ...cut, clips: [{ ...cut, id: 'r', pan: 1, start: 6, duration: 2, volume: 0.5 }] },
    { id: 'o', name: '', kind: 'video', start: 0, duration: 13, clips: [before, after] }
  ], { 'source.mkv': 'video', 'layer.png': 'image' })
  const sequence = open.project.sequences[0]
  sequence.captions = [{ id: 'm', start: 7, duration: 1, text: 'M', size: 16 }]
  const file = join(root, 'excerpt.mp4')
  const progress = vi.fn()
  await renderSequence(open, 's', file, { start: 4, end: 9, width: 129, height: 105, fps: 20000, fpsDen: 1001, codec: 'mpeg4' }, progress)
  expect(progress).toHaveBeenNthCalledWith(1, 0, 10)
  expect(progress).toHaveBeenLastCalledWith(10, 10)
  progress.mockClear()
  await expect(renderSequence(open, 's', file, { start: 4, end: 5 }, progress)).rejects.toThrow('FFmpeg 导出失败')
  expect(progress).not.toHaveBeenCalledWith(1, 1)
  const { streams } = JSON.parse((await exec(ffprobe, ['-v', 'error', '-show_streams', '-of', 'json', file])).stdout)
  expect(streams).toMatchObject([
    { codec_name: 'mpeg4', width: 129, height: 105, avg_frame_rate: '20000/1001', nb_frames: '10' },
    { codec_name: 'aac', channels: 2, sample_rate: '48000', duration_ts: 24000 }
  ])
  const frames = await pixels(file, 129, 105)
  expect(Math.max(...frames[0](8, 0))).toBeLessThan(10)
  expect(frames.map(pixel => pixel(8, 12)[0] > 200 ? 'R' : 'B').join('')).toBe('RRRRBBBBBB')
  expect(Math.abs(frames[0](88, 40)[1] - 127)).toBeLessThan(10)
  expect(frames[4](88, 40)[1]).toBeGreaterThan(230)
  const title = (frame: number) => {
    for (let y = 56; y < 96; y++) for (let x = 32; x < 96; x++) if (frames[frame](x, y)[1] > 150) return true
    return false
  }
  expect([5, 6, 7, 8].map(title)).toEqual([false, true, true, false])
  const pcm = await media('-i', file, '-map', '0:a', '-f', 'f32le', '-')
  for (const [frame, left, right] of [[0, 0.08, 0], [2, 0.125, 0.0625], [4, 0.125, 0]]) {
    const at = frame * 4800 + 2400
    const peak = (channel: number) => Math.max(...Array.from({ length: 96 }, (_, i) => Math.abs(pcm.readFloatLE((at + i) * 8 + channel * 4))))
    expect(Math.abs(peak(0) - left)).toBeLessThan(0.008)
    expect(Math.abs(peak(1) - right)).toBeLessThan(0.008)
  }
  expect(sequence).toMatchObject({ width: 64, height: 48, fps: 10, fpsDen: 1 })
})

local('分数帧率序列区间降帧保入点、独立静音段和最短一帧，跳过区间外的原件', async () => {
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=30000/1001:d=1,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,6)'", '-c:v', 'ffv1', 'v.mkv')
  const cut = { start: 2, duration: 8, offset: 2 }
  const open = project([
    { id: 'v', name: '', kind: 'video', ...cut, clips: [{ ...cut, id: 'v', assetId: 'v.mkv' }] },
    { id: 'a', name: '', kind: 'audio', start: 0, duration: 5, clips: [{ id: 'a', assetId: 'offline', start: 0, duration: 5, offset: 0 }] }
  ], { 'v.mkv': 'video' }, 30000, 1001)
  const file = join(root, 'short.mp4')
  await renderSequence(open, 's', file, { start: 5, end: 9, fps: 24 })
  const frames = await pixels(file)
  expect(frames.map(pixel => pixel()[0] > 200 ? 'R' : 'B').join('')).toBe('RBB')
  const pcm = await media('-i', file, '-map', '0:a', '-f', 's16le', '-')
  expect(pcm.length).toBeGreaterThan(0)
  expect(pcm.some(Boolean)).toBe(false)
  const single = join(root, 'single.mp4')
  await renderSequence(open, 's', single, { start: 9, fps: 10 })
  expect(await pixels(single)).toHaveLength(1)
})

it('仅订阅导出时启用进度，跨块读帧并保留末帧后的封装错误', async () => {
  const open = project([{ id: 'ai', name: '', kind: 'aiVideo', start: 0, duration: 10, clips: [] }], {})
  const progress = vi.fn()
  const run = vi.spyOn(CommandRunner.prototype, 'run').mockImplementation(async (_id, _spec, emit) => {
    emit({ stream: 'stdout', text: 'fra' })
    emit({ stream: 'stderr', text: 'frame=9\n' })
    emit({ stream: 'stdout', text: 'me=2\r\nprogress=continue\nframe=2\nframe=6\nframe=10\nprogress=end\n' })
    emit({ stream: 'stderr', text: 'muxer failed' })
    return { exitCode: 1, durationMs: 1, cancelled: false, timedOut: false }
  })
  await expect(renderSequence(open, 's', 'cut.mp4', undefined, progress)).rejects.toThrow('muxer failed')
  expect(progress.mock.calls).toEqual([[0, 10], [2, 10], [6, 10]])
  await expect(renderSequence(open, 's', 'other.mp4')).rejects.toThrow('FFmpeg 导出失败')
  await expect(renderPreview(open, 's', 0)).rejects.toThrow('FFmpeg 预览失败')
  expect(run.mock.calls.map(([, spec]) => spec.args.includes('-progress'))).toEqual([true, false, false])
})

it('导出区间、尺寸、帧率和编码参数按指定值处理', async () => {
  const open = project([{ id: 'ai', name: '', kind: 'aiVideo', start: 0, duration: 10, clips: [] }], {})
  const render = (options: Record<string, unknown>) => renderSequence(open, 's', 'cut.mp4', options)
  for (const options of [{ start: -1 }, { start: 0.5 }, { end: 11 }, { start: 7, end: 7 }]) {
    await expect(render(options)).rejects.toThrow('区间')
  }
  await expect(render({ width: 0 })).rejects.toThrow('宽高')
  await expect(render({ fpsDen: 0 })).rejects.toThrow('帧率')
  await expect(render({ codec: 'missing' })).rejects.toThrow('libx264、libx265、mpeg4、prores_ks')
})

local('分镜参考只含勾选图，独立于轨道起点和成片版本；保有理帧率、多帧、切镜空白和首图延展', async () => {
  for (const color of ['red', 'blue']) await media('-f', 'lavfi', '-i', `color=${color}:s=64x48`, '-frames:v', '1', `${color}.png`)
  await media('-f', 'lavfi', '-i', 'color=lime:s=64x48:r=30000/1001:d=1', 'result.mp4')
  const track: Track = {
    id: 'ai', name: '', kind: 'aiVideo', start: 4, duration: 15, clips: [], selectedId: 'result.mp4',
    shots: [0, 5, 10].map(start => ({ id: `s${start}`, start, prompt: '', extendFirst: start === 5 })),
    frames: [0, 2, 7, 8, 12].map(at => ({ id: `f${at}`, at, prompt: '', submit: at !== 2,
      assetId: at === 0 || at === 8 ? 'red.png' : 'blue.png' }))
  }
  const open = project([track], { 'red.png': 'image', 'blue.png': 'image', 'result.mp4': 'video' }, 30000, 1001)
  open.project.sequences[0].captions = [{ id: 'title', text: 'M', size: 16, start: 6, duration: 2 }]
  const ref = await renderAnimatic(open, 's', 'ai')
  expect(dirname(ref)).toBe(join(root, 'Cache'))
  const clock = await media('-i', ref, '-map', '0:v', '-f', 'framecrc', '-')
  expect(clock.toString()).toContain('1001/30000')
  const colors = async (path: string) => (await pixels(path)).map(pixel => {
    const [r, g, b] = pixel()
    return r > 200 ? 'R' : b > 200 ? 'B' : g > 200 ? 'G' : '-'
  }).join('')
  expect(await colors(ref)).toBe('RRRRRBBBRR--BBB')
  const result = join(root, 'selected.mp4')
  await renderSequence(open, 's', result)
  expect(await colors(result)).toBe('----' + 'G'.repeat(15))
  const preview = await renderPreview(open, 's', 6)
  expect(await colors(preview)).toBe('G')
  // A white title adds red over the green result, but never over the blue provider reference.
  const title = async (path: string, frame: number) => {
    const pixel = (await pixels(path))[frame]
    for (let y = 28; y < 48; y++) for (let x = 16; x < 48; x++) if (pixel(x, y)[0] > 150) return true
    return false
  }
  expect(await title(ref, 6)).toBe(false)
  expect(await title(result, 6)).toBe(true)
  expect(await title(preview, 0)).toBe(true)
  track.preview = true
  const localPreview = join(root, 'preview.mp4')
  await renderSequence(open, 's', localPreview)
  expect(await colors(localPreview)).toBe('----RRBBBBBBRR--BBB')
  for (const at of [6, 9, 14, 18]) {
    expect(await colors(await renderPreview(open, 's', at))).toBe('----RRBBBBBBRR--BBB'[at])
  }
  expect(track.frames?.[1].submit).toBe(false)
})

local('监视器只合成当前帧，时间、透明叠图、旋转、偏移与淡变沿成片时钟，预览路径按版本复用', async () => {
  await media('-f', 'lavfi', '-i', "color=red:s=64x48:r=15000/1001:d=1,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,5)',setpts=PTS+2/TB",
    '-c:v', 'ffv1', 'movie.mkv')
  await media('-f', 'lavfi', '-i', 'color=lime@0.5:s=16x8,format=rgba', '-frames:v', '1', 'overlay.png')
  const missing = { id: 'missing', assetId: 'absent', start: 0, duration: 10, offset: 0 }
  const open = project([
    { id: 'hidden', name: '', kind: 'video', start: 0, duration: 20, hidden: true, clips: [{ ...missing, duration: 20 }] },
    { id: 'a', name: '', kind: 'audio', start: 0, duration: 20, clips: [{ ...missing, duration: 20 }] },
    { id: 'top', name: '', kind: 'image', start: 10, duration: 8, clips: [{ id: 'i', assetId: 'overlay.png',
      start: 10, duration: 8, offset: 0, scale: 0.5, rotation: 90, x: -6, y: 4, opacity: 0.5, fadeIn: 2, fadeOut: 4 }] },
    { id: 'v', name: '', kind: 'video', start: 0, duration: 20, clips: [missing,
      { id: 'v', assetId: 'movie.mkv', start: 10, duration: 10, offset: 8 }] }
  ], { 'movie.mkv': 'video', 'overlay.png': 'image' }, 30000, 1001)
  const preview = (frame: number) => renderPreview(open, 's', frame)
  const [file, same] = await Promise.all([preview(12), preview(12)])
  expect(dirname(file)).toBe(join(root, 'Cache', 'Monitor'))
  expect(file).toMatch(/\.png$/)
  expect(same).toBe(file)
  expect(await preview(12)).toBe(file)
  const full = await pixels(file)
  expect(full).toHaveLength(1)
  const [red, green, blue] = full[0](26, 16)
  expect(red).toBeLessThan(5)
  expect(Math.abs(green - 64)).toBeLessThan(4)
  expect(Math.abs(blue - 191)).toBeLessThan(5)
  expect(full[0](12, 28)[2]).toBeGreaterThan(245)
  const [before] = await pixels(await preview(11))
  expect(before(26, 16)[0]).toBeGreaterThan(215)
  expect(Math.abs(before(26, 16)[1] - 32)).toBeLessThan(4)
  const [after] = await pixels(await preview(16))
  expect(Math.abs(after(26, 16)[1] - 32)).toBeLessThan(4)
  open.project.revision++
  expect(await preview(12)).not.toBe(file)
  await expect(preview(20)).rejects.toThrow('预览帧')
  await expect(preview(0.5)).rejects.toThrow('预览帧')
  expect((await readdir(dirname(file))).every(name => name.endsWith('.png'))).toBe(true)
})

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('监视器按原帧率播放带效果、字幕和混音的 BT.709 代理，按工程与源文件复用', async () => {
  await media('-f', 'lavfi', '-i', 'color=red:s=64x48', '-frames:v', '1', 'still.png')
  const tone = (hz: number) => media('-y', '-f', 'lavfi', '-i', `sine=f=${hz}:r=48000:d=0.4`, 'voice.wav')
  await tone(440)
  const cut = { start: 0, duration: 10, offset: 0 }
  const open = project([
    { id: 'v', name: '', kind: 'image', ...cut, clips: [{ ...cut, id: 'v', assetId: 'still.png', effects: [{ kind: 'grayscale', value: 1 }] }] },
    { id: 'a', name: '', kind: 'audio', ...cut, clips: [{ ...cut, id: 'a', assetId: 'voice.wav', pan: -1 }] }
  ], { 'still.png': 'image', 'voice.wav': 'audio' }, 30000, 1001)
  const sequence = open.project.sequences[0]
  sequence.captions = [{ id: 'title', start: 1, duration: 1, text: 'M', size: 16 }]
  const play = () => renderPlayback(open, 's')
  const [first, same] = await Promise.all([play(), play()])
  expect(first.hasAudio).toBe(true)
  expect(dirname(first.file)).toBe(join(root, 'Cache', 'Monitor'))
  expect(first.file).toMatch(/\.mp4$/)
  expect(same).toEqual(first)
  expect(await play()).toEqual(first)

  const streams = async (file: string) => JSON.parse((await exec(ffprobe, ['-v', 'error', '-protocol_whitelist', 'file,pipe',
    '-format_whitelist', 'mov,matroska,avi', '-i', `file:${file}`, '-show_streams', '-of', 'json'])).stdout).streams
  expect(await streams(first.file)).toMatchObject([
    { codec_name: 'h264', pix_fmt: 'yuv420p', width: 64, height: 48, color_primaries: 'bt709', color_transfer: 'bt709',
      color_space: 'bt709', avg_frame_rate: '30000/1001', nb_frames: '10' },
    { codec_name: 'aac', channels: 2, sample_rate: '48000' }
  ])
  // The native decoder consumes sRGB RGBA. The first frame is gray; the white title appears only on frame one.
  const rgba = await media('-i', first.file, '-map', '0:v:0', '-an', '-vf',
    'colorspace=all=bt709:trc=iec61966-2-1:format=yuv444p,format=rgba,showinfo', '-f', 'rawvideo', '-')
  const stride = 64 * 48 * 4
  expect(rgba).toHaveLength(10 * stride)
  expect(Math.abs(rgba[0] - rgba[1])).toBeLessThan(5)
  const title = (n: number) => rgba.subarray(n * stride, (n + 1) * stride).some((v, i) => i % 4 === 0 && v > 180)
  expect([0, 1, 2].map(title)).toEqual([false, true, false])
  const pcm = await media('-i', first.file, '-map', '0:a', '-f', 's16le', '-')
  expect(pcm.some((_, i) => i % 4 === 0 && Math.abs(pcm.readInt16LE(i)) > 1000)).toBe(true)
  expect(pcm.every((_, i) => i % 4 !== 2 || Math.abs(pcm.readInt16LE(i)) < 20)).toBe(true)

  await tone(880)
  const updated = await play()
  expect(updated.file).not.toBe(first.file)
  open.project.revision++
  const current = await play()
  expect(current.file).not.toBe(updated.file)
  await rm(current.file)
  expect((await play()).file).not.toBe(current.file)
  sequence.tracks[1].muted = true
  Object.assign(sequence, { width: 1080, height: 1920 })
  const silent = await play()
  expect(silent.hasAudio).toBe(false)
  expect(await streams(silent.file)).toMatchObject([{ width: 540, height: 960, avg_frame_rate: '30000/1001' }])
})

local('成片按片段调声像和高低频增益，降噪保留末尾脉冲的样本位置', async () => {
  const tone = (hz: number) => `sine=f=${hz}:r=48000:d=0.5,pan=stereo|c0=c0|c1=c0`
  await media('-f', 'lavfi', '-i', tone(25), '-f', 'lavfi', '-i', tone(9000),
    '-f', 'lavfi', '-i', 'aevalsrc=eq(n\\,23500)*0.7+(random(0)-0.5)*0.005:s=48000:d=0.5',
    '-map', '0:a', 'low.wav', '-map', '1:a', 'high.wav', '-map', '2:a', 'noise.wav')
  const clips: Clip[] = [
    { id: 'l', assetId: 'low.wav', start: 0, duration: 5, offset: 0, pan: -1, bass: 6, volume: 0.5, fadeIn: 1 },
    { id: 'r', assetId: 'high.wav', start: 5, duration: 5, offset: 0, pan: 1, treble: -6, fadeOut: 1,
      animation: { volume: [{ at: 0, value: 0.5, ease: 'hold' }, { at: 4, value: 1 }] } },
    { id: 'n', assetId: 'noise.wav', start: 10, duration: 5, offset: 0, denoise: true }
  ]
  const open = project([{ id: 'a', name: '', kind: 'audio', start: 0, duration: 15, clips }],
    { 'low.wav': 'audio', 'high.wav': 'audio', 'noise.wav': 'audio' })
  const file = join(root, 'mix.mp4')
  await renderSequence(open, 's', file)
  const pcm = await media('-i', file, '-map', '0:a', '-f', 'f32le', '-')
  const samples = (start: number, channel: number) => Array.from({ length: 4800 },
    (_, i) => Math.abs(pcm.readFloatLE((start + i) * 8 + channel * 4)))
  expect(Math.max(...samples(9600, 0))).toBeCloseTo(0.125, 2)
  expect(Math.max(...samples(9600, 1))).toBeLessThan(0.001)
  expect(Math.max(...samples(33600, 0))).toBeLessThan(0.001)
  expect(Math.max(...samples(33600, 1))).toBeCloseTo(0.03125, 2)
  const noise = samples(57600, 0)
  expect(Math.sqrt(noise.reduce((sum, x) => sum + x * x, 0) / noise.length)).toBeLessThan(0.0008)
  const tail = samples(67200, 0)
  expect(tail.indexOf(Math.max(...tail)) + 67200).toBe(48000 + 23500)
})

local('裁切后沿源帧控制位置、透明度和双声道音量，精确预览与成片共用有理帧时钟', async () => {
  await media('-f', 'lavfi', '-i', 'color=white@0.8:s=64x48,format=rgba', '-frames:v', '1', 'tile.png')
  await media('-f', 'lavfi', '-i', 'sine=f=1000:r=48000:d=1,pan=stereo|c0=c0|c1=0.5*c0', 'tone.wav')
  const cut = { start: 3, duration: 10, offset: 4 }
  const open = project([
    { id: 'i', name: '', kind: 'image', ...cut, clips: [{ id: 'i', assetId: 'tile.png', ...cut,
      scale: 0.25, opacity: 0, fadeOut: 2, animation: {
        x: [{ at: 10, value: 12 }, { at: 2, value: -20, ease: 'linear' }],
        y: [{ at: 5, value: -9, ease: 'hold' }, { at: 8, value: 8 }],
        opacity: [{ at: 4, value: 0.25, ease: 'smooth' }, { at: 12, value: 1 }]
      } }] },
    { id: 'a', name: '', kind: 'audio', ...cut, clips: [{ id: 'a', assetId: 'tone.wav', ...cut, volume: 0,
      animation: { volume: [{ at: 3, value: 0, ease: 'hold' }, { at: 6, value: 1, ease: 'hold' },
        { at: 8, value: 1 }, { at: 12, value: 0 }] } }] }
  ], { 'tile.png': 'image', 'tone.wav': 'audio' }, 30000, 1001)
  const file = join(root, 'animation.mp4')
  await renderSequence(open, 's', file)
  const frames = await pixels(file)
  expect(frames).toHaveLength(13)
  for (const [frame, x, y, expected] of [[3, 20, 15, 51], [5, 28, 15, 75], [7, 36, 32, 128], [12, 44, 32, 102]]) {
    const [preview] = await pixels(await renderPreview(open, 's', frame))
    for (const pixel of [preview, frames[frame]]) {
      expect(Math.abs(pixel(x, y)[0] - expected)).toBeLessThan(6)
      expect(pixel(x - 10, y)[0]).toBeLessThan(10)
      expect(pixel(x, y + 8)[0]).toBeLessThan(10)
    }
  }
  const pcm = await media('-i', file, '-map', '0:a', '-f', 'f32le', '-')
  for (const [frame, gain] of [[4, 0], [6, 1], [9, 0.5], [12, 0]]) {
    const at = Math.round(frame * 48000 * 1001 / 30000)
    for (const channel of [0, 1]) {
      let peak = 0
      for (let i = at; i < at + 96; i++) peak = Math.max(peak, Math.abs(pcm.readFloatLE(i * 8 + channel * 4)))
      expect(Math.abs(peak - gain * (channel ? 0.0625 : 0.125))).toBeLessThan(0.008)
    }
  }
})

local('效果按片段的顺序逐项执行，旁路保留原色和清晰边界', async () => {
  await media('-f', 'lavfi', '-i', 'color=red:s=64x48,drawbox=x=32:y=0:w=32:h=48:c=black:t=fill', '-frames:v', '1', 'edge.png')
  const stacks: Clip['effects'][] = [
    [{ kind: 'brightness', value: 0.25 }, { kind: 'contrast', value: 0 }, { kind: 'grayscale', value: 1 }],
    [{ kind: 'contrast', value: 0 }, { kind: 'brightness', value: 0.25 }, { kind: 'grayscale', value: 1 }],
    [{ kind: 'grayscale', value: 1 }, { kind: 'blur', value: 3 }],
    [{ kind: 'saturation', value: 0 }, { kind: 'blur', value: 3, enabled: false }],
    [{ kind: 'grayscale', value: 1, enabled: false }]
  ]
  const clips = stacks.map((effects, start) => ({ id: String(start), assetId: 'edge.png', start, offset: 0, duration: 1, effects }))
  const open = project([{ id: 'i', name: '', kind: 'image', start: 0, duration: clips.length, clips }], { 'edge.png': 'image' })
  const file = join(root, 'effects.mp4')
  await renderSequence(open, 's', file)
  const frames = await pixels(file)
  expect(frames[1](8)[0] - frames[0](8)[0]).toBeGreaterThan(40)
  for (const pixel of [frames[2], frames[3]]) expect(Math.max(...pixel(8)) - Math.min(...pixel(8))).toBeLessThan(6)
  expect(frames[2](33)[0] - frames[3](33)[0]).toBeGreaterThan(10)
  expect(frames[4](8)[0]).toBeGreaterThan(230)
  expect(frames[4](8)[1]).toBeLessThan(15)
  const [preview] = await pixels(await renderPreview(open, 's', 2))
  expect(Math.abs(preview(33)[0] - frames[2](33)[0])).toBeLessThan(8)
})

it('动画与效果只接收数值和内置效果类型', async () => {
  const clip: Clip = { id: 'i', assetId: 'i.png', start: 0, duration: 1, offset: 0 }
  const open = project([{ id: 'i', name: '', kind: 'image', start: 0, duration: 1, clips: [clip] }], { 'i.png': 'image' })
  clip.animation = { x: [{ at: 0, value: '1,negate' as unknown as number }] }
  await expect(renderPreview(open, 's', 0)).rejects.toThrow('数值')
  delete clip.animation
  clip.effects = [{ kind: 'blur', value: '2,negate' as unknown as number }]
  await expect(renderPreview(open, 's', 0)).rejects.toThrow('数值')
  clip.effects = [{ kind: 'negate' as 'blur', value: 1 }]
  await expect(renderPreview(open, 's', 0)).rejects.toThrow('未知的片段效果')
})

it('缺少指定的本机 FFmpeg 时给出错误', async () => {
  vi.stubEnv('PION_CREATION_FFMPEG', join(root, 'absent'))
  const open = project([{ id: 'ai', name: '', kind: 'aiVideo', start: 0, duration: 15, clips: [] }], {})
  await expect(renderAnimatic(open, 's', 'ai')).rejects.toThrow('需要本机 FFmpeg')
  await expect(renderPreview(open, 's', 0)).rejects.toThrow('需要本机 FFmpeg')
  await expect(renderPlayback(open, 's')).rejects.toThrow('需要本机 FFmpeg')
  expect(await readdir(join(root, 'Cache', 'Monitor'))).toEqual([])
})
