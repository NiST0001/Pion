import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rename, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { colorProbeFields, sourceColorFilters, videoColor } from '../../src/main/creation/color'
import { describeMedia } from '../../src/main/creation/media'
import { CreationProjects } from '../../src/main/creation/projects'
import { proxyAction, withProxies } from '../../src/main/creation/proxies'
import { livePlan, renderPlayback } from '../../src/main/creation/render'
import type { OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const width = 64, height = 32, fps = 25, sampleRate = 48000
const media = async (...args: string[]) => (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
const tags = 'color_primaries=bt709:color_trc=bt709:colorspace=bt709'

async function film(...args: string[]) {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-proxy-parity-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const open = await new CreationProjects(join(root, 'profile')).create(root, '代理')
  const cwd = dirname(open.entry.file), path = 'source.mkv'
  await media(...args, '-c:v', 'ffv1', '-c:a', 'pcm_s16le', join(cwd, path))
  const asset = { id: 'a', name: '原件', path, updatedAt: 1, tags: [], folder: '', ...await describeMedia(cwd, path) }
  open.project.assets.push(asset)
  const clip = { id: 'cut', assetId: asset.id, start: 0, offset: 0, duration: 20 }
  open.project.sequences.push({ id: 's', name: '预演', updatedAt: 1, width, height, fps, fpsDen: 1, sampleRate,
    tracks: [{ id: 'v', kind: 'video', name: '画面', start: 0, duration: 20, clips: [clip] }] })
  async function offline() {
    await proxyAction(open, 'proxies.build', { ids: [asset.id] })
    await rename(join(cwd, path), join(root, path))
    const proxy = await withProxies(open)
    const [copy] = proxy.project.assets
    expect(copy.path).toMatch(/^Cache\/Proxies\//)
    expect(copy.color).toEqual(asset.color)
    return { proxy, file: join(cwd, copy.path) }
  }
  return { open, offline }
}

async function color(file: string) {
  const { stdout } = await exec(ffprobe, ['-v', 'error', '-select_streams', 'V:0', '-of', 'json', '-show_entries', `stream=${colorProbeFields}`, file])
  return videoColor(JSON.parse(stdout).streams[0])
}

function pipe({ sources, graph }: ReturnType<typeof livePlan>['video'], ...args: string[]) {
  return media(...sources.flatMap(source => ['-i', source]), '-filter_complex', `${graph}[out]`, '-map', '[out]', ...args, '-')
}
const pixels = (open: OpenProject) => pipe(livePlan(open, 's').video, '-f', 'rawvideo')

local.each(['tv', 'pc'])('离线 %s BT.709 代理保留源标签和码值，实时及缓存预演共用一次源转换', async range => {
  const { open, offline } = await film('-f', 'lavfi', '-i', `color=0x202020:s=64x32:r=25:d=0.8,format=rgba,`
    + `drawbox=x=32:w=32:h=32:c=0xd25a22:t=fill,scale=iw:ih:out_range=${range}:out_color_matrix=bt709,`
    + `format=yuv444p,setparams=range=${range}:${tags}`, '-color_range', range)
  const original = await pixels(open)
  // 32 in BT.709 is about 48 in sRGB. Also compare the coloured patch away from its chroma edge.
  expect(Math.abs(original[0] - 48)).toBeLessThanOrEqual(2)
  const error = (frame: Buffer) => Math.max(...[16, 48].flatMap(x => [0, 1, 2].map(c => {
    const pos = (16 * width + x) * 4 + c
    return Math.abs(frame[pos] - original[pos])
  })))
  const { proxy, file } = await offline()
  expect(await color(file)).toEqual({ primaries: 'bt709', transfer: 'bt709', matrix: 'bt709', range })
  expect(error(await pixels(proxy))).toBeLessThanOrEqual(3)
  const playback = await renderPlayback(proxy, 's')
  const monitor = await color(playback.file)
  expect(monitor).toEqual({ ...open.project.assets[0].color, range: 'tv' })
  const filters = sourceColorFilters({ kind: 'video', color: monitor })
  const decoded = await media('-i', playback.file, '-vf', [...filters, 'scale=iw:ih,format=rgba'].join(','), '-f', 'rawvideo', '-')
  expect(error(decoded)).toBeLessThanOrEqual(5)
})

local('透明视频的离线代理保留覆盖率，叠黑后与原件同亮度', async () => {
  const { open, offline } = await film('-f', 'lavfi', '-i', `color=white@0.25:s=64x32:r=25:d=0.8,format=yuva444p,setparams=range=tv:${tags}`)
  const original = (await pixels(open))[0]
  expect(Math.abs(original - 64)).toBeLessThanOrEqual(2)
  const { proxy, file } = await offline()
  expect(Math.abs((await pixels(proxy))[0] - original)).toBeLessThanOrEqual(1)
  expect(await color(file)).toBeUndefined()
  expect(await proxyAction(open, 'proxies.clear', { ids: ['a'] })).toMatchObject({ bytes: 0 })
  expect(existsSync(file)).toBe(false)
})

local('画面两侧的早到和迟到声流共用原时钟，倒放短声流也对齐到样本', async () => {
  const { open, offline } = await film('-itsoffset', '0.2', '-f', 'lavfi', '-i',
    "color=black:s=64x32:r=25:d=0.6,drawbox=w=iw:h=ih:c=white:t=fill:enable='gte(n,5)'",
    '-f', 'lavfi', '-i', "aevalsrc='eq(n,2400)':s=48000:d=0.7", '-itsoffset', '0.367',
    '-f', 'lavfi', '-i', "aevalsrc='eq(n,4800)':s=48000:d=0.3", '-map', '0:v', '-map', '1:a', '-map', '2:a')
  const [seq] = open.project.sequences
  seq.tracks.push({ id: 'a', kind: 'audio', name: '原声', start: 0, duration: 20, clips: [{ ...seq.tracks[0].clips[0], id: 'sound' }] })
  async function clocks(project: OpenProject) {
    const frames = await pixels(project)
    const cut = Array.from({ length: 20 }, (_, i) => frames[i * width * height * 4]).findIndex(y => y > 128)
    async function pulse(stream: number, speed: number) {
      Object.assign(project.project.sequences[0].tracks[1].clips[0], { stream, speed })
      const pcm = await pipe(livePlan(project, 's').audio!, '-ac', '1', '-f', 'f32le')
      let peak = 0
      for (let i = 0; i < pcm.length; i += 4) if (pcm.readFloatLE(i) > pcm.readFloatLE(peak)) peak = i
      return peak / 4
    }
    return [cut, await pulse(0, 1), await pulse(1, 1), await pulse(1, -1)]
  }
  const source = await clocks(open)
  expect(source).toEqual([10, 2400, 17616 + 4800, 14400 - 4800 - 1])
  expect(await clocks((await offline()).proxy)).toEqual(source)
})
