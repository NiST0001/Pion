import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readdir, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { CreationWorkspace } from '../../src/main/creation/workspace'
import type { CreationCommand, OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const width = 64, height = 32, fps = 30000, fpsDen = 1001, sampleRate = 48000
const sample = (frame: number) => Math.round(frame * sampleRate * fpsDen / fps)

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
}
const rgb = (file: string) => media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
function pixel(bytes: Buffer, frame: number, x: number) {
  const at = ((frame * height + height / 2) * width + x) * 3
  return [...bytes.subarray(at, at + 3)]
}

async function rushes(root: string) {
  const paths = ['同期声.mkv', '空镜.mkv', '透明贴片.png', '独立声.wav'].map(name => join(root, name))
  const video = `s=${width}x${height}:r=${fps}/${fpsDen}:d=1.001`
  // The blue cut and left tone share source frame 11. The PNG's two halves are 50% and 0% white.
  await media('-f', 'lavfi', '-i', `color=red:${video},drawbox=w=iw:h=ih:t=fill:c=blue:enable='gte(n,11)'`,
    '-f', 'lavfi', '-i', `sine=f=440:r=48000:d=1.001,aeval='val(0)*gte(n,${sample(11)})',pan=stereo|c0=c0|c1=0*c0`,
    '-f', 'lavfi', '-i', `color=lime:${video}`,
    '-f', 'lavfi', '-i', 'color=white@0.5:s=32x32,format=rgba,pad=64:32:0:0:color=black@0',
    '-f', 'lavfi', '-i', 'sine=f=880:r=48000:d=1,pan=stereo|c0=0*c0|c1=c0',
    '-map', '0:v', '-map', '1:a', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', paths[0],
    '-map', '2:v', '-c:v', 'ffv1', paths[1], '-map', '3:v', '-frames:v', '1', paths[2], '-map', '4:a', paths[3])
  return paths
}

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('30000/1001 多轨：从原声裁头、成组复制后重开撤销，监视器、取帧和导出音画同帧', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-local-edit-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const start = () => new CreationWorkspace(join(root, 'profile'), join(root, 'sdk'))
  let workspace = start(), target: { projectId: string; revision: number } | undefined
  const run = (op: string, args: CreationCommand['args'] = {}) => workspace.run({ op, args: { ...target, ...args } }, () => {})
  async function edit(op: string, args?: CreationCommand['args']) {
    const { project } = await run(op, args) as OpenProject
    target = { projectId: project.id, revision: project.revision }
    return project
  }
  const sequenceId = 'cut'
  await edit('create', { directory: root, name: '本机剪辑' })
  const paths = await rushes(root)
  const [sync, silent, png, score] = (await edit('assets.import', { paths })).assets
  await Promise.all(paths.map(path => rm(path)))
  expect(sync).toMatchObject({ kind: 'video', fps: fps / fpsDen, audioStreams: 1 })
  expect(silent).toMatchObject({ kind: 'video', audioStreams: 0 })
  const before = await edit('sequences.save', { sequence: {
    id: sequenceId, name: '短片', width, height, fps, fpsDen, sampleRate, tracks: [
      { id: 'overlay', kind: 'image', clips: [{ id: 'badge', assetId: png.id, start: 7, duration: 12, offset: 0,
        animation: { opacity: [{ at: 0, value: 0 }, { at: 8, value: 1 }] } }] },
      { id: 'picture', kind: 'video', clips: [{ id: 'av', assetId: sync.id, start: 0, duration: 20, offset: 0 },
        { id: 'gap', assetId: silent.id, start: 20, duration: 8, offset: 0 }] },
      { id: 'music', kind: 'audio', clips: [{ id: 'bed', assetId: score.id, start: 9, duration: 16, offset: 0 }] },
      { id: 'marks', kind: 'aiVideo', start: 30, duration: 14, hidden: true }
    ]
  } })
  const sound = before.sequences[0].tracks[2]
  const id = sound.clips[0].id
  const cut = await edit('timeline.edit', { sequenceId, edits: [
    { op: 'clip.trim', args: { trackId: sound.id, id, start: 4 } },
    { op: 'clips.copy', args: { ids: ['av', id, 'badge', 'bed'], delta: 24 } }
  ] })
  expect(cut.revision).toBe(before.revision + 1)
  const [top, video, audio, music] = cut.sequences[0].tracks
  expect(cut.sequences[0].tracks.map(t => t.kind)).toEqual(['image', 'video', 'audio', 'audio', 'aiVideo'])
  expect(top.clips.map(c => c.start)).toEqual([7, 31])
  expect(music.clips.map(c => c.start)).toEqual([9, 33])
  expect(video.clips[1].link).toBeUndefined()
  expect(video.clips[0].link).not.toBe(video.clips[2].link)
  expect(audio.clips).toHaveLength(2)
  for (const [i, start] of [4, 28].entries()) {
    const picture = video.clips[i * 2]
    const range = { start, duration: 16, offset: 4, assetId: sync.id }
    expect(picture).toMatchObject({ ...range, link: expect.any(String) })
    expect(audio.clips[i]).toMatchObject({ ...range, link: picture.link, stream: 0 })
  }
  const position = { sequenceId, trackId: 'picture', frame: 17, zoom: 2 }
  expect(await edit('save', { position })).toEqual(cut)
  workspace = start()
  expect(await run('open')).toMatchObject({ project: cut,
    videoPosition: { projectId: cut.id, last: sequenceId, sequences: { cut: { trackId: 'picture', frame: 17, zoom: 2 } } } })
  expect((await edit('undo')).sequences).toEqual(before.sequences)
  const restored = await edit('redo')
  expect(restored.sequences).toEqual(cut.sequences)

  const owner = { projectId: restored.id, revision: restored.revision, sequenceId }
  const direct = await run('playback.live', { sequenceId })
  expect(direct).toMatchObject({ playback: { ...owner, useProxies: false, hasAudio: true,
    live: { width, height, video: { graph: expect.stringContaining('overlay=') }, audio: { graph: expect.stringContaining('amix=') } } } })
  expect(direct).not.toHaveProperty('playback.file')
  const files = join(root, '本机剪辑', 'assets')
  const stored = await readdir(files)
  for (const trackId of ['overlay', 'missing']) {
    await expect(run('frames.capture', { sequenceId, frame: 7, trackId })).rejects.toThrow('AI 视频轨道')
  }
  expect(await readdir(files)).toEqual(stored)
  const file = join(root, '成片.mp4')
  await edit('render', { sequenceId, file })
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-show_streams', '-of', 'json', file])
  expect(JSON.parse(stdout).streams).toMatchObject([
    { codec_type: 'video', width, height, avg_frame_rate: '30000/1001', nb_frames: '49' },
    { codec_type: 'audio', sample_rate: '48000', channels: 2 }
  ])
  const movie = await rgb(file)
  const pcm = await media('-i', file, '-map', '0:a', '-f', 's16le', '-')
  expect(movie.length).toBe(49 * width * height * 3)
  // Sample the centre of each frame to avoid AAC ringing on either side of a cut.
  const frames = Array.from({ length: 49 }, (_, i) => i)
  const active = (ch: number) => frames.filter(n => {
    const mid = sample(n + 0.5)
    for (let i = mid - 300; i < mid + 300; i++) if (Math.abs(pcm.readInt16LE(i * 4 + ch * 2)) > 2000) return true
    return false
  })
  expect(active(0)).toEqual(frames.filter(n => (n >= 11 && n < 20) || (n >= 35 && n < 44)))
  expect(active(1)).toEqual(frames.filter(n => (n >= 9 && n < 25) || (n >= 33 && n < 49)))
  const colors = frames.map(n => 'RGB'[pixel(movie, n, 48).findIndex(v => v > 220)] ?? '-').join('')
  expect(colors).toBe('----' + 'R'.repeat(7) + 'B'.repeat(9) + 'G'.repeat(8) + 'R'.repeat(7) + 'B'.repeat(9) + '-----')

  async function compare(frame: number, green: number) {
    const { preview } = await run('preview', { sequenceId, frame }) as { preview: { file: string } }
    expect(preview).toMatchObject({ projectId: restored.id, revision: restored.revision, sequenceId, frame })
    const still = await rgb(preview.file)
    expect(Math.abs(pixel(still, 0, 16)[1] - green)).toBeLessThan(4)
    for (const x of [16, 48]) {
      const exported = pixel(movie, frame, x)
      pixel(still, 0, x).forEach((value, i) => expect(Math.abs(value - exported[i]), `帧 ${frame}，列 ${x}`).toBeLessThan(10))
    }
    return { still, cache: preview.file }
  }
  for (const [frame, green] of [[7, 0], [11, 64], [15, 127], [19, 0]]) await compare(frame, green)
  const { still, cache } = await compare(35, 64)
  const { project, entry } = await run('frames.capture', { sequenceId, frame: 35, trackId: 'marks' }) as OpenProject
  const captured = project.assets.at(-1)!
  expect(captured).toMatchObject({ kind: 'image', width, height })
  expect(project.sequences[0].tracks.at(-1)?.frames).toMatchObject([{ at: 5, assetId: captured.id }])
  expect(project.jobs).toEqual([])
  await rm(cache)
  workspace = start()
  expect(await edit('open')).toEqual(project)
  expect((await rgb(join(dirname(entry.file), captured.path))).equals(still)).toBe(true)
})
