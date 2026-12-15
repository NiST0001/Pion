import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished } from 'vitest'
import { colorProbeFields, outputColor, sourceColorFilters, videoColor } from '../../src/main/creation/color'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const tagged = { pix_fmt: 'yuv420p', color_primaries: 'bt709', color_transfer: 'bt709', color_space: 'bt709', color_range: 'tv' }

it('只转换标签齐全的 BT.709 SDR 视频；原有 sRGB、HDR、透明和未标素材旁路', () => {
  for (const change of [{ color_primaries: 'bt2020' }, { color_space: 'bt470bg' }, { color_transfer: 'smpte2084' },
    { color_transfer: 'arib-std-b67' }, { color_transfer: 'iec61966-2-1' }, { color_range: undefined }, { color_range: 'unknown' },
    { pix_fmt: 'yuva420p' }, { pix_fmt: 'rgba' }, { pix_fmt: undefined }, { tags: { alpha_mode: '1' } }]) {
    expect(sourceColorFilters({ kind: 'video', color: videoColor({ ...tagged, ...change }) })).toEqual([])
  }
  expect(sourceColorFilters({ kind: 'video' })).toEqual([])
  expect(sourceColorFilters({ kind: 'image', color: videoColor(tagged) })).toEqual([])
  const size = { width: 64, height: 48 }
  for (const choice of [undefined, 'default']) expect(outputColor(choice, size, 'yuv420p')).toEqual({ filters: [], args: [] })
  expect(() => outputColor('hdr', size, 'yuv420p')).toThrow('BT.709')
})

const bars = [[0, 0, 0], [32, 32, 32], [64, 64, 64], [128, 128, 128], [255, 255, 255], [210, 90, 34], [35, 165, 210], [60, 192, 72]]
const media = async (...args: string[]) => (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout

async function chart(width: number, height: number) {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-color-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const raw = join(root, 'bars.rgb')
  await writeFile(raw, Buffer.from(Array.from({ length: width * height }, (_, i) => bars[Math.floor(i % width / 16)]).flat()))
  return { file: (name: string) => join(root, name), input: ['-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', `${width}x${height}`, '-i', raw] }
}

async function probe(file: string) {
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-of', 'json', '-show_entries', `stream=width,height,${colorProbeFields}`, file])
  const stream = JSON.parse(stdout).streams[0]
  const color = videoColor(stream)
  return { stream, color, filters: sourceColorFilters({ kind: 'video', width: stream.width, height: stream.height, color }) }
}

// Compare the centre of each patch, away from subsampled chroma edges.
async function readBars(file: string, width: number, height: number, filters: string[]) {
  const output = await media('-i', file, '-vf', [...filters, 'scale=iw:ih', 'format=rgba'].join(','), '-f', 'rawvideo', '-')
  expect(output.length).toBe(width * height * 4)
  return bars.map((_, i) => {
    const offset = (width * 8 + i * 16 + 8) * 4
    return [...output.subarray(offset, offset + 4)]
  })
}

local.each([
  ['libx264', 'yuv420p', 128, 32], ['libx264', 'yuv444p', 127, 31], ['prores_ks', 'yuv422p10le', 128, 32]
] as const)('%s %s 成片写入有限范围 BT.709，保原尺寸和转移后的实际码值，回读 sRGB 色条', async (codec, format, width, height) => {
  const { file, input } = await chart(width, height)
  const path = file(codec === 'prores_ks' ? 'chart.mov' : 'chart.mp4')
  const delivery = outputColor('bt709', { width, height }, format)
  await media(...input, '-vf', delivery.filters.join(','), '-c:v', codec, '-pix_fmt', format, ...delivery.args, path)
  const { stream, color, filters } = await probe(path)
  expect(stream).toMatchObject({ width, height, pix_fmt: format })
  expect(color).toEqual({ primaries: 'bt709', transfer: 'bt709', matrix: 'bt709', range: 'tv' })
  // 128 sRGB → 0.216 linear → 115 BT.709. Metadata alone would leave this near 128.
  const bypass = await readBars(path, width, height, [])
  expect(Math.abs(bypass[3][0] - 115)).toBeLessThanOrEqual(4)
  const decoded = await readBars(path, width, height, filters)
  const errors = bars.flatMap((bar, i) => bar.map((code, c) => Math.abs(decoded[i][c] - code)))
  expect(Math.max(...errors)).toBeLessThanOrEqual(5)
})

local('全范围 BT.709 按实际码值提亮暗部，带透明度的 YUV 保留原覆盖率', async () => {
  const { file, input } = await chart(128, 32)
  const tags = 'setparams=range=pc:color_primaries=bt709:color_trc=bt709:colorspace=bt709'
  const full = file('full.mkv'), alpha = file('alpha.mkv')
  const encode = ['-frames:v', '1', '-c:v', 'ffv1', '-color_range', 'pc']
  await media(...input, '-vf', `scale=iw:ih:out_color_matrix=bt709:out_range=pc,format=yuv444p,${tags}`, ...encode, full)
  const { color, filters } = await probe(full)
  expect(color?.range).toBe('pc')
  const decoded = await readBars(full, 128, 32, filters)
  expect(Math.abs(decoded[1][0] - 48)).toBeLessThanOrEqual(2)
  expect(Math.abs(decoded[3][0] - 140)).toBeLessThanOrEqual(2)
  await media('-f', 'lavfi', '-i', `color=white@0.25:s=128x32,format=yuva444p,${tags}`, ...encode, alpha)
  const transparent = await probe(alpha)
  expect(transparent.stream).toMatchObject({ ...tagged, color_range: 'pc', pix_fmt: 'yuva444p' })
  expect(transparent.filters).toEqual([])
  const pixels = await readBars(alpha, 128, 32, transparent.filters)
  expect(Math.abs(pixels[0][3] - 64)).toBeLessThanOrEqual(1)
})
