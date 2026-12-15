import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rename, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { packProject, unpackProject } from '../../src/main/creation/archive'
import { importAssets, transferAssets } from '../../src/main/creation/assets'
import { compareFrames } from '../../src/main/creation/compare'
import { compose, trackClips } from '../../src/main/creation/compositions'
import { exchange } from '../../src/main/creation/exchange'
import { CreationProjects } from '../../src/main/creation/projects'
import { proxyAction, withProxies } from '../../src/main/creation/proxies'
import { renderPreview, renderSequence } from '../../src/main/creation/render'
import { applyTimelineEdit } from '../../src/main/creation/timeline'
import { PACKAGE_EXT, type OpenProject, type Sequence } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const width = 96, height = 64, fps = 10, sampleRate = 48000

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
}
const rgb = (file: string) => media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
function pixel(bytes: Buffer, frame: number, x = 16, y = 12) {
  const at = ((frame * height + y) * width + x) * 3
  return [...bytes.subarray(at, at + 3)]
}

async function cut(projects: CreationProjects, root: string) {
  const { entry } = await projects.create(root, '原工程')
  const files: string[] = []
  // A changes picture and falls silent at 1.2 s. C turns blue only at the third cut.
  const change = (color: string, n: number) => `,drawbox=w=iw:h=ih:t=fill:c=${color}:enable='gte(n,${n})'`
  for (const [color, overlay, hz, seconds] of [
    ['red', change('yellow', 12), 440, 1.2], ['lime', '', 660, 3], ['yellow', change('blue', 20), 880, 3], ['cyan', '', 330, 3]
  ]) {
    const file = join(dirname(entry.file), `${color}.mkv`)
    await media('-f', 'lavfi', '-i', `color=${color}:s=${width}x${height}:r=${fps}:d=3${overlay}`,
      '-f', 'lavfi', '-i', `sine=f=${hz}:r=${sampleRate}:d=${seconds}`, '-af', 'apad=whole_dur=3',
      '-c:v', 'ffv1', '-c:a', 'pcm_s16le', file)
    files.push(file)
  }
  const open = await projects.edit(entry.id, 1, 'window', async project => {
    const [a, b, c, previous] = await importAssets({ entry, project }, files)
    const save = (id: string, tracks: Sequence['tracks'], extra: Partial<Sequence> = {}) => applyTimelineEdit(project, 'sequences.save', {
      sequence: { id, name: id, width, height, fps, fpsDen: 1, sampleRate, tracks, ...extra }
    })
    const track = { id: 'v', name: '画面', start: 0, duration: 10 }
    save('A', [{ ...track, kind: 'video', clips: [{ id: 'a', assetId: a.id, start: 0, duration: 10, offset: 0 }] }])
    save('B', [{ ...track, kind: 'video', clips: [{ id: 'b', assetId: b.id, start: 10, duration: 10, offset: 0,
      grade: { gain: 0.5 }, mask: { shape: 'box', x: 0, y: 0, width: 0.5, height: 1 }, transition: { kind: 'dissolve', duration: 4 } }] }])
    save('C', [{ ...track, kind: 'aiVideo', duration: 30, clips: [], versions: [previous.id, c.id], selectedId: c.id }],
      { captions: [{ id: 'title', start: 18, duration: 5, text: 'W', size: 20 }] })
    const angle = (id: string) => ({ id, sequenceId: id, offset: 0 })
    const part = { id: 'part', name: '机位', start: 0, duration: 30 }
    save('三机位', [], { compositions: [{ ...part, angles: ['A', 'B', 'C'].map(angle), cuts: [{ at: 10, angleId: 'B' }, { at: 20, angleId: 'C' }] }] })
    save('母版', [], { compositions: [{ ...part, angles: [angle('三机位')], cuts: [] }] })
  })
  // Synthetic completed receipts: B is the first reference, then the earlier take feeds the current one.
  const [, b, c, previous] = open.project.assets
  for (const [n, ref, result] of [[1, b, previous], [2, previous, c]] as const) {
    result.jobId = `fixture-${n}`
    open.project.jobs.push({ id: result.jobId, status: 'done', createdAt: n, outputId: result.id,
      input: { kind: 'video', provider: 'dreamina', sequenceId: 'C', trackId: 'v',
        prompt: `机位三·版本${n}`, assetIds: [ref.id], duration: 3 },
      references: [structuredClone(ref)], quote: '模拟报价', remote: { submitId: `offline-${n}` } })
  }
  return projects.checkpoint(open)
}

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('三机位母版在代理、跨工程归档和 OTIO 展平重开后保持同帧画面、字幕与变速原声', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-finish-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const projects = new CreationProjects(join(root, 'profile'))
  const first = await cut(projects, root)
  const before = await renderPreview(first, '母版', 6)
  expect(pixel(await rgb(before), 0)[1]).toBeLessThan(10)
  // Change the nested source only after both parents have been saved and viewed.
  const updated = await projects.edit(first.entry.id, first.project.revision, 'window', project => {
    applyTimelineEdit(project, 'timeline.edit', { sequenceId: 'A',
      edits: [{ op: 'clip.trim', args: { trackId: 'v', id: 'a', speed: 2 } }] })
  })
  const after = await renderPreview(updated, '母版', 6)
  expect(after).not.toBe(before)
  expect(pixel(await rgb(after), 0)[1]).toBeGreaterThan(220)
  const reference = updated.project.assets[1]
  await proxyAction(updated, 'proxies.build', { ids: [reference.id] })
  const moved = join(root, '移走的机位.mkv')
  await rename(join(dirname(updated.entry.file), reference.path), moved)
  const proxy = await renderPreview(await withProxies(updated), '母版', 12)
  const open = await projects.edit(updated.entry.id, updated.project.revision, 'window', async project => {
    await proxyAction({ entry: updated.entry, project }, 'proxies.relink', { links: [{ id: reference.id, path: moved }] })
  })
  await rm(moved)
  expect(open.project.jobs[0].references![0].path).toBe(open.project.assets[1].path)
  const master = open.project.sequences.at(-1)!
  const plan = compose(open.project, master)
  expect(plan.tracks.flatMap(trackClips).map(c => [c.start, c.duration, c.offset, c.speed ?? 1])).toEqual([
    [0, 10, 0, 2], [0, 10, 0, 2], [10, 10, 0, 1], [10, 10, 0, 1], [20, 10, 20, 1], [20, 10, 20, 1]
  ])
  expect(plan.captions).toMatchObject([{ text: 'W', start: 20, duration: 3 }])

  const original = await renderPreview(open, master.id, 12)
  // A nested in-point can land inside the entrance or after it.
  for (const offset of [12, 14]) {
    const nested = structuredClone(open)
    nested.project.sequences.at(-1)!.compositions![0].angles[0].offset = offset
    expect(pixel(await rgb(await renderPreview(nested, master.id, 0)), 0))
      .toEqual(pixel(await rgb(await renderPreview(open, master.id, offset)), 0))
  }
  expect(proxy).not.toBe(original)
  for (const file of [proxy, original]) expect(Math.abs(pixel(await rgb(file), 0)[1] - 64)).toBeLessThan(5)

  async function decode(source: OpenProject, id: string) {
    const file = join(root, `${id}.mp4`)
    await renderSequence(source, id, file)
    return { frames: await rgb(file), pcm: await media('-i', file, '-map', '0:a', '-f', 's16le', '-') }
  }
  const { frames, pcm } = await decode(open, master.id)
  expect(frames.length).toBe(30 * width * height * 3)
  const at = (n: number, x?: number) => pixel(frames, n, x)
  expect([5, 6, 9].map(n => at(n).map(v => v > 220))).toEqual([[true, false, false], [true, true, false], [true, true, false]])
  for (const [n, green] of [[10, 0], [12, 64], [14, 127]]) expect(Math.abs(at(n)[1] - green)).toBeLessThan(8)
  expect(Math.max(...at(19, 80))).toBeLessThan(10)
  expect(at(20)[2]).toBeGreaterThan(220)
  const title = (n: number) => {
    for (let y = 36; y < height; y++) for (let x = 32; x < 64; x++) if (pixel(frames, n, x, y)[0] > 180) return true
    return false
  }
  expect([19, 20, 22, 23].map(title)).toEqual([false, true, true, false])
  // Count left-channel positive zero crossings over 100 ms, away from AAC/tempo boundaries.
  const left = (n: number) => Array.from({ length: sampleRate / fps }, (_, i) => pcm.readInt16LE((n * sampleRate / fps + i) * 4))
  expect(Math.max(...left(8).map(Math.abs))).toBeLessThan(65)
  for (const [n, hz] of [[3, 440], [15, 660], [25, 880]]) {
    const samples = left(n)
    const count = samples.filter((v, i) => v > 0 && samples[i - 1] <= 0).length
    expect(Math.abs(count * fps - hz)).toBeLessThanOrEqual(fps)
  }

  const file = join(root, '剪辑.otio'), archive = join(root, `交接${PACKAGE_EXT}`)
  const report = await exchange(open, 'exchange.export', { file, sequenceId: master.id })
  expect(report).toContain('AI 结果转普通片段')
  expect(await readFile(file, 'utf8')).not.toMatch(/机位三·版本|cyan\.mkv|offline-|模拟报价/)
  const { entry } = await projects.create(root, '交接')
  const transferred = await projects.edit(entry.id, 1, 'window', project => transferAssets(open, { entry, project }, { sequenceIds: [master.id] }))
  await packProject(transferred, archive)
  for (const source of [open, transferred]) await rm(dirname(source.entry.file), { recursive: true })
  const profile = join(root, 'fresh'), fresh = new CreationProjects(profile)
  const restored = await fresh.register(await unpackProject(archive, root))
  const nested = restored.project.sequences.find(s => s.name === master.name)!
  expect(nested.id).not.toBe(master.id)
  expect(restored.project.sequences).toHaveLength(5)
  const camera = restored.project.sequences.find(s => s.name === 'C')!, lane = camera.tracks[0]
  expect(lane.versions).toHaveLength(2)
  expect(lane.selectedId).toBe(lane.versions![1])
  expect(restored.project.jobs).toHaveLength(2)
  for (const [i, outputId] of lane.versions!.entries()) {
    const job = restored.project.jobs.find(j => j.outputId === outputId)!
    expect(job.input).toMatchObject({ sequenceId: camera.id, trackId: lane.id, prompt: `机位三·版本${i + 1}` })
    const ref = restored.project.assets.find(a => i ? a.id === lane.versions![0] : a.name === 'lime.mkv')!
    expect(job.references).toMatchObject([{ id: ref.id, path: ref.path }])
    expect(job.remote).toBeUndefined()
    expect(job.quote).toBeUndefined()
  }
  const versions = await compareFrames(restored, { sequenceId: camera.id, trackId: lane.id, frame: 24 })
  const old = pixel(await rgb(versions.items[0].file!), 0), latest = pixel(await rgb(versions.items[1].file!), 0)
  expect(old.map(v => v > 220)).toEqual([false, true, true])
  expect(latest.map(v => v > 220)).toEqual([false, false, true])
  await fresh.edit(restored.entry.id, restored.project.revision, 'window', async project => {
    const notice = await exchange({ entry: restored.entry, project }, 'exchange.import', { file, sequenceId: nested.id })
    expect(notice).toContain('按名称重连')
  })
  const reopened = await new CreationProjects(profile).open(restored.entry.id)
  const flat = reopened.project.sequences.at(-1)!
  expect(flat.compositions).toBeUndefined()
  expect(flat.tracks).toHaveLength(plan.tracks.length)
  for (const id of [nested.id, flat.id]) {
    const result = await decode(reopened, id)
    expect(result.frames.equals(frames)).toBe(true)
    expect(result.pcm.equals(pcm)).toBe(true)
  }
})
