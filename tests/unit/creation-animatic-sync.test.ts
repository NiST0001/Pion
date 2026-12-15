import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { importAssets } from '../../src/main/creation/assets'
import { runDreamina, type DreaminaRunner } from '../../src/main/creation/dreamina'
import { runGeneration } from '../../src/main/creation/generation'
import { CreationProjects } from '../../src/main/creation/projects'
import { renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import { applyTimelineEdit, previewFrame } from '../../src/main/creation/timeline'
import type { GenerationJob, OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
}

// One RGB triplet per decoded frame. Reject intermediate values so a dissolve cannot pass as a cut.
async function colors(file: string) {
  const rgb = await media('-i', file, '-map', '0:v', '-vf', 'format=rgb24,crop=1:1:32:18', '-fps_mode', 'passthrough', '-f', 'rawvideo', '-')
  return Array.from({ length: rgb.length / 3 }, (_, i) => {
    const pixel = rgb.subarray(i * 3, i * 3 + 3)
    if (pixel.some(channel => channel > 32 && channel < 223)) return '?'
    return '-BGCRMYW'[pixel.reduce((mask, channel) => mask * 2 + Number(channel > 128), 0)]
  }).join('')
}

// At 10 fps, measure the centre 20 ms of each frame, away from AAC priming and clip edges.
async function sound(file: string, frames: number) {
  const pcm = await media('-i', file, '-map', '0:a', '-ar', '8000', '-ac', '1', '-f', 'f32le', '-')
  return Array.from({ length: frames }, (_, frame) => {
    let peak = 0
    for (let i = 320; i < 480; i++) peak = Math.max(peak, Math.abs(pcm.readFloatLE((frame * 800 + i) * 4)))
    return peak > 0.05 ? '+' : peak < 0.001 ? '-' : '?'
  }).join('')
}

// Exercise the adapter up to the first quote. All CLI replies are in memory; inspect the actual --file paths.
async function uploadFiles(open: OpenProject, job: GenerationJob, max = 6) {
  const cmd = (name: string, flags: string) => ({ name, flags: flags.split(' ').map(name => ({ name, constraints: name === 'mode' ? 'm2v' : undefined })) })
  const node = 'project-id node-id'
  const schema = { command: 'dreamina-canvas', subcommands: [
    { name: 'auth', subcommands: [{ name: 'status' }] }, { name: 'canvas', subcommands: [cmd('create', 'project-id')] },
    { name: 'model', subcommands: [cmd('list', 'type')] }, { name: 'operation', subcommands: [cmd('status', 'project-id')] },
    { name: 'resource', subcommands: [cmd('get', 'project-id'), cmd('upload', 'project-id file resource-id type')] },
    { name: 'node', subcommands: [
      { name: 'create', subcommands: [cmd('video', `${node} update-id title mode prompt model ratio duration ref`)] },
      cmd('quote', node), cmd('confirm', `${node} credit-ceiling`), cmd('run', `${node} submit-id credit-token`)
    ] }
  ] }
  const uploads: { file: string; mediaType: string; resourceId: string }[] = []
  const nodes: string[][] = []
  const ok = (data: unknown) => ({ exitCode: 0, stdout: JSON.stringify({ schemaVersion: '1', ok: true, data }) })
  const runner: DreaminaRunner = async args => {
    const value = (flag: string) => args[args.indexOf(`--${flag}`) + 1]
    if (args[0] === 'version') return ok({ version: 'fixture' })
    if (args[0] === 'schema') return ok(schema)
    switch (args.slice(0, 2).join(' ')) {
      case 'auth status': return ok({ loggedIn: true })
      case 'model list': return ok({ items: [{ model: 'fixture', modes: [{ name: 'm2v', flags: [{ flag: 'ratio' }, { flag: 'duration' }],
        references: { min: 1, max, types: ['image', 'video', 'audio'].map(mediaType => ({ mediaType, min: 0, max: 6 })) } }] }] })
      case 'canvas create': return ok({ project: { projectId: open.project.id } })
      case 'resource upload': {
        const ref = { file: value('file'), mediaType: value('type'), resourceId: value('resource-id') }
        uploads.push(ref)
        return ok(ref)
      }
      case 'node create':
        nodes.push(args)
        return ok({ mutation: { savedDraftVersion: 1 } })
      case 'node quote': return ok({ items: [{ nodeId: value('node-id'), maxCredits: 1 }], totalMaxCredits: 1, draftVersion: 1 })
      default: throw new Error(args.join(' '))
    }
  }
  const quote = await runDreamina(open, job, 'confirm', runner)
  if (job.input.assetIds.length > max) {
    expect(quote).toMatchObject({ status: 'draft', error: expect.stringContaining('参考素材') })
    expect(nodes).toHaveLength(0)
    expect(uploads).toHaveLength(0)
    return []
  }
  expect(quote.status, quote.error).toBe('quoted')
  expect(nodes).toHaveLength(1)
  const [args] = nodes
  expect(args[args.indexOf('--prompt') + 1]).toBe(job.input.prompt)
  expect(args[args.indexOf('--duration') + 1]).toBe('4')
  expect(args.flatMap((arg, i) => arg === '--ref' ? [args[i + 1]] : [])).toEqual(uploads.map(ref => `res:${ref.resourceId}`))
  expect(uploads.map(({ file, mediaType }) => [file, mediaType])).toEqual(job.references!.map(a => [join(dirname(open.entry.file), a.path), a.kind]))
  return uploads.map(ref => ref.file)
}

local('同一分镜的逐帧监看、带声成片、有序原图与无声预演：切点、空镜、首图前铺和手选图各归其位', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-分镜同步-'))
  onTestFinished(async () => {
    vi.unstubAllEnvs()
    await rm(root, { recursive: true, force: true })
  })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const projects = new CreationProjects(join(root, 'profile'))
  const open = await projects.create(root, '硬切')
  const paths = []
  for (const color of ['cyan', 'blue', 'lime', 'yellow', 'red']) {
    const path = join(root, `${color}.png`)
    await media('-f', 'lavfi', '-i', `color=${color}:s=64x36`, '-frames:v', '1', path)
    paths.push(path)
  }
  const wav = join(root, '普通配乐.wav')
  await media('-f', 'lavfi', '-i', 'sine=f=720:r=48000:d=3', wav)
  const [cyan, blue, green, yellow, red, score] = await importAssets(open, [...paths, wav])
  const shot = (start: number, prompt: string, extendFirst = false) => ({ id: `s${start}`, start, prompt, extendFirst })
  const key = (at: number, assetId: string, submit = true) => ({ id: `f${at}`, at, assetId, submit, prompt: '' })
  const sequenceId = 'cut', trackId = 'story'
  applyTimelineEdit(open.project, 'sequences.save', { sequence: { id: sequenceId, width: 64, height: 36, fps: 10, tracks: [
    { id: trackId, kind: 'aiVideo', start: 5, duration: 40, mode: 'references', preview: true,
      shots: [shot(0, '开场'), shot(10, '转身', true), { ...shot(17, '空镜', true), assetIds: [yellow.id] },
        shot(23, '过桥', true), shot(31, '硬切'), shot(36, '收尾', true)],
      frames: [key(2, red.id), { ...key(6, cyan.id, false), assetIds: [yellow.id], prompt: '侧身' }, key(9, green.id),
        key(12, cyan.id, false), key(14, blue.id), key(25, green.id), key(28, red.id), key(31, blue.id), key(38, cyan.id, false)] },
    { id: 'music', kind: 'audio', clips: [{ id: 'beat', assetId: score.id, start: 10, offset: 0, duration: 30 }] }
  ] } })
  const [track] = open.project.sequences[0].tracks
  // Cyan stays local; yellow is a reference only. At frame 10 the two first pictures differ.
  const localCut = '--RRRRCCCG' + 'CCCCBBB' + '------' + 'GGGGGRRR' + 'BBBBB' + 'CCCC'
  const submitted = '--RRRRRRRG' + 'BBBBBBB' + '------' + 'GGGGGRRR' + 'BBBBB' + '----'
  const ids = new Map([[red.id, 'R'], [green.id, 'G'], [blue.id, 'B'], [cyan.id, 'C'], [yellow.id, 'Y']])
  expect(Array.from({ length: track.duration }, (_, at) => ids.get(previewFrame(track, at)?.assetId ?? '') ?? '-').join('')).toBe(localCut)
  const timeline = '-----' + localCut
  for (const at of [5, 6, 8, 9, 10, 13, 14, 17, 22, 23, 30, 31, 36, 39]) {
    expect(await colors(await renderPreview(open, sequenceId, track.start + at)), `轨内帧 ${at}`).toBe(localCut[at])
  }
  const playback = await renderPlayback(open, sequenceId)
  expect(playback.hasAudio).toBe(true)
  const master = join(root, '成片.mp4')
  await renderSequence(open, sequenceId, master)
  for (const file of [playback.file, master]) {
    expect(await colors(file)).toBe(timeline)
    expect(await sound(file, timeline.length)).toBe('-'.repeat(10) + '+'.repeat(30) + '-'.repeat(5))
  }

  const input = { sequenceId, trackId, provider: 'dreamina', kind: 'video', assetIds: [], prompt: '' }
  const prepare = (source: OpenProject) => runGeneration(projects, source, 'generate.prepare', { inputs: [input] }, 'window', join(root, 'sdk'), () => {})
  const direct = await prepare(open)
  applyTimelineEdit(direct.project, 'timeline.edit', { sequenceId, edits: [{ op: 'track.set', args: { trackId, mode: 'animatic' } }] })
  const both = await prepare(direct)
  expect(both.project.jobs.map(job => job.input.mode)).toEqual(['references', 'animatic'])
  const [images, movie] = both.project.jobs
  for (const job of both.project.jobs) {
    expect(job).toMatchObject({ status: 'draft', input: { duration: 4, ratio: '16:9' }, remote: { mode: 'm2v' } })
    expect(job.input.prompt.match(/镜头 \d+ \[.*?\]/g)).toEqual(['镜头 1 [0s–1s]', '镜头 2 [1s–1.7s]', '镜头 3 [1.7s–2.3s]',
      '镜头 4 [2.3s–3.1s]', '镜头 5 [3.1s–3.6s]', '镜头 6 [3.6s–4s]'])
    expect(job.input.prompt).toContain('关键帧 [1.4s]：')
  }
  const ordered = [red, yellow, green, blue]
  expect(images.input.assetIds).toEqual(ordered.map(a => a.id))
  expect(images.input.prompt).toContain('关键帧 [0.6s]：参考图 2；侧身')
  const files = await uploadFiles(both, images)
  for (const [i, picture] of ordered.entries()) expect(await readFile(files[i])).toEqual(await readFile(join(root, picture.name)))
  expect(movie.references).toMatchObject([{ kind: 'video', audioStreams: 0, duration: 4 }])
  expect(movie.input.assetIds).toEqual([movie.references![0].id])
  expect(movie.input.prompt).toContain('关键帧 [0.6s]：侧身')
  const [reference] = await uploadFiles(both, movie)
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-show_streams', '-of', 'json', reference])
  expect(JSON.parse(stdout).streams).toMatchObject([{ codec_type: 'video', codec_name: 'h264', avg_frame_rate: '10/1', nb_frames: '40' }])
  expect(await colors(reference)).toBe(submitted)

  const director = { prompt: '雨后', assetIds: [yellow.id], animaticAssetIds: [red.id, score.id, red.id] }
  applyTimelineEdit(both.project, 'timeline.edit', { sequenceId, edits: [{ op: 'track.set', args: { trackId, director } }] })
  const companion = await prepare(both)
  const extra = companion.project.jobs.at(-1)!
  await uploadFiles(companion, extra, 2)
  const [film, image, soundFile] = await uploadFiles(companion, extra)
  expect(extra.input.assetIds).toEqual([extra.references![0].id, red.id, score.id])
  expect(await colors(film)).toBe(submitted)
  expect(await readFile(image)).toEqual(await readFile(join(root, red.name)))
  expect(await readFile(soundFile)).toEqual(await readFile(wav))
  expect(movie.input.assetIds).toEqual([movie.references![0].id])

  applyTimelineEdit(companion.project, 'timeline.edit', { sequenceId, edits: [{ op: 'track.set', args: { trackId, mode: 'references' } }] })
  const back = await prepare(companion)
  expect(back.project.jobs.at(-1)!.input.assetIds).toEqual([yellow.id, red.id, green.id, blue.id])
  expect(back.project.sequences[0].tracks[0]).toMatchObject({ director, shots: track.shots, frames: track.frames })
})
