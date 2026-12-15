import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { describeMedia, extractFrame, hoverMovie } from '../../src/main/creation/media'
import { livePlan, renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import type { Asset, OpenProject, Sequence } from '../../src/shared/creation'

const exec = promisify(execFile), ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const width = 47, height = 127
const bars = [[32, 32, 32], [128, 128, 128], [210, 90, 34], [35, 165, 210]]
const bt709 = { primaries: 'bt709', transfer: 'bt709', matrix: 'bt709', range: 'tv' }
// All chart values lie above both transfer curves' linear segments.
const srgb = bars.flat().map(v => Math.round(255 * (1.055 * ((v / 255 + 0.099) / 1.099) ** (1 / (0.45 * 2.4)) - 0.055)))

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('奇数竖幅 BT.709 色卡在 sRGB 合成，取帧、实时与缓存播放、默认与 BT.709 交付保持同色', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-color-delivery-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const media = async (...args: string[]) => (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { cwd: root, encoding: 'buffer' })).stdout
  const path = '色卡.mkv'
  await writeFile(join(root, 'bars.rgb'), Buffer.concat(bars.map(rgb => Buffer.alloc(width * 32 * 3, Buffer.from(rgb))), width * height * 3))
  await media('-f', 'rawvideo', '-s', `${width}x${height}`, '-pix_fmt', 'rgb24', '-r', '10', '-i', 'bars.rgb',
    '-vf', 'tpad=stop_mode=clone:stop=3,scale=iw:ih:out_color_matrix=bt709:out_range=tv,format=yuv444p,'
      + 'setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709', '-c:v', 'ffv1', path)
  const asset: Asset = { id: 'v', name: path, path, tags: [], folder: '', updatedAt: 1, ...await describeMedia(root, path) }
  expect(asset).toMatchObject({ kind: 'video', width, height, color: bt709 })
  const cut = { start: 0, duration: 4 }
  const sequence: Sequence = { id: 's', name: '', width, height, fps: 10, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
    tracks: [{ id: 'v', name: '', kind: 'video', ...cut, clips: [{ id: 'c', assetId: asset.id, ...cut, offset: 0, opacity: 0.75 }] }] }
  const open: OpenProject = {
    entry: { id: 'p', name: '', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: '', version: 1, revision: 1, updatedAt: 1, assets: [asset], types: [], entities: [], sequences: [sequence], jobs: [] }
  }

  // Sample patch centres away from chroma edges. Both monitor paths round to even dimensions.
  const canvas = srgb.map(v => Math.round(v * 0.75))
  async function check(label: string, input: string[], expected: number[], tolerance: number, w = width, h = height) {
    const pixels = await media(...input, '-frames:v', '1', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')
    expect(pixels, label).toHaveLength(w * h * 4)
    const actual = bars.flatMap((_, i) => {
      const at = ((32 * i + 16) * w + 24) * 4
      return [...pixels.subarray(at, at + 3)]
    })
    const error = Math.max(...actual.map((v, i) => Math.abs(v - expected[i])))
    expect.soft(error, `${label} RGB: ${actual}`).toBeLessThanOrEqual(tolerance)
  }
  await check('缩略图', ['-i', asset.thumbnail!], srgb, 3)
  await check('取帧', ['-i', await extractFrame(open, asset.id, 0.1)], srgb, 3)
  await check('素材悬停', ['-i', (await hoverMovie(open, asset))!], srgb, 3)
  await check('预览帧', ['-i', await renderPreview(open, 's', 1)], canvas, 3)
  await check('短片悬停', ['-i', (await hoverMovie(open, sequence))!], canvas, 5)
  const live = livePlan(open, 's')
  expect(live).toMatchObject({ width: 48, height: 128 })
  await check('实时合成', ['-i', live.video.sources[0], '-filter_complex', live.video.graph], canvas, 3, 48, 128)
  const playback = await renderPlayback(open, 's')
  expect(await renderPlayback(open, 's')).toEqual(playback)
  expect(await describeMedia(root, playback.file)).toMatchObject({ width: 48, height: 128, color: bt709 })
  // Decode through the native player's FFmpeg filter, independently of the import path.
  await check('缓存播放', ['-i', playback.file, '-vf', 'colorspace=all=bt709:trc=iec61966-2-1:format=yuv444p,format=rgba'], canvas, 5, 48, 128)

  await renderSequence(open, 's', '709.mp4', { colorSpace: 'bt709' })
  const master = await describeMedia(root, '709.mp4')
  expect(master).toMatchObject({ width, height, color: bt709 })
  await check('成片回读', ['-i', master.thumbnail!], canvas, 5)
  for (const options of [undefined, { colorSpace: 'default' }]) {
    const file = `${options?.colorSpace ?? 'implicit'}.mp4`
    await renderSequence(open, 's', file, options)
    expect((await describeMedia(root, file)).color).toBeUndefined()
    await check(file, ['-i', file], canvas, 5)
  }
})
