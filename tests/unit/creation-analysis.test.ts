import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readdir, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { analyzeFrames } from '../../src/main/creation/analysis'
import type { OpenProject, Sequence } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg'
const width = 96, height = 64
const region = { x: 20, y: 18, width: 16, height: 16 }
function project(root: string): OpenProject {
  const clip = { id: 'c', assetId: 'a', start: 5, duration: 8, offset: 2 }
  const seq: Sequence = {
    id: 's', name: '剪辑', width, height, fps: 10, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
    tracks: [
      { id: 'v', name: '', kind: 'video', start: 5, duration: 8, clips: [clip] },
      { id: 'sound', name: '', kind: 'audio', start: 5, duration: 8, clips: [{ ...clip, assetId: 'offline' }] },
      { id: 'later', name: '', kind: 'video', start: 12, duration: 5000, clips: [{ ...clip, start: 12, duration: 5000, assetId: 'offline' }] }
    ]
  }
  return {
    entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: 'p', version: 1, revision: 3, updatedAt: 1, types: [], entities: [], jobs: [], sequences: [seq],
      assets: [{ id: 'a', name: '素材', path: '运动.mkv', kind: 'video', updatedAt: 1, tags: [], folder: '' }] }
  }
}

it.runIf(existsSync(ffmpeg))('精确合成帧统计 256 档亮度和 RGB；从片段内向前跟踪真实像素，只渲染出点前的画面', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron 跟踪-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  // At sequence frame 6 the clip shows source frame 3. No animation or external tracking metadata.
  const bytes = Buffer.alloc(width * height * 3 * 10)
  for (let n = 0; n < 10; n++) for (let y = 0; y < 12; y++) for (let x = 0; x < 12; x++) {
    const pos = (n * height + 20 - (n - 3) * 2 + y) * width + 22 + (n - 3) * 4 + x
    bytes[pos * 3] = 255
  }
  execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', `${width}x${height}`,
    '-r', '10', '-i', 'pipe:0', '-c:v', 'ffv1', '-pix_fmt', 'bgr0', '运动.mkv'], { input: bytes, cwd: root })
  const open = project(root)
  const args = { sequenceId: 's', frame: 6 }
  const still = await analyzeFrames(open, args)
  expect(still).toMatchObject({ projectId: 'p', revision: 3, ...args, motion: [] })
  for (const bins of Object.values(still.histogram)) {
    expect(bins).toHaveLength(256)
    expect(bins.reduce((a, b) => a + b)).toBe(width * height)
  }
  expect(still.histogram.red[255]).toBe(144)
  expect(still.histogram.luma[54]).toBe(144)
  expect(still.histogram.green[0]).toBe(width * height)
  expect(still.histogram.blue[0]).toBe(width * height)
  expect(still.scopes).toBeUndefined()
  const analysis = await analyzeFrames(open, { ...args, end: 12, region, scopes: true })
  const { waveform, vectorscope } = analysis.scopes!
  expect(waveform.columns).toBe(width)
  expect(waveform.counts.slice(54 * width, 55 * width)).toEqual(
    Array.from({ length: width }, (_, x) => x >= 22 && x < 34 ? 12 : 0))
  for (const map of [waveform, vectorscope]) expect(map.counts.reduce((a, b) => a + b)).toBe(width * height)
  expect(vectorscope.counts[64 * 129 + 64]).toBe(width * height - 144)
  expect(vectorscope.counts[128 * 129 + 49]).toBe(144)
  expect(analysis.histogram).toEqual(still.histogram)
  expect(analysis.motion.map(({ frame, x, y }) => [frame, x, y])).toEqual(
    Array.from({ length: 6 }, (_, i) => [6 + i, 4 * i, 0 - 2 * i]))
  expect(JSON.stringify(analysis)).not.toContain(root)
  expect(open).toEqual(project(root))
  expect(await readdir(join(root, 'Cache'))).toEqual(['Monitor'])
})

it('画面只按工程短片 ID 和有效框选区定位', async () => {
  const open = project('')
  await expect(analyzeFrames(open, { sequenceId: '运动.mkv', frame: 0 })).rejects.toThrow('短片')
  const args = { sequenceId: 's', frame: 6, end: 10, region }
  await expect(analyzeFrames(open, { sequenceId: 's' })).rejects.toThrow('帧')
  await expect(analyzeFrames(open, { ...args, end: 7 })).rejects.toThrow('出点')
  for (const bad of [{ x: -1 }, { y: 0.2 }, { width: 0 }, { height }]) {
    await expect(analyzeFrames(open, { ...args, region: { ...region, ...bad } })).rejects.toThrow('框选')
  }
})
