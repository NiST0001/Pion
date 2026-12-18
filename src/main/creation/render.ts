import { createHash, randomUUID } from 'node:crypto'
import { mkdir, readdir, rename, rm, stat } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import type { Asset, Clip, OpenProject, Sequence, Track } from '../../shared/creation'
import { CommandRunner } from '../command-runner'
import { activeLutId, isHaldLut } from './assets'
import { captionFilters } from './captions'
import { animated, compositeFilter, effectFilters, hasAnimatedEffects, transitionFilters, transitionX } from './effects'
import { fadeClock } from './fades'
import { mixAudio } from './mix'
import { clockPins, retimeRange, videoRetime } from './retime'
import { decoderArgs, outputColor, sourceColorFilters } from './color'
import { localFrames, sources } from './lanes'
import { compose, trackClips } from './compositions'
import { framesToSeconds, secondsToFrames } from './timeline'

const runner = new CommandRunner()

function sequenceFor(open: OpenProject, id: string): Sequence {
  const sequence = open.project.sequences.find(item => item.id === id)
  if (!sequence) throw new Error('找不到要导出的视频')
  return sequence
}

function timeline(sequence: Sequence, frame?: number) {
  const video: Clip[] = [], audio: Clip[] = []
  const isAudio = (track: Track) => track.kind === 'audio' || track.kind === 'aiAudio'
  const solo = sequence.tracks.some(track => isAudio(track) && track.solo)
  let length = 0
  // Overlay the top row last. Muting a sound or hiding a layer keeps the cut's timing.
  for (const track of sequence.tracks.toReversed()) {
    if (!track.clips.length || track.generations?.length) length = Math.max(length, track.start + track.duration)
    for (const clip of trackClips(track)) {
      length = Math.max(length, clip.start + clip.duration)
      if (isAudio(track)) {
        if (frame === undefined && !track.muted && (!solo || track.solo)) audio.push(clip)
      } else if (!track.hidden && (frame === undefined || (clip.start <= frame && frame < clip.start + clip.duration))) {
        video.push(clip)
      }
    }
  }
  if (!length) throw new Error('时间线为空')
  if (frame !== undefined && (!Number.isSafeInteger(frame) || frame < 0 || frame >= length)) throw new Error('预览帧超出时间线')
  return { video, audio, length: frame === undefined ? length : 1 }
}

const exportCodecs = ['libx264', 'libx265', 'mpeg4', 'prores_ks']

function exportSettings(sequence: Sequence, length: number, options: Record<string, unknown>) {
  const { start = 0, end = length, width = sequence.width, height = sequence.height,
    fps = sequence.fps, fpsDen = options.fps === undefined ? sequence.fpsDen : 1, codec = 'libx264' } = options
  const integer = (value: unknown): value is number => typeof value === 'number' && Number.isSafeInteger(value)
  if (!integer(start) || !integer(end) || start < 0 || end <= start || end > length) {
    throw new Error(`导出区间请填写整数帧：0 ≤ 入点 < 出点 ≤ ${length}`)
  }
  if (!integer(width) || !integer(height) || width < 1 || height < 1) throw new Error('导出宽高须为正整数')
  if (!integer(fps) || !integer(fpsDen) || fps < 1 || fpsDen < 1) throw new Error('导出帧率的分子与分母须为正整数')
  if (typeof codec !== 'string' || !exportCodecs.includes(codec)) throw new Error(`导出编码可选：${exportCodecs.join('、')}`)
  return { start, end, width, height, fps, fpsDen, codec }
}

function layerFilters(sequence: Sequence, clip: Clip, asset: Asset, index: number, first: number, frame?: number, lut?: number): string[] {
  const image = asset.kind === 'image'
  const { fps, fpsDen, width, height } = sequence
  const { start, duration, rotation } = clip
  const scale = clip.animation?.scale?.length ? 1 : clip.scale ?? 1
  const local = Math.max(0, (frame ?? first) - start)
  const opacity = animated(clip, 'opacity', frame === undefined ? `round(T*${fps}/${fpsDen})` : local)
  const count = frame === undefined ? duration - local : 1
  // Resample before trimming, including after a keyframe seek, to retain the export clock for VFR.
  const layer = image ? ['trim=end_frame=1'] : videoRetime(sequence, clip, index, frame === undefined ? undefined : local)
  if (!image && frame === undefined && local) layer.push(`trim=start_frame=${local}`)
  layer.push(...sourceColorFilters(asset))
  // Fit the displayed aspect ratio, including sources with non-square pixels.
  const w = width * scale, h = height * scale
  layer.push(`scale='max(1,round(min(${w},${h}*dar)))':'max(1,round(min(${h},${w}/dar)))'`, 'setsar=1', 'format=rgba')
  const hold = image ? [`tpad=stop_mode=clone:stop=${count - 1}`, `settb=${fpsDen}/${fps}`] : []
  const animateStill = image && (hasAnimatedEffects(clip) || !!clip.animation?.rotation?.length)
  if (animateStill) layer.push(...hold)
  layer.push(...effectFilters(clip, index, local, frame !== undefined))
  if (lut !== undefined) {
    // Keep the layer's straight RGBA and rational clock. Only the table repeats, not the picture.
    const timebase = `settb=${fpsDen}/${fps}`
    layer.push(`${timebase}[graded${index}];[${lut}:V:0]trim=end_frame=1,${timebase},setpts=0[lut${index}];`
      + `[graded${index}][lut${index}]haldclut=clut=first`)
  }
  if (clip.animation?.rotation?.length) {
    // rotate fixes its output size on the first frame. Pad both axes symmetrically
    // to the diagonal so later angles fit without moving the centre by half a pixel.
    const degrees = animated(clip, 'rotation', frame === undefined ? `n+${local}` : local)
    const span = (axis: string) => `'${axis}+2*ceil((hypot(iw-2,ih-2)-${axis})/2)'`
    // rotate extends edge pixels for interpolation. Give it a transparent rim.
    layer.push('pad=iw+2:ih+2:1:1:color=black@0', `rotate='(${degrees})*PI/180':ow=${span('iw')}:oh=${span('ih')}:c=black@0`)
  } else if (rotation) {
    const angle = rotation * Math.PI / 180
    layer.push(`rotate=${angle}:ow=round(rotw(${angle})):oh=round(roth(${angle})):c=black@0`)
  }
  if (typeof opacity === 'number' && opacity !== 1) layer.push(`colorchannelmixer=aa=${opacity}`)
  // Scale and filter stills once, then hold the transformed frame on the sequence's rational clock.
  if (!animateStill) layer.push(...hold)
  // Run alpha animation and fades in clip time, including single-frame previews.
  const transition = transitionFilters(clip, index, local, frame !== undefined, sequence)
  if (typeof opacity === 'string' || clip.fadeIn || clip.fadeOut || transition.length) {
    const time = (frames: number) => framesToSeconds(sequence, frames).toFixed(6)
    layer.push(`setpts=N+${local}`)
    if (typeof opacity === 'string') {
      // Evaluate once per frame, not per pixel. Both the option and command parsers unescape commas.
      const target = `colorchannelmixer@opacity${index}`
      const expression = opacity.replaceAll(',', '\\\\,')
      layer.push(`sendcmd='0 [expr] ${target} aa ${expression}'`, `${target}=aa=1`)
    }
    const { shift, ramps } = fadeClock(clip)
    if (shift) layer.push(`setpts=PTS+${shift}`)
    for (const ramp of ramps) layer.push(`fade=t=${ramp.type}:st=${time(ramp.start)}:d=${time(ramp.duration)}:alpha=1`)
    if (shift && transition.length) layer.push(`setpts=N+${local}`)
    layer.push(...transition)
  }
  layer.push(`setpts=N+${frame === undefined ? start + local : 0}`)
  return layer
}

type MonitorTarget = number | 'playback'

function monitorSize({ width, height }: Sequence, views = 1, maxSide = 960) {
  // Scale the finished composition so positions, blur radii and subtitles stay in sequence pixels.
  const scale = Math.min(1, maxSide / (Math.max(width, height) * Math.sqrt(views)))
  const even = (size: number) => Math.max(2, 2 * Math.round(size * scale / 2))
  return { width: even(width), height: even(height) }
}

function inputs(open: OpenProject) {
  const cwd = dirname(open.entry.file)
  const assets = new Map(open.project.assets.map(asset => [asset.id, asset]))
  const decoders: Asset['videoDecoder'][] = []
  const seeks: number[] = []
  const sources: string[] = [], indices = new Map<string, number>()
  const unused = new Map<string, string>()
  function input(assetId: string, stream = 'V:0') {
    const asset = assets.get(assetId)
    if (!asset) throw new Error(`找不到素材：${assetId}`)
    let index = indices.get(asset.id)
    if (index === undefined) {
      index = sources.length
      indices.set(asset.id, index)
      sources.push(resolve(cwd, asset.path))
      if (asset.videoDecoder) decoders[index] = asset.videoDecoder
      for (const [pin, sink] of clockPins(asset.path, index, asset.kind === 'video', asset.audioStreams ?? 0)) unused.set(pin, sink)
    }
    unused.delete(`${index}:${stream}`)
    return { index, asset }
  }
  return { sources, input, decoders, seeks, clock: () => Array.from(unused, ([pin, sink]) => `[${pin}]${sink}`) }
}

function renderPlan(open: OpenProject, sequence: Sequence, target?: MonitorTarget | 'live',
  options: Record<string, unknown> = {}, bank?: ReturnType<typeof inputs>) {
  const frame = typeof target === 'number' ? target : undefined
  const { width, height, fps, fpsDen } = sequence
  const cut = timeline(sequence, frame)
  const out = exportSettings(sequence, cut.length, options)
  const overlaps = (clip: Clip) => clip.start < out.end && clip.start + clip.duration > out.start
  const video = frame === undefined ? cut.video.filter(overlaps) : cut.video
  // The live player trims the continuous mix at its absolute clock, including after unmute.
  const audioStart = target === 'live' ? 0 : out.start
  const audio = target === 'live' ? cut.audio : cut.audio.filter(overlaps)
  const cwd = dirname(open.entry.file)
  // File renders share demuxers. Each live pipe has its own zero-based FFmpeg inputs.
  const main = bank ?? inputs(open), sound = target === 'live' && !bank ? inputs(open) : main
  const { sources, decoders, seeks, input } = main

  // Drawtext counts frames from zero even on a canvas with absolute timestamps.
  const first = out.start
  const output = captionFilters(sequence, frame, first)
  const canvas = `color=black:s=${width}x${height}:r=${fps}/${fpsDen},format=rgb24,trim=end_frame=${out.end - first}`
  const graph = [`${canvas}${first ? `,setpts=PTS+${first}` : ''}[v0]`]
  video.forEach((clip, i) => {
    const { index, asset } = input(clip.assetId)
    if (target === 'live' && first && asset.kind === 'video') {
      // A later clip, speed reversal or another camera may need an earlier frame from the same file.
      const local = Math.max(0, first - clip.start)
      const offset = local ? retimeRange(clip, local, clip.duration - local).offset : clip.offset
      const seek = framesToSeconds(sequence, Math.max(0, Math.floor(offset) - 1))
      seeks[index] = Math.min(seeks[index] ?? seek, seek)
    }
    const lutId = activeLutId(clip)
    const lut = lutId ? input(lutId) : undefined
    if (lut && !isHaldLut(lut.asset)) throw new Error('请选择标准 Hald CLUT 方形 PNG，边长 n³（n 为 2–16 的整数），如 512×512')
    const filters = layerFilters(sequence, clip, asset, i, out.start, frame, lut?.index)
    const clock = frame === undefined ? `(round(t*${fps}/${fpsDen})-${clip.start})` : frame - clip.start
    const move = transitionX(clip, clock)
    const x = `${animated(clip, 'x', clock)}${move ? `+(${move})` : ''}`, y = animated(clip, 'y', clock)
    graph.push(`[${index}:V:0]${filters.join(',')}[layer${i}]`, compositeFilter(clip, i, x, y))
  })

  const stereo: string[] = []
  if (!bank && cut.audio.length) {
    // Keep clip envelopes, noise reduction and absolute sample rounding on the original stereo bus.
    const sample = (at: number) => Math.round(at * sequence.sampleRate * fpsDen / fps)
    if (audio.length) {
      stereo.push(mixAudio(sequence, audio, out.end, clip => sound.input(clip.assetId, `a:${clip.stream ?? 0}`).index),
        `[sound]atrim=start_sample=${sample(audioStart)},asetpts=N/SR/TB[stereo]`)
    } else stereo.push(`anullsrc=r=${sequence.sampleRate}:cl=stereo,atrim=end_sample=${sample(out.end) - sample(out.start)}[stereo]`)
  }
  if (!bank) graph.push(...main.clock())
  if (sound !== main) stereo.push(...sound.clock())
  const picture = `[v${video.length}]`
  if (first && target !== 'live') output.push('setpts=PTS-STARTPTS')
  let total = out.end - out.start
  if (out.fps * fpsDen !== fps * out.fpsDen) {
    // Sample from the in-point and quantize the total duration once, including sub-frame excerpts.
    total = Math.max(1, secondsToFrames(out, framesToSeconds(sequence, total)))
    output.push(`fps=${out.fps}/${out.fpsDen}:round=up`, `trim=end_frame=${total}`)
  }
  if (out.width !== width || out.height !== height) {
    const size = `${out.width}:${out.height}`
    // Pad before chroma subsampling so an odd output edge stays on the requested pixel.
    output.push(`scale=${size}:force_original_aspect_ratio=decrease`, 'format=rgb24', `pad=${size}:(ow-iw)/2:(oh-ih)/2`, 'setsar=1')
  }
  return { cwd, sources, decoders, seeks, graph, picture, output, audioSources: sound.sources, stereo, out, total }
}

function inputArgs({ sources, decoders }: Pick<ReturnType<typeof inputs>, 'sources' | 'decoders'>) {
  const args = ['-nostdin', '-v', 'error', '-n']
  for (const [i, source] of sources.entries()) args.push('-protocol_whitelist', 'file', ...decoderArgs(decoders[i]), '-i', `file:${source}`)
  return args
}

function filePlan(open: OpenProject, sequence: Sequence, target?: MonitorTarget, options?: Record<string, unknown>) {
  const { cwd, sources, decoders, graph, picture, output, stereo, out, total } = renderPlan(open, sequence, target, options)
  const args = inputArgs({ sources, decoders })
  const hasAudio = stereo.length > 0
  graph.push(...stereo)
  const odd = target !== 'playback' && (out.width % 2 || out.height % 2)
  const format = out.codec === 'prores_ks' ? 'yuv422p10le' : odd && out.codec !== 'mpeg4' ? 'yuv444p' : 'yuv420p'
  const color = target === 'playback' ? outputColor('bt709', monitorSize(sequence), 'yuv420p')
    : outputColor(options?.colorSpace, out, format)
  output.push(...color.filters)
  if (output.length) graph.push(`${picture}${output.join(',')}[picture]`)
  args.push('-filter_complex', graph.join(';'), '-map', output.length ? '[picture]' : picture)
  if (typeof target !== 'number') {
    args.push('-c:v', out.codec, '-pix_fmt', format, ...color.args)
    if (target === 'playback') args.push('-preset', 'veryfast', '-g', String(Math.ceil(sequence.fps / sequence.fpsDen)), '-f', 'mp4')
    if (hasAudio) args.push('-map', '[stereo]', '-c:a', 'aac')
  } else {
    args.push('-frames:v', '1', '-abort_on', 'empty_output', '-c:v', 'png', '-pix_fmt', 'rgb24',
      '-compression_level', '1', '-f', 'image2', '-update', '1')
  }
  return { cwd, args, sources, hasAudio, total }
}

export type RenderProgress = (frame: number, total: number) => void

async function render({ cwd, args, total }: Pick<ReturnType<typeof filePlan>, 'cwd' | 'args' | 'total'>, file: string, action = '导出', onProgress?: RenderProgress): Promise<void> {
  const output = resolve(cwd, file)
  const progress = onProgress ? ['-nostats', '-progress', 'pipe:1'] : []
  let pending = '', stderr = '', frame = 0
  onProgress?.(frame, total)
  const result = await runner.run(randomUUID(), {
    executable: process.env.PION_CREATION_FFMPEG || '/usr/bin/ffmpeg', args: [...progress, ...args, `file:${output}`],
    cwd, inheritEnv: false, env: { LC_ALL: 'C' }
  }, ({ stream, text }) => {
    if (stream === 'stderr') { stderr += text; return }
    if (!onProgress) return
    const lines = (pending + text).split('\n')
    pending = lines.pop()!
    for (const line of lines) {
      const match = /^frame=\s*(\d+)\s*$/.exec(line)
      if (!match || Number(match[1]) <= frame) continue
      frame = Math.min(Number(match[1]), total)
      if (frame < total) onProgress(frame, total)
    }
  })
  if (result.spawnNotExecuted) throw new Error(`${action}需要本机 FFmpeg`)
  if (result.spawnError || result.exitCode !== 0) throw new Error(`FFmpeg ${action}失败：${file}\n${stderr.trim()}`.trimEnd())
  // FFmpeg may report its last frame and progress=end before the muxer and pipes close.
  if (onProgress) {
    await stat(output)
    if (frame === total) onProgress(frame, total)
  }
}

function localSequence(open: OpenProject, sequenceId: string, sequence = sequenceFor(open, sequenceId)): Sequence {
  // Local preview and export include all marks. A provider reference only includes submitted images.
  const tracks = sequence.tracks.map(localFrames)
  return compose(open.project, { ...sequence, tracks })
}

export function livePlan(open: OpenProject, sequenceId: string, compositionId?: string, start = 0) {
  const root = sequenceFor(open, sequenceId)
  const part = root.compositions?.find(p => p.id === compositionId)
  if (compositionId !== undefined && !part?.angles.length) throw new Error('请选择有机位的嵌套段')
  const { width, height } = monitorSize(root, part?.angles.length)
  const master = renderPlan(open, localSequence(open, sequenceId, root), 'live', { start })
  const { audioSources, stereo } = master
  const graph: string[] = []
  // A single PTS covers every picture in the switcher. Changing cameras never
  // restarts the saved mix or a decoder. Ordinary playback renders one view.
  function picture({ graph: filters, picture, output }: typeof master, pin = '') {
    if (width !== root.width || height !== root.height) output.push(`scale=${width}:${height}`, 'setsar=1')
    output.push(`settb=${root.fpsDen}/${root.fps}`, start ? `setpts=N+${start}` : 'setpts=N', 'format=rgba')
    graph.push(...filters, `${picture}${output.join(',')}${pin}`)
  }
  const bank = part && part.angles.length > 1 ? inputs(open) : undefined
  if (part && bank) {
    const views = part.angles.map((angle, i) => {
      const compositions = root.compositions!.map(p => p === part ? { ...p, cuts: [{ at: 0, angleId: angle.id }] } : p)
      const seq = localSequence(open, sequenceId, { ...root, compositions })
      const pin = `[angle${i}]`
      picture(renderPlan(open, seq, 'live', { start }, bank), pin)
      return pin
    })
    graph.push(...bank.clock(), `${views.join('')}vstack=inputs=${views.length}`)
  } else picture(master)
  const { sources, decoders, seeks } = bank ?? master
  return { start, width, height: height * (part?.angles.length ?? 1), ...(part && { viewHeight: height }),
    video: { sources, ...(decoders.length && { decoders }), ...(seeks.some(Boolean) && { seeks }), graph: graph.join(';') },
    ...(stereo.length && { audio: { sources: audioSources, graph: `${stereo.join(';')};[stereo]anull` } }) }
}

export async function renderSequence(open: OpenProject, sequenceId: string, file: string, options?: Record<string, unknown>, onProgress?: RenderProgress): Promise<void> {
  await render(filePlan(open, localSequence(open, sequenceId), undefined, options), file, '导出', onProgress)
}

export async function renderSound(open: OpenProject, clips: Clip[], length: number, file: string) {
  const bank = inputs(open)
  // In the absence of a timeline, place audio directly on the 48 kHz sample clock.
  const clock = { fps: 48000, fpsDen: 1, sampleRate: 48000, bus: { limit: 1 } }
  const mix = mixAudio(clock, clips, length, clip => bank.input(clip.assetId, 'a:0').index)
  const args = [...inputArgs(bank), '-filter_complex', [mix, ...bank.clock()].join(';'), '-map', '[sound]', '-c:a', 'pcm_s24le']
  await render({ cwd: dirname(open.entry.file), args, total: length }, file, '合成音频')
}

const previews = new Map<string, Promise<string>>()

async function cachedPreview(plan: ReturnType<typeof filePlan>, key: string, extension: 'png' | 'mp4', progress?: RenderProgress): Promise<string> {
  const cache = resolve(plan.cwd, 'Cache', 'Monitor')
  await mkdir(cache, { recursive: true })
  const pattern = new RegExp(`^\\d+-[a-f0-9]{64}\\.${extension}$`)
  const files = (await readdir(cache)).filter(name => pattern.test(name)).sort()
  const suffix = `-${key}.${extension}`
  const hit = files.find(name => name.endsWith(suffix))
  if (hit) return resolve(cache, hit)

  const file = resolve(cache, `${Date.now()}${suffix}`)
  await publishPreview(plan, file, progress)
  // Keep the eight most recent stills and two playback proxies independently.
  await Promise.allSettled(files.slice(0, extension === 'png' ? -7 : -1).map(name => rm(resolve(cache, name))))
  return file
}

// Publish only after FFmpeg and its pipes close. Paths are immutable for GPUI's image cache.
async function publishPreview(plan: ReturnType<typeof filePlan>, file: string, progress?: RenderProgress) {
  const temporary = resolve(dirname(file), `${randomUUID()}.tmp`)
  try {
    await render(plan, temporary, '预览', progress)
    await rename(temporary, file)
  } catch (error) {
    await rm(temporary, { force: true })
    throw error
  }
  return file
}

async function sourceStamps(plan: ReturnType<typeof filePlan>) {
  return Promise.all(plan.sources.map(async source => {
    const { size, mtimeMs, ctimeMs, ino } = await stat(source)
    return [size, mtimeMs, ctimeMs, ino]
  }))
}

// The card grid can show more than eight videos at once. Share identical compositions
// across edits and undo, independently of the monitor's rolling preview cache.
export async function renderPoster(open: OpenProject, cut: Sequence, frame: number) {
  const plan = filePlan(open, localSequence(open, cut.id, cut), frame, monitorSize(cut, 1, 384))
  const key = createHash('sha256').update(JSON.stringify([plan.args, await sourceStamps(plan)])).digest('hex')
  const file = resolve(plan.cwd, 'Cache', 'Posters', `${key}.png`)
  if ((await stat(file).catch(() => undefined))?.size) return file
  await mkdir(dirname(file), { recursive: true })
  return publishPreview(plan, file)
}

async function monitor(open: OpenProject, sequenceId: string, target: MonitorTarget, progress?: RenderProgress) {
  const plan = filePlan(open, localSequence(open, sequenceId), target)
  const stamps = await sourceStamps(plan)
  const key = createHash('sha256').update(JSON.stringify([
    open.entry.file, open.project.id, open.project.revision, sequenceId, target, plan.args, stamps
  ])).digest('hex')
  let task = previews.get(key)
  if (!task) {
    task = cachedPreview(plan, key, target === 'playback' ? 'mp4' : 'png', progress).finally(() => previews.delete(key))
    previews.set(key, task)
  }
  return { file: await task, hasAudio: plan.hasAudio }
}

export async function renderPreview(open: OpenProject, sequenceId: string, frame: number): Promise<string> {
  return (await monitor(open, sequenceId, frame)).file
}

export async function renderPlayback(open: OpenProject, sequenceId: string, progress?: RenderProgress): Promise<{ file: string; hasAudio: boolean }> {
  return monitor(open, sequenceId, 'playback', progress)
}

export async function renderAnimatic(open: OpenProject, sequenceId: string, trackId: string): Promise<string> {
  const sequence = sequenceFor(open, sequenceId)
  const track = sources(sequence).find(item => item.id === trackId && item.kind === 'aiVideo')
  if (!track) throw new Error('找不到要预演的生成片段')
  const cache = resolve(dirname(open.entry.file), 'Cache')
  const file = resolve(cache, `animatic-${randomUUID()}.mp4`)
  await mkdir(cache, { recursive: true })
  await render(filePlan(open, { ...sequence, compositions: [], captions: [], tracks: [{ ...track, start: 0, hidden: false, preview: true }] }), file)
  return file
}
