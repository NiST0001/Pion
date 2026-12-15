import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import type { analyzeFrames } from '../../src/main/creation/analysis'
import { CreationWorkspace } from '../../src/main/creation/workspace'
import type { Clip, CreationProject, OpenProject } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const width = 96, height = 64, bytes = width * height * 3
const format = { id: 's', width, height, fps: 10, fpsDen: 1, sampleRate: 48000 }
function media(...args: string[]) {
  return execFileSync(ffmpeg, ['-nostdin', '-v', 'error', ...args], { env: { LC_ALL: 'C' } })
}
function rgb(file: string, frames: number) {
  const data = media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
  expect(data.length).toBe(frames * bytes)
  return (n: number, x: number, y: number) => {
    const at = n * bytes + 3 * (y * width + x)
    return [...data.subarray(at, at + 3)]
  }
}

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-post-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const video = join(root, '运动.mkv'), image = join(root, '贴片.png')
  media('-f', 'lavfi', '-i', 'color=black:s=96x64:r=10:d=1[b];color=red:s=16x16:r=10:d=1[r];[b][r]overlay=x=8+4*n:y=34-2*n',
    '-f', 'lavfi', '-i', 'color=0x808080:s=96x64', '-map', '0:v', '-c:v', 'ffv1', video, '-map', '1:v', '-frames:v', '1', image)
  // Reconstruct the owner on every operation, including undo and redo, to use only published history.
  async function run<T = OpenProject>(op: string, args: Record<string, unknown>, source?: CreationProject) {
    const workspace = new CreationWorkspace(join(root, 'profile'), join(root, 'sdk'))
    return await workspace.run({ op, args: { projectId: source?.id, revision: source?.revision, sequenceId: format.id, ...args } }, () => {}) as T
  }
  const { project } = await run('create', { directory: root, name: '跟随' })
  const { project: imported } = await run('assets.import', { paths: [video, image] }, project)
  async function render(p: CreationProject, start: number, end: number) {
    const file = join(root, `${p.revision}.mp4`)
    await run('render', { file, start, end }, p)
    return rgb(file, end - start)
  }
  return { run, render, imported, videoId: imported.assets[0].id, imageId: imported.assets[1].id }
}

local('用跨切点的跟踪位移驱动路径贴片，手调一帧后撤销、重开、重做，区间导出保留凹口和亮度曲线', async () => {
  const { run, render, imported, videoId, imageId } = await fixture()
  const { project: rough } = await run('sequences.save', { sequence: { ...format, tracks: [
    { id: 'plate', kind: 'video', clips: [{ id: 'take', assetId: videoId, start: 2, duration: 8, offset: 1 }] }
  ] } }, imported)
  const { project: cut } = await run('timeline.edit', { edits: [{ op: 'clip.split', args: { trackId: 'plate', id: 'take', at: 6 } }] }, rough)
  const region = { x: 14, y: 28, width: 20, height: 20 }
  const { analysisFrames } = await run<{ analysisFrames: Awaited<ReturnType<typeof analyzeFrames>> }>('frames.analyze',
    { frame: 2, end: 10, region }, cut)
  const { motion } = analysisFrames
  expect(motion.map(({ frame, x, y }) => [frame, x, y])).toEqual(Array.from({ length: 8 }, (_, i) => [2 + i, 4 * i, 0 - 2 * i]))

  // The window sends the resulting X/Y curves in sequences.save. This fixture starts at that wire boundary.
  const sequence = structuredClone(cut.sequences[0])
  const patch: Clip = { id: 'L', assetId: imageId, start: 2, duration: 8, offset: 0,
    animation: { x: motion.map(({ frame, x }) => ({ at: frame - 2, value: x })), y: motion.map(({ frame, y }) => ({ at: frame - 2, value: y })) },
    mask: { shape: 'polygon', x: 0, y: 0, width: 1, height: 1,
      points: [[16, 30], [32, 30], [32, 38], [24, 38], [24, 46], [16, 46]].map(([x, y]) => ({ x: x / width, y: y / height })) },
    effects: [{ kind: 'brightness', value: 0, keys: [{ at: 0, value: -0.175 }, { at: 7, value: 0.175 }] }] }
  sequence.tracks.unshift({ id: 'overlay', name: '跟随', kind: 'image', start: 2, duration: 8, clips: [patch] })
  const { project: tracked } = await run('sequences.save', { sequence }, cut)
  patch.animation!.x![4].value += 8
  const { project: corrected } = await run('sequences.save', { sequence }, tracked)
  const { project: undone } = await run('undo', {}, corrected)
  const reopened = await run('open', {}, undone)
  expect(reopened).toMatchObject({ canRedo: true })
  expect(reopened.project.sequences).toEqual(tracked.sequences)
  const preview = async (p: CreationProject) => rgb((await run<{ preview: { file: string } }>('preview', { frame: 6 }, p)).preview.file, 1)
  const original = await preview(undone)
  const { project: restored } = await run('redo', {}, reopened.project)
  expect(restored.sequences).toEqual(corrected.sequences)
  const adjusted = await preview(restored)
  expect(original(0, 36, 26)[1]).toBeGreaterThan(120)
  expect(adjusted(0, 36, 26)[1]).toBeLessThan(8)
  const movie = await render(restored, 3, 10)
  for (let i = 1; i < 8; i++) {
    const x = 16 + i * 4 + (i === 4 ? 8 : 0), y = 30 - i * 2
    const level = movie(i - 1, x + 4, y + 12)[1]
    expect(Math.abs(level - (128 + (i - 3.5) * 15))).toBeLessThan(10)
    const notch = movie(i - 1, x + 12, y + 12)
    expect(notch[1]).toBeLessThan(12)
    expect(Math.abs(notch[0] - (i === 4 ? 0 : 255))).toBeLessThan(16)
  }
  for (const x of [36, 44]) expect(Math.abs(movie(3, x, 26)[1] - adjusted(0, x, 26)[1])).toBeLessThan(10)
})

local('切分或裁首静帧、半速与倒放片段后逐帧回读，效果动画沿原时钟继续', async () => {
  const { run, render, imported, videoId, imageId } = await fixture()
  const tracks = [undefined, 0.5, -1].map((speed, i) => {
    const offset = i ? 1 : 0
    return { id: `t${i}`, kind: i ? 'video' : 'image', clips: [{ id: `c${i}`, assetId: i ? videoId : imageId,
      start: 8 * i, duration: 8, offset, speed,
      effects: [{ kind: 'brightness', value: 0, keys: [{ at: offset, value: 0 }, { at: offset + 7, value: 0.35 }] }] }] }
  })
  const { project: whole } = await run('sequences.save', { sequence: { ...format, tracks } }, imported)
  const before = await render(whole, 0, 24)
  async function compare(source: CreationProject, op: 'clip.split' | 'clip.trim') {
    const edits = tracks.map(({ id, clips }, i) => {
      const at = 8 * i + 3
      return { op, args: { trackId: id, id: clips[0].id, ...(op === 'clip.split' ? { at } : { start: at }) } }
    })
    const { project } = await run('timeline.edit', { edits }, source)
    const after = await render(project, 0, 24)
    // Only the brightness ramp changes this corner. Allow 4 levels for H.264 re-encoding.
    for (const [i, track] of tracks.entries()) {
      const ramp = (read: typeof before) => Array.from({ length: 8 }, (_, n) => read(8 * i + n, 4, 4)[1])
      const first = op === 'clip.split' ? 0 : 3
      const expected = ramp(before), actual = ramp(after)
      expect(expected[7] - expected[0]).toBeGreaterThan(90)
      expect.soft(actual.slice(first), `${op} ${track.kind} ${track.clips[0].speed ?? 1}×`)
        .toEqual(expected.slice(first).map(n => expect.closeTo(n, -1)))
    }
    return project
  }
  const split = await compare(whole, 'clip.split')
  const { project: restored } = await run('undo', {}, split)
  await compare(restored, 'clip.trim')
})
