import { execFile } from 'node:child_process'
import { mkdtemp, readdir, rename, rm, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { withProxies } from '../../src/main/creation/proxies'
import { type livePlan, renderPreview } from '../../src/main/creation/render'
import { CreationWorkspace } from '../../src/main/creation/workspace'
import type { OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const width = 160, height = 96, fps = 12, sampleRate = 48000
const minute = 60 * fps, cut = 2 * minute, length = 3 * minute, flash = 175 * fps
const seekFrames = [length - 1, minute - 1, minute, cut - fps / 2, cut, flash, flash + 1]

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer', maxBuffer: 2 * 1024 * 1024 })).stdout
}

async function rushes(root: string) {
  const paths = ['同期声.mov', '叠图.png', '提示音.wav'].map(name => join(root, name))
  const box = 'drawbox=w=iw:h=ih*0.75:t=fill:c='
  const sample = flash * sampleRate / fps
  // Moving test pattern below three colour slates. One white frame interrupts both blue and the left tone.
  await media('-f', 'lavfi', '-i', `testsrc2=s=${width}x${height}:r=${fps}:d=180,${box}red,`
    + `${box}lime:enable='gte(n,${minute})',${box}blue:enable='gte(n,${cut})',${box}white:enable='eq(n,${flash})'`,
    '-f', 'lavfi', '-i', `sine=f=440:r=${sampleRate}:d=180,aeval='val(0)*gte(t,60)*not(between(n,${sample},${sample + sampleRate / fps - 1}))',pan=stereo|c0=c0|c1=0*c0`,
    '-f', 'lavfi', '-i', `color=white:s=${width}x${height}`,
    '-f', 'lavfi', '-i', `sine=f=660:r=${sampleRate}:d=2,pan=stereo|c0=0*c0|c1=c0`,
    '-map', '0:v', '-map', '1:a', '-c:v', 'libx264', '-g', '60', '-sc_threshold', '0', '-c:a', 'pcm_s16le', paths[0],
    '-map', '2:v', '-frames:v', '1', paths[1], '-map', '3:a', paths[2])
  return paths
}

// Keep the full frame clock but only return a small spatial grid and 200 stereo samples per frame to Node.
const stride = 8 * 6 * 3
const pixels = (file: string) => media('-i', file, '-map', '0:v', '-vf', 'scale=8:6:flags=neighbor', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
function checkPicture(rgb: Buffer, frame: number, offset = 0) {
  const color = frame === flash ? [255, 255, 255] : frame < minute ? [0, 255, 0] : frame < cut ? [255, 0, 0] : [0, 0, 255]
  const error = color.some((value, ch) => Math.abs(rgb[offset + ch] - value) > 35)
  if (error) throw new Error(`第 ${frame} 帧色标偏差：${[...rgb.subarray(offset, offset + 3)]}`)
  if (Math.abs(frame - cut) <= fps) {
    const green = rgb[offset + (3 * 8 + 4) * 3 + 1]
    expect(Math.abs(green - 255 * (1 - Math.abs(frame - cut) / fps)), `第 ${frame} 帧叠图`).toBeLessThan(35)
  }
}

async function checkMovie(file: string) {
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-show_streams', '-of', 'json', file])
  expect(JSON.parse(stdout).streams).toMatchObject([
    { codec_name: 'h264', width, height, avg_frame_rate: `${fps}/1`, nb_frames: String(length) },
    { codec_name: 'aac', channels: 2, sample_rate: String(sampleRate), duration_ts: 180 * sampleRate }
  ])
  const rgb = await pixels(file)
  const pcm = await media('-i', file, '-map', '0:a', '-ar', String(200 * fps), '-f', 's16le', '-')
  checkSamples(rgb, pcm)
}

function checkSamples(rgb: Buffer, pcm: Buffer) {
  expect(rgb).toHaveLength(length * stride)
  expect(pcm.length).toBeGreaterThanOrEqual(length * 200 * 4)
  for (let frame = 0; frame < length; frame++) {
    checkPicture(rgb, frame, frame * stride)
    // Sample the middle half of each frame, away from AAC ringing at the cuts.
    for (const channel of [0, 1]) {
      let peak = 0
      for (let i = 50; i < 150; i++) peak = Math.max(peak, Math.abs(pcm.readInt16LE((frame * 200 + i) * 4 + channel * 2)))
      const audible = channel ? frame >= cut - fps && frame < cut + fps : frame < minute || (frame >= cut && frame !== flash)
      if (audible ? peak < 2000 : peak > 500) throw new Error(`第 ${frame} 帧声道 ${channel} 峰值偏差：${peak}`)
    }
  }
}

// Run the monitor's two graphs without a display or audio device. Sample after composition,
// so the measurements include the full cut but Node never buffers three minutes of RGBA.
async function checkLive({ video, audio }: ReturnType<typeof livePlan>) {
  async function pipe({ sources, graph }: typeof video, tail: string, ...output: string[]) {
    const start = performance.now()
    const { stdout, stderr } = await exec(ffmpeg, ['-nostdin', '-hide_banner', '-nostats', '-benchmark', '-filter_complex_threads', '1',
      ...sources.flatMap(file => ['-threads', '1', '-protocol_whitelist', 'file', '-i', `file:${file}`]),
      '-filter_complex', `${graph},${tail}[out]`, '-map', '[out]', ...output, '-'], { encoding: 'buffer', maxBuffer: 2 * 1024 * 1024 })
    const peak = /maxrss=(\d+)Ki?B/i.exec(stderr.toString())
    return { stdout, stats: { ms: Math.round(performance.now() - start), peakKiB: peak && Number(peak[1]) } }
  }
  const picture = (first: number) => pipe(video, `trim=start_frame=${first},scale=8:6:flags=neighbor,format=rgb24`,
    '-fps_mode', 'passthrough', '-threads:v', '1', '-f', 'rawvideo')
  const [frames, mix] = await Promise.all([picture(0), pipe(audio!, `aresample=${200 * fps}`, '-f', 's16le')])
  checkSamples(frames.stdout, mix.stdout)
  const last = await picture(length - 1)
  expect(last.stdout).toHaveLength(stride)
  expect(last.stdout).toEqual(frames.stdout.subarray(-stride))
  return { video: frames.stats, audio: mix.stats, lastFrame: last.stats }
}

async function bytes(dir: string) {
  let total = 0
  for (const file of await readdir(dir, { recursive: true, withFileTypes: true })) {
    if (file.isFile()) total += (await stat(join(file.parentPath, file.name))).size
  }
  return total
}

it.runIf(process.env.PION_CREATION_LONG_EDIT === '1')('三分钟四轨：原件与离线代理定位、剪点和同步，移源重连后导出', { timeout: 120_000 }, async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-long-edit-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const rssStart = process.memoryUsage.rss()
  const workspace = new CreationWorkspace(join(root, 'profile'), join(root, 'sdk'))
  const sequenceId = 'long'
  let target: { projectId: string; revision: number } | undefined
  const run = (op: string, args: Record<string, unknown> = {}) => workspace.run({ op, args: { ...target, ...args } }, () => {})
  async function edit(op: string, args: Record<string, unknown>) {
    const open = await run(op, args) as OpenProject
    target = { projectId: open.project.id, revision: open.project.revision }
    return open
  }
  const { entry } = await edit('create', { directory: root, name: '长片' })
  const dir = dirname(entry.file)
  const paths = await rushes(root)
  const [video, tile, tone] = (await edit('assets.import', { paths })).project.assets
  await Promise.all(paths.map(path => rm(path)))
  expect(video).toMatchObject({ kind: 'video', duration: 180, width, height, fps, audioStreams: 1 })
  const cue = { start: cut - fps, duration: 2 * fps, offset: 0 }
  await edit('sequences.save', { sequence: { id: sequenceId, width, height, fps, fpsDen: 1, sampleRate, tracks: [
    { id: 'image', kind: 'image', clips: [{ id: 'tile', assetId: tile.id, ...cue, scale: 0.5,
      animation: { opacity: [{ at: 0, value: 0 }, { at: fps, value: 1 }, { at: 2 * fps, value: 0 }] } }] },
    { id: 'v', kind: 'video', clips: [{ id: 'av', assetId: video.id, start: 0, offset: 0, duration: length }] },
    { id: 'music', kind: 'audio', clips: [{ id: 'tone', assetId: tone.id, ...cue }] }
  ] } })
  const split = await edit('timeline.edit', { sequenceId, edits: [cut, minute].map(at => ({
    op: 'clip.split', args: { trackId: 'v', id: 'av', at }
  })) })
  const secondId = split.project.sequences[0].tracks[1].clips[1].id
  const open = await edit('timeline.edit', { sequenceId, edits: [
    { op: 'clip.move', args: { trackId: 'v', id: secondId, start: 0 } },
    { op: 'clip.move', args: { trackId: 'v', id: 'av', start: minute } }
  ] })
  const tracks = open.project.sequences[0].tracks
  expect(tracks.map(t => t.kind)).toEqual(['image', 'video', 'audio', 'audio'])
  for (const track of tracks.slice(1, 3)) expect(track.clips.map(c => c.offset)).toEqual([minute, 0, cut])

  async function monitor(source: OpenProject, useProxies: boolean) {
    const { stdout } = await exec(ffprobe, ['-v', 'error', '-select_streams', 'v', '-skip_frame', 'nokey', '-show_entries',
      'frame=pts_time', '-of', 'json', join(dir, source.project.assets[0].path)])
    expect(JSON.parse(stdout).frames).toContainEqual(expect.objectContaining({ pts_time: '120.000000' }))
    const seekMs: number[] = []
    for (const frame of seekFrames) {
      const start = performance.now()
      const still = await renderPreview(source, sequenceId, frame)
      seekMs.push(Math.round(performance.now() - start))
      const rgb = await pixels(still)
      expect(rgb).toHaveLength(stride)
      checkPicture(rgb, frame)
    }
    const args = { sequenceId, useProxies }
    const { playback: direct } = await run('playback.live', args) as { playback: { live: ReturnType<typeof livePlan> } }
    const live = await checkLive(direct.live)
    const start = performance.now()
    const { playback } = await run('playback', args) as { playback: { file: string; hasAudio: boolean } }
    const playbackMs = Math.round(performance.now() - start)
    expect(playback.hasAudio).toBe(true)
    await checkMovie(playback.file)
    return { seekMs, live, playbackMs }
  }
  const original = await monitor(open, false)
  const { proxies } = await run('proxies.build', { ids: [video.id] }) as { proxies: { bytes: number } }
  expect(proxies.bytes).toBeGreaterThan(0)
  expect(await bytes(join(dir, 'Cache', 'Proxies'))).toBe(proxies.bytes)
  const moved = join(root, '移走的原件.mov')
  await rename(join(dir, video.path), moved)
  expect(await run('proxies.list')).toMatchObject({ proxies: { items: expect.arrayContaining([
    { id: video.id, ready: true, offline: true, bytes: proxies.bytes }
  ]) } })
  const proxy = await monitor(await withProxies(open), true)
  await expect(run('render', { sequenceId, file: join(root, 'offline.mp4') })).rejects.toThrow('FFmpeg')
  const relinked = await edit('proxies.relink', { links: [{ id: video.id, path: moved }] })
  expect(relinked.project.assets[0].id).toBe(video.id)
  expect(relinked.project.assets[0].path).not.toBe(video.path)
  expect(relinked.project.sequences).toEqual(open.project.sequences)
  await rm(moved)
  const file = join(root, '成片.mp4')
  const start = performance.now()
  await run('render', { sequenceId, file })
  const exportMs = Math.round(performance.now() - start)
  await checkMovie(file)
  console.log('creation-long-edit', JSON.stringify({ fps, frames: length, seekFrames, original, proxy, exportMs,
    exportBytes: (await stat(file)).size, proxyBytes: proxies.bytes, cacheBytes: await bytes(join(dir, 'Cache')),
    vitestProcessRssBytes: { start: rssStart, end: process.memoryUsage.rss(), lifetimePeak: process.resourceUsage().maxRSS * 1024 } }))
})
