import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { compareFrames } from '../../src/main/creation/compare'
import type { OpenProject, Sequence, Track } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg'
const local = it.runIf(existsSync(ffmpeg))
let root: string
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron 对比-'))
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
})
afterEach(async () => {
  vi.unstubAllEnvs()
  await rm(root, { recursive: true, force: true })
})

function fixture(): OpenProject {
  const range = { start: 12, duration: 8 }
  const ai: Track = { id: 'ai', name: '分镜', kind: 'aiVideo', ...range, clips: [], hidden: true, locked: true,
    selectedId: 'b', versions: ['a', 'offline', 'b'], preview: true, resultTiming: { offset: 3, speed: 2 } }
  const source: Sequence = { id: 'source', name: '侧面', width: 32, height: 24, fps: 5, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
    tracks: [{ id: 'v', name: '画面', kind: 'video', start: 0, duration: 10, clips: [{ id: 'clip', assetId: 'a', start: 0,
      duration: 10, offset: 0.5, speedKeys: [{ at: 1, speed: 2 }], opacity: 0.5 }] }] }
  const angles = Array.from({ length: 9 }, (_, i) => ({ id: `cam${i}`, sequenceId: 'source', offset: i + 2 }))
  angles.push({ id: 'lost', sequenceId: 'absent', offset: 0 })
  const main: Sequence = { ...source, id: 'main', name: '正片', width: 64, height: 48, fps: 10,
    tracks: [ai, { id: 'other', kind: 'video', name: '其他', ...range, clips: [{ id: 'x', assetId: 'absent', ...range, offset: 0 }] }],
    captions: [{ id: 'title', text: 'TOP', size: 18, ...range }],
    compositions: [{ id: 'part', name: '多机位', ...range, angles, cuts: [{ at: 1, angleId: 'lost' }], audioId: 'lost' }] }
  const assets = ['a', 'b'].map(id => ({ id, name: `版本 ${id}`, path: `${id}.mkv`, kind: 'video' as const, updatedAt: 1, tags: [], folder: '' }))
  return { entry: { id: 'p', name: '工程', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { version: 1, id: 'p', name: '工程', revision: 3, updatedAt: 1, assets, sequences: [main, source], types: [], jobs: [], entities: [] } }
}

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { cwd: root, encoding: 'buffer' })).stdout
}
const movie = () => media('-f', 'lavfi', '-i', "color=red:s=32x24:r=10:d=4,drawbox=w=iw:h=ih:c=blue:t=fill:enable='eq(n,7)'", '-c:v', 'ffv1', 'a.mkv')
async function pixel(file: string) {
  const rgb = await media('-i', file, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
  expect(rgb).toHaveLength(64 * 48 * 3)
  return [...rgb.subarray(0, 3)]
}

it('只接受一个目标和范围内的主时间线整数帧，出点归下一段', async () => {
  const open = fixture()
  const compare = (args: Record<string, unknown>) => compareFrames(open, { sequenceId: 'main', frame: 14, ...args })
  await expect(compare({})).rejects.toThrow('一个')
  await expect(compare({ trackId: 'ai', compositionId: 'part' })).rejects.toThrow('一个')
  await expect(compare({ trackId: 'other' })).rejects.toThrow('AI 视频轨')
  await expect(compare({ trackId: 'ai', sequenceId: 'missing' })).rejects.toThrow('短片')
  for (const target of [{ trackId: 'ai' }, { compositionId: 'part' }]) {
    for (const frame of [11, 14.5, '14', 20]) await expect(compare({ ...target, frame })).rejects.toThrow()
  }
  expect(await readdir(root)).toEqual([])
})

local('隐藏分镜轨逐版本沿结果入点与倍速对齐，离线项单独报错，保留原选择和工程', async () => {
  await movie()
  await media('-f', 'lavfi', '-i', 'color=lime:s=32x24:r=10:d=4', '-c:v', 'ffv1', 'b.mkv')
  const open = fixture(), saved = structuredClone(open)
  const args = { sequenceId: 'main', frame: 14, trackId: 'ai' }
  const result = await compareFrames(open, args)
  expect(result).toEqual({ projectId: 'p', revision: 3, ...args, items: [
    { id: 'a', name: '版本 a', file: expect.stringMatching(/\.png$/) },
    { id: 'offline', name: 'offline', error: expect.stringContaining('offline') },
    { id: 'b', name: '版本 b', file: expect.stringMatching(/\.png$/) }
  ] })
  expect((await pixel(result.items[0].file!))[2]).toBeGreaterThan(240) // 3 + (14 - 12) × 2
  expect((await pixel(result.items[2].file!))[1]).toBeGreaterThan(240)
  expect(await compareFrames(open, args)).toEqual(result)
  expect(open).toEqual(saved)
})

local('逐机位保留偏移、异帧率与变速点，九张原尺寸画面在监视器淘汰后仍可读', async () => {
  await movie()
  const open = fixture(), saved = structuredClone(open)
  const args = { sequenceId: 'main', frame: 14, compositionId: 'part' }
  const result = await compareFrames(open, args)
  expect(result).toMatchObject({ projectId: 'p', revision: 3, ...args })
  expect(result.items).toHaveLength(10)
  expect(result.items[9]).toMatchObject({ id: 'lost', error: expect.stringContaining('absent') })
  expect(await readdir(join(root, 'Cache', 'Monitor'))).toHaveLength(8)
  for (const [i, item] of result.items.slice(0, 9).entries()) {
    expect(item).toMatchObject({ id: `cam${i}`, name: '侧面' })
    expect(dirname(item.file!)).toBe(join(root, 'Cache', 'Compare'))
    const png = await readFile(item.file!)
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([64, 48])
  }
  // First angle: source offset 1 + two ticks at 1× + two ticks at 2×. The second angle advances two source frames.
  expect(Math.abs((await pixel(result.items[0].file!))[2] - 127)).toBeLessThan(5)
  expect(Math.abs((await pixel(result.items[1].file!))[0] - 127)).toBeLessThan(5)
  expect(open).toEqual(saved)
})
