import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../src/host/native/business/creation'
import { createNativeBusinessService } from '../../src/host/native/business/registry'
import * as dreamina from '../../src/main/creation/dreamina'
import type { CreationCommand, GenerationJob, OpenProject, Track } from '../../src/shared/creation'
import { makeStaticPng } from '../fixtures/static-png'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const format = { width: 64, height: 36, fps: 24, fpsDen: 1, sampleRate: 48000 }
const cmd = (op: string, args: CreationCommand['args']) => ({ op, args })

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-交付-'))
  const file = (name: string) => join(root, name)
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  // Only the adapter is simulated. Video and audio still require a status receipt and a local original.
  const calls: string[][] = []
  const submissions: Pick<GenerationJob, 'input' | 'references'>[] = []
  const expected: string[][] = []
  vi.spyOn(dreamina, 'runDreamina').mockImplementation(async (view, job, action) => {
    calls.push([action, job.status, job.id]) // Generation updates this job in place after each receipt.
    if (job.input.mode === 'sfx') return { status: 'draft', error: '当前即梦 CLI 未提供 sfx 创作能力' }
    if (action === 'status') return { status: 'submitted', remote: { ...job.remote, resourceId: `local-${job.id}` } }
    if (job.status === 'draft') return { status: 'quoted', quote: '10 积分', remote: { ...job.remote, ceiling: '10', draftVersion: '1' } }
    submissions.push(structuredClone({ input: job.input, references: job.references && view.project.assets }))
    return { status: 'submitted', remote: job.remote }
  })
  const domain = createCreationDomain({ userData: file('profile'), agentDir: file('sdk'), changed() {},
    people: async () => [], actor() { throw new Error('仅窗口操作') } })
  const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
  onTestFinished(async () => {
    await service.shutdown()
    vi.unstubAllEnvs()
    await rm(root, { recursive: true, force: true })
    expect(calls).toEqual(expected)
  })
  let intentRevision = 0, target = {}
  async function send<T = OpenProject>(operation: string, args: CreationCommand['args'] = {}) {
    const { payload } = await service.request(JSON.stringify({ domain: 'creation', target: null, operation,
      intentRevision: ++intentRevision, args: { ...target, ...args } }))
    const result = payload as T & { error?: string; project?: OpenProject['project'] }
    if (result.error) throw new Error(`${operation}: ${result.error}`)
    if (result.project) target = { projectId: result.project.id, revision: result.project.revision }
    return result
  }
  await send('create', { directory: root, name: '短片' })
  await send('sequences.save', { sequence: { ...format, id: 's', name: '交付样例', tracks: [] } })
  const edit = async (...edits: CreationCommand[]) => (await send('timeline.edit', { sequenceId: 's', edits })).project.sequences[0]
  const prepare = (kind: 'video' | 'audio', ...tracks: string[]) => send('generate.prepare', {
    inputs: tracks.map(trackId => ({ provider: 'dreamina', kind, sequenceId: 's', trackId, prompt: '', assetIds: [] }))
  })
  const confirm = async (ids: string[], payable = ids) => {
    expect(calls).toEqual(expected)
    expected.push(...ids.map(id => ['confirm', 'draft', id]), ...payable.map(id => ['confirm', 'quoted', id]),
      ...payable.map(id => ['status', 'submitted', id]))
    const { project: priced } = await send('generate.confirm', { ids })
    expect(priced.jobs.filter(j => j.status === 'quoted').map(j => j.id)).toEqual(payable)
    const { project: submitted } = await send('generate.confirm', { ids: payable })
    expect(submitted.jobs.filter(j => j.status === 'submitted').map(j => j.id)).toEqual(payable)
    const { project: ready } = await send('generate.status', { ids })
    expect(ready.assets).toEqual(priced.assets)
    return ready.jobs
  }
  const render = async (frames: number, sequenceId = 's') => {
    const path = file(`${sequenceId}.mp4`)
    await send('render', { sequenceId, file: path })
    return inspect(path, frames)
  }
  return { file, send, edit, prepare, confirm, render, submissions }
}

async function media(...args: string[]) {
  const { stdout } = await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer', maxBuffer: 4 * 1024 * 1024 })
  return stdout
}

// Separate channels make the two sources independently measurable after the stereo mix.
const left = (seconds: number) => `sine=f=440:r=48000:d=${seconds},pan=stereo|c0=c0|c1=0*c0`
const right = (seconds: number) => `sine=f=880:r=48000:d=${seconds},pan=stereo|c0=0*c0|c1=c0`
const originalSound = `${left(15)},volume=0:enable='not(between(t,6,8))'`
function rushes(file: string, seconds: number, sound = left(seconds)) {
  return media('-f', 'lavfi', '-i', `color=red:s=64x36:r=24:d=${seconds},drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,24)',drawbox=w=iw:h=ih:c=lime:t=fill:enable='gte(n,48)'`,
    '-f', 'lavfi', '-i', sound, '-c:v', 'ffv1', '-c:a', 'pcm_s16le', file)
}

async function inspect(file: string, frames: number, audio = true) {
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-count_frames', '-show_streams', '-show_format', '-of', 'json', file])
  const info = JSON.parse(stdout)
  expect(info.streams).toHaveLength(audio ? 2 : 1)
  expect(info.streams[0]).toMatchObject({ codec_type: 'video', codec_name: 'h264', width: 64, height: 36,
    avg_frame_rate: '24/1', nb_read_frames: String(frames) })
  expect(Number(info.format.duration)).toBeCloseTo(frames / 24, 2)
  if (audio) {
    expect(info.streams[1]).toMatchObject({ codec_type: 'audio', codec_name: 'aac', channels: 2, sample_rate: '48000' })
    expect(Number(info.streams[1].duration)).toBeCloseTo(frames / 24, 2)
  }
  const rgb = await media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
  expect(rgb.length).toBe(frames * 64 * 36 * 3)
  const pixel = (frame: number, x = 8, y = 8) => {
    const at = ((frame * 36 + y) * 64 + x) * 3
    return [...rgb.subarray(at, at + 3)]
  }
  const colors = Array.from({ length: frames }, (_, i) => {
    const [r, g, b] = pixel(i)
    return 'KBGCRMYW'[(r > 128 ? 4 : 0) + (g > 128 ? 2 : 0) + (b > 128 ? 1 : 0)]
  }).join('')
  const pcm = audio && await media('-i', file, '-map', '0:a', '-ar', '8000', '-f', 's16le', '-')
  function peak(seconds: number, channel: number) {
    const start = seconds * 8000
    let value = 0
    if (pcm) for (let i = start; i < start + 800; i++) value = Math.max(value, Math.abs(pcm.readInt16LE(i * 4 + channel * 2)))
    return value / 32768
  }
  return { colors, pixel, peak }
}

function paired(video: Track, audio: Track) {
  expect(video.kind).toBe('video')
  expect(audio.kind).toBe('audio')
  expect(audio.linkedTrackId).toBeUndefined()
  expect(audio.clips).toMatchObject(video.clips.map(({ link, assetId, start, duration, offset }) => {
    expect(link).toBeTruthy()
    return { link, assetId, start, duration, offset, stream: 0 }
  }))
}

local('原声视频自动配对，切分后同步精剪，叠图变换、淡入与独立配乐进入同一成片', async () => {
  const { file, send, edit, render } = await fixture()
  const paths = ['原声.mkv', '配乐.wav', '图层.png'].map(file)
  await rushes(paths[0], 3)
  await media('-f', 'lavfi', '-i', right(1), paths[1])
  await writeFile(paths[2], makeStaticPng(32, 16))
  const [film, score, still] = (await send('assets.import', { paths })).project.assets
  expect(film).toMatchObject({ kind: 'video', duration: 3, audioStreams: 1, fps: 24 })
  const split = await edit(cmd('track.add', { id: 'top', kind: 'image' }), cmd('track.add', { id: 'v', kind: 'video' }),
    cmd('clip.add', { trackId: 'v', id: 'a', assetId: film.id }), cmd('clip.split', { trackId: 'v', id: 'a', at: 48 }),
    cmd('clip.split', { trackId: 'v', id: 'a', at: 24 }))
  paired(split.tracks[1], split.tracks[2])
  const clipId = split.tracks[1].clips[1].id
  const sequence = await edit(cmd('clip.roll', { trackId: 'v', clipId: 'a', delta: 4 }), cmd('clip.slip', { trackId: 'v', clipId, delta: 8 }),
    cmd('clip.slide', { trackId: 'v', clipId, delta: -2 }), cmd('clip.ripple', { trackId: 'v', clipId: 'a', delta: -6 }),
    cmd('clip.add', { trackId: 'top', assetId: still.id, start: 20, duration: 12 }), cmd('track.add', { id: 'music', kind: 'audio' }),
    cmd('clip.add', { trackId: 'music', assetId: score.id, start: 24 }))
  const [top, video, sound, music] = sequence.tracks
  paired(video, sound)
  expect(video.clips.map(c => [c.start, c.duration, c.offset])).toEqual([[0, 20, 0], [20, 20, 36], [40, 26, 46]])
  Object.assign(top.clips[0], { x: 16, y: -4, scale: 0.5, rotation: 90, opacity: 0.5, fadeIn: 4 })
  music.clips[0].volume = 0.5
  await send('sequences.save', { sequence })
  const { pixel, colors, peak } = await render(66)
  expect(colors).toBe('R'.repeat(20) + 'B'.repeat(12) + 'G'.repeat(8) + 'BB' + 'G'.repeat(24))
  expect(pixel(20, 48, 4)[2]).toBeGreaterThan(230)
  expect(pixel(26, 36, 14)[2]).toBeGreaterThan(230)
  expect(Math.abs(pixel(26, 48, 4)[2] - 159)).toBeLessThan(10)
  expect(peak(0.5, 1)).toBeLessThan(0.001)
  expect(peak(1.25, 0)).toBeCloseTo(0.125, 2)
  expect(peak(1.25, 1)).toBeCloseTo(0.0625, 2)
  expect(peak(2.25, 1)).toBeLessThan(0.001)
})

local('离线原件用代理播放，重连后按原素材 ID 导回 OTIO，保存并读回新短片的音画切点', async () => {
  const { file, send, edit, render } = await fixture()
  const original = file('镜头.mkv')
  await rushes(original, 3)
  const { entry, project: { assets: [film] } } = await send('assets.import', { paths: [original] })
  const cut = { assetId: film.id, start: 0, offset: 12, duration: 48 }
  const sequence = await edit(cmd('track.add', { id: 'v', kind: 'video' }), cmd('clip.add', { trackId: 'v', ...cut }))
  const exchange = { sequenceId: sequence.id, file: file('中段.otio') }
  const { project: { revision } } = await send('exchange.export', exchange)
  const owner = { projectId: entry.id, revision }
  expect(await send('proxies.build', { ids: [film.id] })).toMatchObject({ proxies: {
    ...owner, items: [{ id: film.id, ready: true, offline: false }]
  } })
  await rename(join(dirname(entry.file), film.path), file('移出.mkv'))
  expect(await send('proxies.list')).toMatchObject({ proxies: { ...owner, items: [{ id: film.id, ready: true, offline: true }] } })
  const { playback } = await send<{ playback: { file: string } }>('playback', { sequenceId: sequence.id, useProxies: true })
  expect(playback).toMatchObject({ ...owner, sequenceId: sequence.id, hasAudio: true })
  const preview = await inspect(playback.file, 48)
  expect(preview.colors).toBe('R'.repeat(12) + 'B'.repeat(24) + 'G'.repeat(12))
  expect(preview.peak(1, 0)).toBeCloseTo(0.125, 2)
  const linked = await send('proxies.relink', { links: [{ id: film.id, path: original }] })
  expect(linked).toMatchObject({ project: { revision: revision + 1, assets: [{ id: film.id }] },
    proxies: { revision: revision + 1, items: [{ id: film.id, ready: false, offline: false }] } })
  expect(linked.project.assets[0].path).not.toBe(film.path)
  expect(await send('proxies.clear')).toMatchObject({ proxies: { bytes: 0 } })
  const { project: imported } = await send('exchange.import', exchange)
  const [kept, copy] = imported.sequences
  expect(kept).toEqual(sequence)
  expect(copy.id).not.toBe(kept.id)
  expect(copy.tracks).toMatchObject([{ kind: 'video', clips: [cut] }, { kind: 'audio', clips: [{ ...cut, stream: 0 }] }])
  expect((await send('save')).project.revision).toBe(imported.revision)
  expect(JSON.parse(await readFile(entry.file, 'utf8')).sequences).toEqual(imported.sequences)
  const master = await render(48, copy.id)
  expect(master.colors).toBe(preview.colors)
  expect(master.peak(1, 0)).toBeCloseTo(0.125, 2)
})

local('15 秒三镜六帧：改第二镜生成新版，回选首版剪出正中 5 秒，单轨跨工程回看并准备下一轮', async () => {
  const { file, send, edit, prepare, confirm, render, submissions } = await fixture()
  const colors = ['red', 'blue', 'lime', 'cyan', 'magenta', 'yellow']
  const paths = colors.map(color => file(`${color}.png`))
  for (const [i, color] of colors.entries()) await media('-f', 'lavfi', '-i', `color=${color}:s=64x36`, '-frames:v', '1', paths[i])
  await media('-f', 'lavfi', '-i', 'color=white:s=64x36:r=24:d=15', '-c:v', 'ffv1', file('静音.mkv'))
  // Library order is deliberately the reverse of the six reference slots.
  const pictures = (await send('assets.import', { paths: paths.toReversed() })).project.assets.toReversed()
  const trackId = 'story', seconds = [0, 4, 6, 8, 10, 14]
  await edit(cmd('track.add', { id: trackId, kind: 'aiVideo', mode: 'animatic', duration: 360, director: { prompt: '雨夜' } }),
    cmd('shot.set', { trackId, start: 0, prompt: '出门' }), cmd('shot.set', { trackId, start: 96, prompt: '过桥' }),
    cmd('shot.set', { trackId, start: 240, prompt: '收伞' }), ...seconds.map((s, i) =>
      cmd('frame.set', { trackId, at: s * 24, assetId: pictures[i].id, submit: true })))
  const { project, entry } = await prepare('video', trackId)
  expect(project.jobs).toHaveLength(1)
  const [draft] = project.jobs
  expect(draft.references).toMatchObject([{ kind: 'video', duration: 15 }])
  const [reference] = draft.references!
  expect(draft.input.assetIds).toEqual([reference.id])
  const source = join(dirname(entry.file), reference.path)
  const animatic = await inspect(source, 360, false)
  expect(animatic.colors).toBe('R'.repeat(96) + 'B'.repeat(48) + 'G'.repeat(48) + 'C'.repeat(48) + 'M'.repeat(96) + 'Y'.repeat(24))

  const [first] = await confirm([draft.id])
  const path = file('原声.mkv')
  await media('-i', source, '-f', 'lavfi', '-i', originalSound, '-c:v', 'copy', '-c:a', 'pcm_s16le', path)
  const { project: delivered } = await send('generate.attach', { id: draft.id, path })
  const sound = delivered.assets.at(-1)!
  expect(sound).toMatchObject({ jobId: draft.id, kind: 'video', audioStreams: 1 })
  expect(delivered.sequences[0].tracks).toMatchObject([{ selectedId: sound.id, versions: [sound.id] },
    { kind: 'audio', linkedTrackId: trackId, clips: [{ assetId: sound.id }] }])

  // Swapped pictures distinguish the revised storyboard from playback of the first take.
  const revised = [0, 1, 3, 2, 4, 5].map(i => pictures[i])
  const sequence = await edit(cmd('shot.set', { trackId, start: 96, prompt: '跑过桥' }),
    ...[2, 3].map(i => cmd('frame.set', { trackId, at: seconds[i] * 24, assetId: revised[i].id })),
    cmd('track.set', { trackId, mode: 'references' }))
  const { project: both } = await prepare('video', trackId)
  expect(both.jobs).toHaveLength(2)
  const raw = both.jobs[1]
  expect(both.jobs[0]).toEqual(delivered.jobs[0])
  expect(raw.remote?.submitId).not.toBe(draft.remote?.submitId)
  for (const [job, mode, middle] of [[draft, 'animatic', '过桥'], [raw, 'references', '跑过桥']] as const) {
    expect(job).toMatchObject({ status: 'draft', remote: { mode: 'm2v' }, input: { mode, duration: 15, ratio: '16:9', sequenceId: 's', trackId } })
    expect(job.input.prompt.match(/镜头 .+/g)).toEqual(['镜头 1 [0s–4s]：出门', `镜头 2 [4s–10s]：${middle}`, '镜头 3 [10s–15s]：收伞'])
    expect(job.input.prompt.match(/关键帧 .+/g)).toEqual(seconds.map((s, i) =>
      `关键帧 [${s}s]：${mode === 'animatic' ? '参考视频画面' : `参考图 ${i + 1}`}`))
  }
  expect(raw.input.assetIds).toEqual(revised.map(p => p.id))
  expect(raw.references).toMatchObject(revised.map(({ id, path }) => ({ id, path, kind: 'image' })))
  const [, second] = await confirm([raw.id])
  expect(submissions).toEqual(both.jobs.map(({ input, references }) => ({ input, references })))
  const ready = [first, second]
  expect(ready.map(j => j.input)).toEqual([draft.input, raw.input])
  expect(ready).toMatchObject([draft, raw].map(({ id, remote }) => ({ id, status: 'submitted',
    remote: { ...remote, resourceId: `local-${id}` } })))
  await send('generate.attach', { id: raw.id, path: file('静音.mkv') })
  const { project: reopened } = await send('open')
  const silent = reopened.assets.at(-1)!
  expect(silent).toMatchObject({ jobId: raw.id, kind: 'video', audioStreams: 0 })
  const versions = [sound.id, silent.id]
  expect(reopened.sequences[0].tracks).toEqual([{ ...sequence.tracks[0], selectedId: silent.id, versions }])
  const selected = await edit(cmd('version.select', { trackId, assetId: sound.id }))
  expect(selected.tracks).toMatchObject([{ selectedId: sound.id, versions },
    { kind: 'audio', linkedTrackId: trackId, clips: [{ assetId: sound.id, link: trackId, stream: 0 }] }])
  const converted = await edit(cmd('version.convert', { trackId, id: 'cut' }))
  const id = converted.tracks[1].clips[0].id
  const split = await edit(cmd('clip.split', { trackId: 'cut', id, at: 24 }), cmd('clip.slip', { trackId: 'cut', id, delta: 144 }))
  paired(split.tracks[1], split.tracks[2])
  const full = await render(360)
  expect(full.colors).toBe('G'.repeat(24) + animatic.colors.slice(24))
  expect(full.peak(0.5, 0)).toBeCloseTo(0.125, 2)
  expect(full.peak(1.5, 0)).toBeLessThan(0.001)
  const rest = { trackId: 'cut', id: split.tracks[1].clips[1].id }
  const cut = await edit(cmd('clip.remove', { trackId: 'cut', id }), cmd('clip.trim', { ...rest, start: 120, duration: 120 }),
    cmd('clip.move', { ...rest, start: 0 }))
  expect(cut.tracks).toHaveLength(3)
  const [story, video, audio] = cut.tracks
  expect(story).toEqual({ ...sequence.tracks[0], hidden: true, selectedId: sound.id, versions })
  paired(video, audio)
  expect(video.clips).toMatchObject([{ assetId: sound.id, start: 0, offset: 120, duration: 120 }])
  // A hidden storyboard still keeps its 15-second extent. Deliver the linked pair as its own sequence.
  await send('sequences.save', { sequence: { ...format, id: 'five', name: '正中五秒', tracks: [video, audio] } })
  const result = await render(120, 'five')
  expect(result.colors).toBe(animatic.colors.slice(120, 240))
  expect(result.peak(0.5, 0)).toBeLessThan(0.001)
  expect(result.peak(1.5, 0)).toBeCloseTo(0.125, 2)
  expect(result.peak(2.5, 0)).toBeCloseTo(0.125, 2)
  expect(result.peak(3.5, 0)).toBeLessThan(0.001)
  expect(result.peak(1.5, 1)).toBeLessThan(0.001)

  const { project: saved } = await send('open')
  expect(saved.sequences.map(s => s.tracks)).toEqual([cut.tracks, [video, audio]])
  expect(saved.jobs).toMatchObject(ready.map(({ id, input, references, remote }, i) => ({ id, input, references,
    status: 'done', outputId: versions[i], remote: { ...remote, delivery: 'manual' } })))
  const { project: empty } = await send('create', { directory: file('.'), name: '异地剪辑' })
  const sent = await send('transfer', { projectId: saved.id, revision: saved.revision, targetId: empty.id, sequenceId: 's', trackId })
  expect(sent.project).toEqual(saved)
  await rename(dirname(entry.file), file('已移走的源工程'))
  const { project: target, entry: destination } = await send('open', { projectId: empty.id })
  expect(target.sequences).toHaveLength(1)
  const [{ id: sequenceId, tracks }] = target.sequences
  const [board] = tracks
  expect(sequenceId).not.toBe('s')
  expect(board.id).not.toBe(trackId)
  const copyOf = (asset: typeof sound) => {
    const copy = target.assets.find(a => a.name === asset.name)!
    expect(copy.id).not.toBe(asset.id)
    expect(copy.path).not.toBe(asset.path)
    return copy
  }
  const takes = [sound, silent].map(copyOf), refs = revised.map(copyOf), guide = copyOf(reference)
  expect(tracks).toMatchObject([{ kind: 'aiVideo', duration: 360, selectedId: takes[0].id, versions: takes.map(a => a.id),
    shots: story.shots!.map(({ start, prompt }) => ({ start, prompt })),
    frames: refs.map((a, i) => ({ at: seconds[i] * 24, assetId: a.id, submit: true })) }])
  expect(target.jobs).toHaveLength(2)
  for (const [i, take] of takes.entries()) {
    const job = target.jobs.find(j => j.id === take.jobId)!
    const materials = i === 0 ? [guide] : refs
    expect(job).toMatchObject({ status: 'done', outputId: take.id,
      input: { sequenceId, trackId: board.id, prompt: ready[i].input.prompt, assetIds: materials.map(a => a.id) },
      references: materials.map(({ id, path }) => ({ id, path })) })
    expect(job.remote).toBeUndefined()
  }

  // Conversion handed the sound to the ordinary cut. Re-selecting the take pairs it locally again.
  await send('timeline.edit', { sequenceId, edits: [cmd('track.set', { trackId: board.id, hidden: false }),
    cmd('version.select', { trackId: board.id, assetId: takes[0].id })] })
  const { playback } = await send<{ playback: { file: string } }>('playback', { sequenceId })
  expect(playback).toMatchObject({ projectId: target.id, sequenceId, hasAudio: true })
  const replay = await inspect(playback.file, 360)
  expect(replay.colors).toBe(animatic.colors)
  expect(replay.peak(5.5, 0)).toBeLessThan(0.001)
  expect(replay.peak(6.5, 0)).toBeCloseTo(0.125, 2)
  expect(replay.peak(8.5, 0)).toBeLessThan(0.001)
  const { project: next } = await send('generate.prepare', { inputs: [
    { provider: 'dreamina', kind: 'video', sequenceId, trackId: board.id, prompt: '', assetIds: [] }
  ] })
  expect(next.jobs).toHaveLength(3)
  const pending = next.jobs[2]
  expect(pending).toMatchObject({ status: 'draft', remote: { projectId: target.id, mode: 'm2v' },
    input: { ...raw.input, sequenceId, trackId: board.id, assetIds: refs.map(a => a.id) },
    references: refs.map(({ id, path }) => ({ id, path })) })
  for (const ref of pending.references!) {
    expect(await readFile(join(dirname(destination.file), ref.path))).toEqual(await readFile(file(ref.name)))
  }
})

local('配音、配乐与视频原声混音；音效缺能力时保留本地稿，显式导入并选版后一起导出', async () => {
  const { file, send, edit, prepare, confirm, render, submissions } = await fixture()
  const [voice, score, alternate, effect] = ['台词.wav', '音乐.wav', '音乐二版.wav', '音效.wav'].map(file)
  await media('-f', 'lavfi', '-i', `${left(1)},adelay=1000:all=1`, '-f', 'lavfi', '-i', right(15),
    '-f', 'lavfi', '-i', `${right(11)},volume=0.5,adelay=4000:all=1`, '-f', 'lavfi', '-i', `${left(1)},adelay=10000:all=1`,
    '-map', '0:a', voice, '-map', '1:a', score, '-map', '2:a', alternate, '-map', '3:a', effect)
  const tracks = ['tts', 'music', 'sfx']
  await edit(...tracks.map(mode => cmd('track.add', { id: mode, kind: 'aiAudio', mode, duration: 360 })),
    cmd('cue.set', { trackId: 'tts', at: 24, text: '雨停了。', voice: '低语' }),
    cmd('cue.set', { trackId: 'music', at: 96, text: '钢琴进入' }), cmd('cue.set', { trackId: 'sfx', at: 240, text: '收伞声' }))
  const { project } = await prepare('audio', ...tracks)
  expect(project.jobs.map(j => j.status)).toEqual(['draft', 'draft', 'draft'])
  expect(project.jobs.map(j => j.input)).toMatchObject([
    { mode: 'tts', prompt: '雨停了。', voice: '低语', cueSheet: expect.stringContaining('台词 [1s]') },
    { mode: 'music', prompt: expect.stringContaining('音乐 [4s]：钢琴进入') },
    { mode: 'sfx', prompt: expect.stringContaining('音效 [10s]：收伞声') }
  ])
  const [tts, music, sfx] = project.jobs.map(j => j.id)
  const ready = await confirm([tts, sfx, music], [tts, music])
  expect(ready[2]).toMatchObject({ id: sfx, status: 'draft', error: expect.stringContaining('sfx') })
  expect(submissions.map(s => s.input)).toEqual(project.jobs.slice(0, 2).map(j => j.input))
  await expect(send('generate.attach', { id: sfx, path: effect })).rejects.toThrow('请先查询')
  await send('generate.attach', { id: music, path: score })
  await send('generate.attach', { id: tts, path: voice })
  const original = file('原声.mkv')
  await rushes(original, 15, originalSound)
  const { project: { assets: [first, speech, second, foley, film] } } = await send('assets.import', { paths: [alternate, effect, original] })
  expect(foley.jobId).toBeUndefined()
  await edit(cmd('track.add', { id: 'v', kind: 'video' }), cmd('clip.add', { trackId: 'v', assetId: film.id }),
    cmd('version.select', { trackId: 'sfx', assetId: foley.id }),
    cmd('version.select', { trackId: 'music', assetId: second.id }), cmd('version.convert', { trackId: 'music', id: 'mix' }))
  const { project: saved } = await send('open')
  expect(saved.jobs).toMatchObject([{ id: tts, status: 'done', outputId: speech.id },
    { id: music, status: 'done', outputId: first.id }, ready[2]])
  expect(saved.sequences[0].tracks).toMatchObject([
    { kind: 'aiAudio', selectedId: speech.id, versions: [speech.id] },
    { kind: 'aiAudio', muted: true, selectedId: second.id, versions: [first.id, second.id] },
    { kind: 'audio', id: 'mix', clips: [{ assetId: second.id }] },
    { kind: 'aiAudio', selectedId: foley.id, versions: [foley.id], cues: [{ at: 240, text: '收伞声' }] },
    { kind: 'video', clips: [{ assetId: film.id }] }, { kind: 'audio', clips: [{ assetId: film.id }] }
  ])
  expect(saved.jobs[2].outputId).toBeUndefined()
  paired(saved.sequences[0].tracks[4], saved.sequences[0].tracks[5])
  const { peak, colors } = await render(360)
  expect(colors).toBe('R'.repeat(24) + 'B'.repeat(24) + 'G'.repeat(312))
  expect(peak(0.5, 0)).toBeLessThan(0.001)
  expect(peak(1.5, 0)).toBeCloseTo(0.125, 2)
  expect(peak(3, 1)).toBeLessThan(0.001)
  expect(peak(5, 0)).toBeLessThan(0.001)
  expect(peak(7, 0)).toBeCloseTo(0.125, 2)
  expect(peak(7, 1)).toBeCloseTo(0.0625, 2)
  expect(peak(10.5, 0)).toBeCloseTo(0.125, 2)
  expect(peak(10.5, 1)).toBeCloseTo(0.0625, 2)
  expect(peak(12, 0)).toBeLessThan(0.001)
})
