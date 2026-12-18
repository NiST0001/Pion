import { createHash, randomUUID } from 'node:crypto'
import { mkdir, rename, rm, stat } from 'node:fs/promises'
import { basename, dirname, extname, resolve } from 'node:path'
import type { Asset, Clip, MediaKind, OpenProject, Sequence } from '../../shared/creation'
import { writeAtomicJson } from '../atomic-json-file'
import { CommandRunner } from '../command-runner'
import { activeLutId, mediaBatch, type ItemProgress } from './assets'
import { previewFile, projectView, readPreviews } from './library'
import { localFrames } from './lanes'
import { compose, trackClips } from './compositions'
import { mapAnimation } from './effects'
import { sliceFades } from './fades'
import { animationClock, clockPins, retimeRange } from './retime'
import { colorProbeFields, decoderArgs, sourceColorFilters, videoColor, videoDecoder, type ColorStream } from './color'
import { framesToSeconds, secondsToFrames } from './timeline'

const runner = new CommandRunner()
const WAVE_BINS = 256
const extensions: Record<MediaKind, string[]> = {
  image: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'tif', 'tiff', 'ico', 'svg', 'avif', 'heic', 'heif', 'exr'],
  video: ['mp4', 'mov', 'm4v', 'mkv', 'webm', 'avi', 'mpg', 'mpeg', 'ts', 'mts', 'm2ts', 'flv', 'wmv', '3gp', 'ogv'],
  audio: ['wav', 'mp3', 'm4a', 'aac', 'flac', 'ogg', 'oga', 'opus', 'aif', 'aiff', 'wma', 'ac3']
}

type Media = Partial<Asset> & { kind: MediaKind }
interface Stream extends ColorStream {
  codec_type: string; disposition?: { attached_pic: number }; duration?: string; sample_rate?: string
  width?: number; height?: number; avg_frame_rate?: string; r_frame_rate?: string
  side_data_list?: { rotation?: number }[]
}
interface Probe { streams: Stream[]; format: { format_name: string; duration?: string } }

async function run(tool: 'ffprobe' | 'ffmpeg', source: string, args: string[], seconds?: number, decoder?: Asset['videoDecoder']) {
  const executable = tool === 'ffprobe' ? process.env.PION_CREATION_FFPROBE || '/usr/bin/ffprobe'
    : process.env.PION_CREATION_FFMPEG || '/usr/bin/ffmpeg'
  const input = ['-v', 'error', '-protocol_whitelist', 'file,pipe']
  if (tool === 'ffmpeg') input.push('-nostdin', ...decoderArgs(decoder))
  if (seconds !== undefined) input.push('-ss', seconds.toFixed(6))
  let output = ''
  const result = await runner.run(randomUUID(), {
    executable, cwd: dirname(source), inheritEnv: false, env: { LC_ALL: 'C' },
    args: [...input, '-i', `file:${source}`, ...args]
  }, chunk => { if (chunk.stream === 'stdout') output += chunk.text })
  if (result.spawnNotExecuted) return undefined
  if (result.spawnError || result.exitCode !== 0) throw new Error(`${tool} 处理失败：${basename(source)}`)
  return output
}

function positive(value: unknown): number | undefined {
  const number = Number(value)
  return Number.isFinite(number) && number > 0 ? number : undefined
}

function rate(value?: string) {
  const [numerator, denominator = 1] = (value ?? '').split('/').map(Number)
  return positive(numerator / denominator)
}

// A thumbnail and a full-size timeline still have distinct cache keys, including at t=0.
async function frame(root: string, path: string, media: Media, seconds?: number): Promise<string> {
  const source = resolve(root, path)
  const filters = sourceColorFilters(media)
  const { size, mtimeMs } = await stat(source)
  const stamp = [path, size, mtimeMs, seconds, filters, ...decoderArgs(media.videoDecoder)]
  const key = createHash('sha256').update(JSON.stringify(stamp)).digest('hex')
  const relative = `Cache/${key}.png`
  const output = resolve(root, relative)
  if ((await stat(output).catch(() => undefined))?.size) return relative
  await mkdir(dirname(output), { recursive: true })
  const args = ['-map', '0:V:0', '-frames:v', '1', '-abort_on', 'empty_output']
  if (seconds === undefined) filters.push("scale='min(384,iw)':'min(384,ih)':force_original_aspect_ratio=decrease")
  if (filters.length) args.push('-vf', filters.join(','))
  args.push('-f', 'image2', '-update', '1', '-atomic_writing', '1', '-y', `file:${output}`)
  if (await run('ffmpeg', source, args, seconds, media.videoDecoder) === undefined) throw new Error('提取画面需要本机 FFmpeg')
  return relative
}

const HOVER_SECONDS = 2.5
const HOVER_SIZE = 320

// Start at the first visible picture, preserving clip in-points and the editor's bottom-to-top order.
function opening(sequence: Sequence) {
  const layers = sequence.tracks.toReversed().flatMap<Clip>(track => {
    if (track.hidden || track.kind === 'audio' || track.kind === 'aiAudio') return []
    return trackClips(localFrames(track))
  })
  if (!layers.length) return
  return { layers, shot: layers.reduce((a, b) => b.start <= a.start ? b : a) }
}

// The poster uses the saved edit, independent of the current playhead and of provider submissions.
export async function videoPoster(open: OpenProject, sequence: Sequence): Promise<string | null> {
  const cover = sequence.coverId && open.project.assets.find(a => a.id === sequence.coverId)
  if (cover && cover.kind !== 'audio') {
    const root = dirname(open.entry.file)
    const source = resolve(root, cover.path)
    const cached = cover.thumbnail && resolve(root, cover.thumbnail)
    if (cached && cached !== source && (await stat(cached).catch(() => undefined))?.size) return cached
    const file = await frame(root, cover.path, cover).catch(() => undefined)
    if (file) return resolve(root, file)
    if (cover.kind === 'image' && (await stat(source).catch(() => undefined))?.size) return source
  }
  const cut = compose(open.project, sequence)
  const shot = opening(cut)?.shot
  if (!shot) return null
  // Skip leading gaps and sample inside the opening shot rather than its fade boundary.
  const at = shot.start + Math.min(Math.floor(shot.duration / 2), secondsToFrames(cut, 0.5))
  const { renderPoster } = await import('./render')
  return renderPoster(open, cut, at)
}

function excerpt(sequence: Sequence): Sequence | undefined {
  const picture = opening(sequence)
  if (!picture) return
  const { layers, shot: { start: first } } = picture
  const duration = Math.max(1, secondsToFrames(sequence, HOVER_SECONDS))
  const scale = Math.min(1, HOVER_SIZE / Math.max(sequence.width, sequence.height))
  const scaled = (n: number) => Math.max(1, Math.round(n * scale))
  const clips = layers.filter(clip => clip.start < first + duration).map(clip => {
    const start = clip.start - first
    const length = Math.min(clip.duration, duration - start)
    const timing = retimeRange(clip, 0, length)
    return { ...clip, ...timing, ...animationClock(clip, timing.offset, 0), ...sliceFades(clip, 0, length), start,
      animation: clip.animation && mapAnimation(clip.animation, 1, scale),
      x: (clip.x ?? 0) * scale, y: (clip.y ?? 0) * scale }
  })
  return { ...sequence, width: scaled(sequence.width), height: scaled(sequence.height),
    tracks: [{ id: 'hover', name: '', kind: 'video', start: 0, duration, clips }] }
}

// The cache belongs to the project, never its manifest. A single plain clip can seek straight to its in-point.
export async function hoverMovie(open: OpenProject, target: Asset | Sequence): Promise<string | null> {
  const root = dirname(open.entry.file)
  const cut = 'tracks' in target ? excerpt(compose(open.project, target)) : undefined
  if (!cut && 'tracks' in target) return null
  const clips = cut?.tracks[0].clips ?? []
  const ids = new Set(cut ? [] : [target.id])
  for (const clip of clips) {
    ids.add(clip.assetId)
    const lutId = activeLutId(clip)
    if (lutId) ids.add(lutId)
  }
  const sources = open.project.assets.filter(asset => ids.has(asset.id))
  const stamps = await Promise.all(sources.map(async asset => {
    const { size, mtimeMs } = await stat(resolve(root, asset.path))
    return [asset.id, asset.path, size, mtimeMs, sourceColorFilters(asset), ...decoderArgs(asset.videoDecoder)]
  }))
  const clip = clips[0]
  const direct = !cut || (clips.length === 1 && sources[0]?.kind === 'video' && !clip.x && !clip.y && !clip.rotation
    && !clip.fadeIn && !clip.fadeOut && (clip.opacity ?? 1) === 1 && (clip.scale ?? 1) === 1
    && !clip.transition && !clip.speed && !clip.speedKeys?.length && !clip.animation && !clip.effects?.length
    && (!clip.grade || clip.grade.enabled === false) && !clip.mask && !clip.key
    && (clip.blend ?? 'normal') === 'normal' && !cut.captions?.length)
  const offset = cut && direct ? framesToSeconds(cut, clip.offset) : 0
  const seconds = cut && direct ? Math.min(HOVER_SECONDS, framesToSeconds(cut, clip.duration)) : HOVER_SECONDS
  // An unedited opening shot and the corresponding asset share one file.
  const composition = cut && !direct ? [cut.width, cut.height, cut.fps, cut.fpsDen, clips, cut.captions] : null
  const key = createHash('sha256').update(JSON.stringify(['hover-v1', composition, offset, seconds, stamps])).digest('hex')
  const cache = resolve(root, 'Cache', 'Hover')
  const file = resolve(cache, `${key}.gif`)
  if ((await stat(file).catch(() => undefined))?.size) return file
  await mkdir(cache, { recursive: true })
  const temp = resolve(cache, randomUUID())
  const source = direct ? resolve(root, sources[0].path) : `${temp}.mp4`
  try {
    if (cut && !direct) {
      const { renderSequence } = await import('./render')
      await renderSequence({ ...open, project: { ...open.project, sequences: [cut] } }, cut.id, source)
    }
    // Trim before palette generation so the decoder stops after the excerpt even on a long source.
    const color = direct ? sourceColorFilters(sources[0]) : []
    const filters = [...color, `setpts=PTS-STARTPTS,trim=duration=${seconds.toFixed(6)},fps=10:round=up,`].join(',')
      + `scale='min(${HOVER_SIZE},iw)':'min(${HOVER_SIZE},ih)':force_original_aspect_ratio=decrease,`
      + 'split[p][v];[p]palettegen[palette];[v][palette]paletteuse=dither=bayer'
    const args = ['-map', '0:V:0', '-an', '-vf', filters, '-abort_on', 'empty_output', '-f', 'gif', `file:${temp}`]
    const decoder = direct ? sources[0].videoDecoder : undefined
    if (await run('ffmpeg', source, args, offset || undefined, decoder) === undefined) throw new Error('动态预览需要本机 FFmpeg')
    await rename(temp, file)
    return file
  } catch (error) {
    await rm(temp, { force: true })
    throw error
  } finally {
    if (!direct) await rm(source, { force: true })
  }
}

// Keep the PCM in FFmpeg. Report the loudest channel per time slice, including silent slices.
async function waveform(source: string, tracks: Stream[], stream: number, video: boolean, duration?: number) {
  const audio = tracks[stream]
  const interval = duration ? duration / WAVE_BINS : 0.25
  const samplesPerBin = (positive(audio.sample_rate) ?? 48000) * interval
  const samples = Math.max(1, Math.floor(samplesPerBin))
  // Match audioRetime: fill a late stream's leading silence on the common container clock.
  const filter = `aresample=first_pts=0:min_comp=0,asetnsamples=n=${samples}:p=0,`
    + 'astats=metadata=1:reset=1:measure_overall=Peak_level:measure_perchannel=none,'
    + 'ametadata=print:key=lavfi.astats.Overall.Peak_level:file=-'
  const pin = `0:a:${stream}`
  const unused = clockPins(source, 0, video, tracks.length)
  unused.delete(pin)
  const graph = Array.from(unused, ([key, sink]) => `[${key}]${sink}`)
  graph.push(`[${pin}]${filter}[peaks]`)
  const output = await run('ffmpeg', source, ['-filter_complex', graph.join(';'), '-map', '[peaks]', '-f', 'null', '-'])
  const peaks = Array.from((output ?? '').matchAll(/Peak_level=(-inf|[-.\d]+)/g),
    match => match[1] === '-inf' ? 0 : Math.min(1, 10 ** (Number(match[1]) / 20)))
  if (!peaks.length) return null
  // Round each absolute boundary once. Rounding the bin width instead drifts at different sample rates.
  const stride = duration ? samplesPerBin / samples : Math.max(1, peaks.length / WAVE_BINS)
  const bins: number[] = []
  for (let i = 0; i < WAVE_BINS; i++) {
    const start = Math.round(i * stride)
    if (start >= peaks.length) break
    const end = i + 1 === WAVE_BINS ? peaks.length : Math.min(peaks.length, Math.round((i + 1) * stride))
    let peak = peaks[start]
    for (let j = start + 1; j < end; j++) peak = Math.max(peak, peaks[j])
    bins.push(peak)
  }
  return bins
}

async function probe(source: string): Promise<Probe | undefined> {
  const output = await run('ffprobe', source, ['-of', 'json', '-show_entries',
    `format=format_name,duration:stream=codec_type,width,height,duration,sample_rate,avg_frame_rate,r_frame_rate,${colorProbeFields}`
      + ':stream_disposition=attached_pic:stream_side_data=rotation'])
  if (output !== undefined) return JSON.parse(output)
}

export async function describeMedia(root: string, relativePath: string): Promise<Media> {
  const source = resolve(root, relativePath)
  const ext = extname(source).slice(1).toLowerCase()
  const info = await probe(source)
  if (!info) {
    const kind = (Object.keys(extensions) as MediaKind[]).find(key => extensions[key].includes(ext))
    if (!kind) throw new Error(`缺少 ffprobe，无法识别素材：${basename(source)}`)
    return { kind }
  }
  const { streams, format } = info
  const video = streams.find(stream => stream.codec_type === 'video' && !stream.disposition?.attached_pic)
  const audio = streams.filter(stream => stream.codec_type === 'audio')
  if (!video && !audio.length) throw new Error(`未找到音视频流：${basename(source)}`)
  const image = extensions.image.includes(ext) || /_pipe$|^image2|^(gif|apng|ico)$/.test(format.format_name)
  const kind = !video ? 'audio' : image && !audio.length ? 'image' : 'video'
  const media: Media = { kind, audioStreams: audio.length }
  if (kind !== 'image') media.duration = positive(format.duration) ?? positive(video?.duration) ?? positive(audio[0]?.duration)
  if (video) {
    // FFmpeg applies the display matrix before filtering. Match its axes without rotating the clip again.
    const rotation = video.side_data_list?.find(item => item.rotation !== undefined)?.rotation ?? 0
    const swap = Math.abs(rotation % 180) === 90
    media.width = swap ? video.height : video.width
    media.height = swap ? video.width : video.height
    if (kind === 'video') {
      media.fps = rate(video.avg_frame_rate) ?? rate(video.r_frame_rate)
      media.color = videoColor(video)
      media.videoDecoder = videoDecoder(video)
    }
    media.thumbnail = await frame(root, relativePath, media).catch(() => undefined)
  }
  if (audio.length) {
    media.waveforms = []
    for (const index of audio.keys()) {
      media.waveforms.push(await waveform(source, audio, index, !!video, media.duration).catch(() => null))
    }
    media.waveform = media.waveforms[0] ?? undefined
  }
  return media
}

// Packages omit derived media. Repair only requested gaps; keep the document and its history untouched.
export async function rebuildPreviews(open: OpenProject, ids?: string[], progress?: ItemProgress): Promise<OpenProject> {
  const root = dirname(open.entry.file)
  const selected = ids && new Set(ids)
  const previews = readPreviews(open.entry)
  let changed = false
  const items = selected ? open.project.assets.filter(asset => selected.has(asset.id)) : open.project.assets
  for (const asset of mediaBatch(items, progress)) {
    const source = resolve(root, asset.path)
    const key = asset.previewKey ?? asset.path
    const cached = previews[key]
    const thumbnail = resolve(root, cached?.thumbnail || asset.thumbnail || asset.path)
    const picture = asset.kind !== 'audio' && (thumbnail === source || !(await stat(thumbnail).catch(() => undefined))?.size)
    const count = asset.audioStreams ?? (cached?.waveforms?.length || asset.waveforms?.length || 1)
    const waveforms = Array.from({ length: count }, (_, index) => {
      const peaks = cached?.waveforms?.[index] ?? asset.waveforms?.[index]
      if (peaks?.length) return peaks
      return index === 0 ? cached?.waveform ?? asset.waveform ?? null : null
    })
    const sound = asset.kind !== 'image' && waveforms.some(peaks => !peaks?.length)
    if (!picture && !sound) continue
    if (!(await stat(source).catch(() => undefined))?.isFile()) continue
    if (picture) {
      const file = await frame(root, asset.path, asset)
      previews[key] = { ...cached, thumbnail: file }
      changed = true
    }
    if (sound) {
      const info = await probe(source)
      if (!info) throw new Error('重建波形需要本机 ffprobe')
      const audio = info.streams.filter(stream => stream.codec_type === 'audio')
      if (!audio.length) continue
      const duration = asset.duration ?? positive(info.format.duration) ?? positive(audio[0].duration)
      for (const index of audio.keys()) {
        if (waveforms[index]?.length) continue
        const peaks = await waveform(source, audio, index, asset.kind === 'video', duration)
        if (!peaks) throw new Error(`请检查本机 FFmpeg 和音频流：${asset.name} · ${index + 1}`)
        waveforms[index] = peaks
      }
      previews[key] = { ...previews[key], waveforms, waveform: waveforms[0] ?? undefined }
      changed = true
    }
  }
  if (changed) await writeAtomicJson(previewFile(open.entry), previews)
  return projectView(open, previews)
}

export async function extractFrame(open: OpenProject, assetId: string, seconds: number): Promise<string> {
  const asset = open.project.assets.find(item => item.id === assetId)
  if (asset?.kind !== 'video') throw new Error('请选择视频素材')
  if (!Number.isFinite(seconds) || seconds < 0) throw new Error('取帧时间无效')
  const root = dirname(open.entry.file)
  return resolve(root, await frame(root, asset.path, asset, seconds))
}
