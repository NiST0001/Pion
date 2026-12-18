import { createHash, randomUUID } from 'node:crypto'
import { mkdir, readdir, rename, rm, stat } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import type { Asset, OpenProject } from '../../shared/creation'
import { CommandRunner } from '../command-runner'
import { applyAssetEdit, mediaBatch, type ItemProgress } from './assets'
import { alphaTagged, colorProbeFields, decoderArgs, videoDecoder, type ColorStream } from './color'

const runner = new CommandRunner()
const folder = 'Cache/Proxies'
const hash = (...values: unknown[]) => createHash('sha256').update(JSON.stringify(values)).digest('hex')
// Relinking retains the ID but changes the original's path. Undo can use the earlier proxy again.
const keyFor = (asset: Asset) => hash('proxy-v1', asset.id, asset.path)

async function cacheFiles(root: string) {
  const cache = resolve(root, folder)
  const names = await readdir(cache).catch(error => {
    if (error.code !== 'ENOENT') throw error
    return []
  })
  return names.filter(name => /^[a-f0-9]{64}-[a-f0-9]{64}\.(?:mp4|mov)$/.test(name))
    .map(name => ({ key: name.slice(0, 64), path: `${folder}/${name}` }))
}

async function inspect(open: OpenProject, playback = false) {
  const root = dirname(open.entry.file)
  const files = await Promise.all((await cacheFiles(root)).map(async file => {
    const { size, mtimeMs } = await stat(resolve(root, file.path))
    return { ...file, bytes: size, mtimeMs }
  }))
  const exact = new Map(files.map(file => [file.path.slice(0, -4), file]))
  const latest = new Map<string, typeof files[number]>()
  for (const file of files) {
    if (file.bytes && file.mtimeMs > (latest.get(file.key)?.mtimeMs ?? -Infinity)) latest.set(file.key, file)
  }
  const items = await Promise.all(open.project.assets.map(async asset => {
    const key = asset.kind === 'video' ? keyFor(asset) : undefined
    if (playback && (!key || !latest.has(key))) return { asset }
    const source = await stat(resolve(root, asset.path)).catch(() => undefined)
    // Version the recipe with the stamp so an offline project can still use its last v1 copy.
    const target = key && source?.isFile()
      ? `${folder}/${key}-${hash('v2', source.size, source.mtimeMs, source.ctimeMs, source.ino, ...decoderArgs(asset.videoDecoder))}` : undefined
    // A missing original can still play from its last local proxy. Online media must match the source stamp.
    const proxy = target ? exact.get(target) : key ? latest.get(key) : undefined
    return { asset, offline: !source?.isFile(), target, proxy: proxy?.bytes ? proxy : undefined }
  }))
  return { items, bytes: files.reduce((sum, file) => sum + file.bytes, 0) }
}

// Older assets lack a decoder hint. Probe ambiguous originals only when building a proxy.
async function alphaInput(root: string, source: string, asset: Asset) {
  if (asset.videoDecoder) return { alpha: true, decoder: asset.videoDecoder }
  if (asset.color) return { alpha: false }
  let output = ''
  const result = await runner.run(randomUUID(), {
    executable: process.env.PION_CREATION_FFPROBE || '/usr/bin/ffprobe', cwd: root, inheritEnv: false, env: { LC_ALL: 'C' },
    args: ['-v', 'error', '-protocol_whitelist', 'file', '-i', source, '-select_streams', 'V:0', '-of', 'json',
      '-show_entries', `stream=${colorProbeFields}:pixel_format=name:pixel_format_flags=alpha`]
  }, chunk => { if (chunk.stream === 'stdout') output += chunk.text })
  if (result.exitCode !== 0) return { alpha: false }
  const { streams, pixel_formats }: {
    streams: ColorStream[]; pixel_formats: { name: string; flags: { alpha: number } }[]
  } = JSON.parse(output)
  const [stream] = streams
  if (!stream) return { alpha: false }
  const alpha = alphaTagged(stream) || pixel_formats.some(format => format.name === stream.pix_fmt && format.flags.alpha === 1)
  return { alpha, decoder: videoDecoder(stream) }
}

async function build(root: string, asset: Asset, target: string) {
  const source = `file:${resolve(root, asset.path)}`
  const { alpha, decoder } = await alphaInput(root, source, asset)
  const container = alpha ? 'mov' : 'mp4'
  // Keep source transfer and range. The timeline converts each opaque layer once.
  const scale = "scale='min(960,iw)':'min(960,ih)':force_original_aspect_ratio=decrease" + (alpha ? '' : ':force_divisible_by=2')
  const video = alpha ? ['-c:v', 'png', '-pix_fmt', 'rgba', '-compression_level:v', '1']
    : ['-c:v', 'libx264', '-preset', 'veryfast', '-g', '12', '-pix_fmt', 'yuv420p']
  const cache = resolve(root, folder)
  await mkdir(cache, { recursive: true })
  const temp = resolve(cache, `${randomUUID()}.tmp`)
  try {
    const result = await runner.run(randomUUID(), {
      executable: process.env.PION_CREATION_FFMPEG || '/usr/bin/ffmpeg', cwd: root, inheritEnv: false, env: { LC_ALL: 'C' },
      args: ['-nostdin', '-v', 'error', '-protocol_whitelist', 'file', ...decoderArgs(decoder), '-i', source,
        '-map', '0:V:0', '-map', '0:a?', '-vf', scale, '-fps_mode', 'passthrough', '-enc_time_base:v', 'demux', ...video,
        // Start every AAC track at the common origin so the muxer can trim its encoder padding, even on late tracks.
        '-af', 'aresample=first_pts=0:min_comp=0', '-c:a', 'aac', '-abort_on', 'empty_output', '-f', container, `file:${temp}`]
    }, () => {})
    if (result.spawnNotExecuted) throw new Error('生成代理需要本机 FFmpeg')
    if (result.spawnError || result.exitCode !== 0) throw new Error(`生成代理失败：${asset.name}`)
    await rename(temp, resolve(root, `${target}.${container}`))
  } catch (error) {
    await rm(temp, { force: true })
    throw error
  }
}

export async function withProxies(open: OpenProject): Promise<OpenProject> {
  const { items } = await inspect(open, true)
  const assets = items.map(({ asset, proxy }) => proxy ? { ...asset, path: proxy.path, videoDecoder: undefined } : asset)
  return { ...open, project: { ...open.project, assets } }
}

export async function proxyAction(open: OpenProject, op: 'proxies.list' | 'proxies.build' | 'proxies.clear' | 'proxies.relink',
  args: Record<string, unknown>, progress?: ItemProgress): Promise<unknown> {
  const { project } = open
  const root = dirname(open.entry.file)
  if (op === 'proxies.relink') {
    if (!Array.isArray(args.links) || !args.links.length) throw new Error('请选择重连素材和新文件')
    // The caller publishes this draft as one edit. Discard copies staged before a later failed link.
    const draft = { ...structuredClone(project), assets: project.assets.slice() }
    try {
      for (const link of mediaBatch(args.links, progress)) await applyAssetEdit({ ...open, project: draft }, 'assets.relink', link)
    } catch (error) {
      await Promise.allSettled(draft.assets.filter((asset, i) => asset !== project.assets[i]).map(asset => rm(resolve(root, asset.path))))
      throw error
    }
    Object.assign(project, draft)
    return
  }
  const ids = Array.isArray(args.ids) ? new Set(args.ids) : undefined
  if (op === 'proxies.clear') {
    const selected = ids && new Set(project.assets.filter(asset => ids.has(asset.id)).map(keyFor))
    const pending = (await cacheFiles(root)).filter(file => !selected || selected.has(file.key))
    for (const file of mediaBatch(pending, progress)) await rm(resolve(root, file.path))
  } else if (op === 'proxies.build') {
    if (!ids?.size) throw new Error('请选择视频素材')
    const pending = (await inspect(open)).items.filter(item => item.target && !item.proxy && ids.has(item.asset.id))
    for (const { asset, target } of mediaBatch(pending, progress)) await build(root, asset, target!)
  }
  const { items, bytes } = await inspect(open)
  return { projectId: project.id, revision: project.revision, bytes,
    items: items.map(({ asset, offline, proxy }) => ({ id: asset.id, offline, ready: !!proxy, bytes: proxy?.bytes ?? 0 })) }
}
