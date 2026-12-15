import { rename } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { expect, it } from 'vitest'
import { hasMediaTools, mediaRoot, media } from '../fixtures'
import { importAssets } from '../../../../src/main/creation/assets'
import { decoderArgs, videoDecoder } from '../../../../src/main/creation/color'
import { extractFrame, hoverMovie } from '../../../../src/main/creation/media'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { proxyAction, withProxies } from '../../../../src/main/creation/proxies'
import { livePlan, renderPreview } from '../../../../src/main/creation/render'

const local = it.runIf(hasMediaTools)
const pixel = async (file: string) => (await media('-i', file, '-frames:v', '1', '-pix_fmt', 'rgba', '-f', 'rawvideo', '-')).subarray(0, 4)

it('只为明确标记透明的 VP8 和 VP9 指定 libvpx 输入解码器', () => {
  expect(videoDecoder({ codec_name: 'vp8', tags: { ALPHA_MODE: '1' } })).toBe('libvpx')
  expect(videoDecoder({ codec_name: 'vp9', alpha_mode: 'straight' })).toBe('libvpx-vp9')
  expect(videoDecoder({ codec_name: 'vp9', tags: { alpha_mode: '0' } })).toBeUndefined()
  expect(videoDecoder({ codec_name: 'h264', tags: { alpha_mode: '1' } })).toBeUndefined()
  expect(decoderArgs(undefined)).toEqual([])
  expect(decoderArgs(JSON.parse('"vp9"'))).toEqual([])
})

local.each(['libvpx-vp9', 'libvpx'])('%s WebM 缩略、取帧、悬停和离线代理保留透明；原件与代理叠蓝一致', async codec => {
  const root = await mediaRoot('oneiron-webm-')
  const open = await new CreationProjects(join(root, 'profile')).create(root, '透明')
  const cwd = dirname(open.entry.file)
  async function sample(name: string, color: string, format: string) {
    const file = join(root, `${name}.webm`)
    await media('-f', 'lavfi', '-i', `color=${color}:s=64x32:r=10:d=0.4,format=${format},`
      + 'setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709', '-c:v', codec, '-auto-alt-ref', '0', file)
    return file
  }
  const [overlay, base] = await importAssets(open, [await sample('层', 'white@0.25', 'yuva420p'), await sample('底', 'blue', 'yuv420p')])
  expect(overlay.videoDecoder).toBe(codec)
  expect(overlay.color).toBeUndefined()
  expect(base.videoDecoder).toBeUndefined()
  expect(base.color?.transfer).toBe('bt709')
  expect((await pixel(join(cwd, base.thumbnail!)))[3]).toBe(255)
  for (const file of [join(cwd, overlay.thumbnail!), await extractFrame(open, overlay.id, 0.1)]) {
    expect(Math.abs((await pixel(file))[3] - 64)).toBeLessThanOrEqual(2)
  }
  // GIF retains binary transparency only.
  expect((await pixel((await hoverMovie(open, overlay))!))[3]).toBe(0)

  open.project.sequences.push({ id: 's', name: '', width: 64, height: 32, fps: 10, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
    tracks: [overlay, base].map(({ id }) => ({ id, name: '', kind: 'video', start: 0, duration: 4,
      clips: [{ id, assetId: id, start: 0, offset: 0, duration: 4 }] })) })
  const original = await pixel(await renderPreview(open, 's', 1))
  const { video } = livePlan(open, 's')
  expect(video.decoders?.[video.sources.indexOf(join(cwd, overlay.path))]).toBe(codec)
  const legacy = { ...overlay, id: 'legacy', videoDecoder: undefined }
  open.project.assets.push(legacy)
  await proxyAction(open, 'proxies.build', { ids: [overlay.id, legacy.id] })
  await rename(join(cwd, overlay.path), join(root, 'offline.webm'))
  const offline = await withProxies(open)
  const [copy, , rebuilt] = offline.project.assets
  for (const asset of [copy, rebuilt]) {
    expect(asset.path).toMatch(/\.mov$/)
    expect(asset.videoDecoder).toBeUndefined()
    expect(Math.abs((await pixel(join(cwd, asset.path)))[3] - 64)).toBeLessThanOrEqual(2)
  }
  expect(overlay.videoDecoder).toBe(codec)
  const proxy = await pixel(await renderPreview(offline, 's', 1))
  expect(Math.abs(proxy[0] - 64)).toBeLessThanOrEqual(2)
  expect(proxy[2]).toBeGreaterThan(220)
  expect(Math.max(...Array.from(proxy, (code, i) => Math.abs(code - original[i])))).toBeLessThanOrEqual(1)
})
