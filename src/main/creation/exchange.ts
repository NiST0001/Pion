import { randomUUID } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { basename, dirname, extname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import type { Asset, Clip, OpenProject, Sequence, Track } from '../../shared/creation'
import { writeAtomicJson } from '../atomic-json-file'
import { compose, trackClips } from './compositions'
import { entrance, mapAnimation } from './effects'
import { sliceFades } from './fades'
import { retimePlan } from './retime'
import { secondsToFrames } from './timeline'

const time = (value: number, rate: number) => ({ OTIO_SCHEMA: 'RationalTime.1', value, rate })
type Time = ReturnType<typeof time>
const frames = (at: Time, rate: number) => at.rate === rate ? at.value : at.value * rate / at.rate
const range = (start_time: Time, duration: Time) => ({ OTIO_SCHEMA: 'TimeRange.1', start_time, duration })
type Range = ReturnType<typeof range>
// Editing and playback stay zero-based. Retain the original recording and timeline clocks for interchange.
type Movie = Sequence & { otioGlobalStartTime?: Time }
type Lane = Track & { otioEnd?: number; otioPadding?: boolean }
type Cut = Clip & { otioAvailableRange?: Range }
interface Report { notes: Set<string>; extensions: Set<string> }
// Keep editorial settings separate from OTIO's authoritative media reference and cut boundaries.
const fields = {
  speed: '变速', speedKeys: '变速', grade: '调色', mask: '蒙版', key: '抠像', blend: '图层混合', transition: '入场转场',
  x: '变换', y: '变换', scale: '变换', rotation: '变换', opacity: '不透明度', animation: '关键帧', animationShift: '关键帧', effects: '滤镜',
  fadeIn: '淡入淡出', fadeOut: '淡入淡出', fadeInElapsed: '淡入淡出', fadeOutTail: '淡入淡出',
  volume: '片段混音', pan: '片段混音', bass: '片段混音', treble: '片段混音', denoise: '片段混音'
}
type Settings = Pick<Clip, keyof typeof fields>
const keys = Object.keys(fields) as (keyof Settings)[]
interface AssetLink { name?: string; target_url?: string; metadata?: { oneiron?: { assetId?: string } } }
interface Item extends AssetLink {
  OTIO_SCHEMA: string; kind?: string; enabled?: boolean; children: Item[]
  source_range?: Range; available_range?: Range
  media_reference?: Item; media_references?: Record<string, Item>; active_media_reference_key?: string
  metadata?: { oneiron?: Settings & { assetId?: string; stream?: number; kind?: string; lut?: AssetLink } }
  effects?: { OTIO_SCHEMA: string }[]; markers?: unknown[]
}
interface Timeline {
  OTIO_SCHEMA: string; name?: string; tracks: Item; global_start_time?: Time
  metadata?: { oneiron?: Pick<Sequence, 'captions' | 'bus'> & { rate: number } }
}

function clipSettings(source: Settings, extensions: Set<string>, ratio = 1, phase = 0, duration = 0) {
  const out: Settings = {}
  for (const field of keys) {
    const value = source[field]
    if (value == null || (Array.isArray(value) && !value.length)) continue
    Object.assign(out, { [field]: value })
    extensions.add(fields[field])
  }
  if ((out.speed ?? 1) < 0 || out.speedKeys?.some(k => k.speed < 0)) extensions.add('倒放')
  if (ratio === 1) return out
  const rescale = (at: number) => Math.round(at * ratio)
  // Speed changes are clip-local, animation keys are in source frames.
  if (out.speedKeys) out.speedKeys = out.speedKeys.map(k => ({ ...k, at: Math.round(phase + k.at * ratio) }))
  if (out.animation) out.animation = mapAnimation(out.animation, ratio)
  if (out.animationShift) out.animationShift *= ratio
  if (out.effects) out.effects = out.effects.map(effect => !effect.keys ? effect : {
    ...effect, keys: effect.keys.map(key => ({ ...key, at: rescale(key.at) }))
  })
  const tick = (at: number) => Math.round(phase + at * ratio)
  Object.assign(out, sliceFades({ ...out, duration }, 0, tick(duration), tick))
  if (out.transition) {
    const { duration, elapsed } = out.transition
    out.transition = entrance({ transition: out.transition, duration }, tick)
    if (out.transition && elapsed === undefined) delete out.transition.elapsed
  }
  return out
}

const aiNote = (selected: boolean) => selected ? 'AI 结果转普通片段，生成设置和版本留在原工程' : 'AI 片段仅留空隙'

function flatten(open: OpenProject, root: Movie, notes: Set<string>): Movie {
  if (!root.compositions?.length) return root
  notes.add('嵌套视频已展平')
  const sources = new Map(open.project.sequences.map(s => [s.id, s]))
  const used = new Set<Sequence>([root])
  for (const source of used) for (const part of source.compositions ?? []) {
    if (part.angles.length > 1) notes.add('多机位仅保留切换后的画面与所选声音')
    for (const angle of part.angles) {
      const nested = sources.get(angle.sequenceId)
      if (nested) used.add(nested)
    }
  }
  // The local render plan can include private storyboard frames. Exchange only selected AI media.
  const sequences = Array.from(used, s => {
    if (s === root) return s
    if (s.bus) notes.add('省略子视频总线')
    function selectedMedia(t: Track): Track {
      if (t.generations?.length) return { ...t, generations: t.generations.map(selectedMedia) }
      if (t.kind !== 'aiVideo' && t.kind !== 'aiAudio') return t
      const selected = !!t.selectedId && !t.preview
      notes.add(aiNote(selected))
      return !selected && t.kind === 'aiVideo' ? { ...t, frames: [] } : t
    }
    return { ...s, tracks: s.tracks.map(selectedMedia) }
  })
  return compose({ ...open.project, sequences }, root)
}

function exportTimeline(open: OpenProject, root: Movie, { notes, extensions }: Report) {
  const seq = flatten(open, root, notes)
  const rate = seq.fps / seq.fpsDen
  if (seq.captions?.length) extensions.add('字幕')
  if (seq.bus) extensions.add('总线')
  const span = (start: number, duration: number) => range(time(start, rate), time(duration, rate))
  const assets = new Map(open.project.assets.map(asset => [asset.id, asset]))
  const link = (asset: Asset, stream?: number) => ({
    name: asset.name, target_url: pathToFileURL(resolve(dirname(open.entry.file), asset.path)).href,
    metadata: { oneiron: { assetId: asset.id, stream } }
  })
  const item = { metadata: {}, effects: [], markers: [], enabled: true, source_range: null }
  const lanes: Lane[] = seq.tracks
  const solo = lanes.some(t => (t.kind === 'audio' || t.kind === 'aiAudio') && t.solo)
  if (solo) notes.add('独奏转为实际静音状态')
  const tail = lanes.reduce((end, t) => Math.max(end, t.otioEnd ?? 0), 0)
  // Re-emit the original trailing gaps, omitting the editor's empty duration carrier.
  const tracks = lanes.filter(t => !t.otioPadding || t.clips.length || t.start !== tail)
  // OTIO stacks paint bottom to top; the editor lists the top layer first.
  const children = tracks.toReversed().map(track => {
    const audio = track.kind === 'audio' || track.kind === 'aiAudio'
    const ai = track.kind === 'aiVideo' || track.kind === 'aiAudio'
    const takes = track.generations?.filter(g => g.selectedId && !g.preview && !g.hidden && !g.muted)
    if (track.generations?.length) notes.add(aiNote(!!takes?.length))
    const clips: Cut[] = ai && (!track.selectedId || track.preview) ? [] :
      trackClips(takes ? { ...track, generations: takes } : track).toSorted((a, b) => a.start - b.start)
    if (ai) notes.add(aiNote(!!clips.length))
    if (clips.length) notes.add('含素材路径，原件需另附')
    if (track.locked) notes.add('省略轨道锁定')
    if (track.linkedTrackId) notes.add('省略音画联动')
    const children: object[] = []
    let cursor = 0
    function gap(end: number) {
      if (end < cursor) throw new Error(`「${track.name}」有重叠片段，请分轨后导出 OTIO`)
      if (end > cursor) children.push({ ...item, OTIO_SCHEMA: 'Gap.1', name: '', source_range: span(0, end - cursor) })
    }
    for (const clip of clips) {
      gap(clip.start)
      const asset = assets.get(clip.assetId)
      if (!asset) throw new Error(`请重连素材：${clip.assetId}`)
      const available = clip.otioAvailableRange ?? (asset.duration && asset.kind !== 'image'
        ? span(0, secondsToFrames(seq, asset.duration)) : null)
      const origin = available?.start_time
      const start = clip.offset + (origin ? frames(origin, rate) : 0)
      const reference = {
        OTIO_SCHEMA: 'ExternalReference.1', ...link(asset, clip.stream), available_range: available, available_image_bounds: null
      }
      if (clip.link) notes.add('省略音画联动')
      if (clip.stream) extensions.add('音流序号')
      const oneiron: Settings & { lut?: AssetLink } = clipSettings(clip, extensions)
      if (clip.grade?.lutId) {
        const lut = assets.get(clip.grade.lutId)
        if (!lut) throw new Error(`请重连调色表：${clip.grade.lutId}`)
        oneiron.lut = link(lut)
        extensions.add('Hald 调色表')
      }
      children.push({ ...item, OTIO_SCHEMA: 'Clip.2', name: asset.name, source_range: span(start, clip.duration),
        metadata: Object.keys(oneiron).length ? { oneiron } : {},
        media_references: { DEFAULT_MEDIA: reference }, active_media_reference_key: 'DEFAULT_MEDIA' })
      cursor = clip.start + clip.duration
    }
    const end = Math.max(track.otioEnd ?? 0, track.generations?.length ? track.start + track.duration : 0, clips.length ? cursor : track.start + track.duration)
    if (end > cursor) gap(end)
    return { ...item, OTIO_SCHEMA: 'Track.1', name: track.name, kind: audio ? 'Audio' : 'Video', children,
      metadata: { oneiron: { kind: track.kind } }, enabled: audio ? !track.muted && (!solo || !!track.solo) : !track.hidden }
  })
  const metadata = { oneiron: { rate, captions: seq.captions, bus: seq.bus } }
  return { OTIO_SCHEMA: 'Timeline.1', name: seq.name, metadata, global_start_time: seq.otioGlobalStartTime ?? time(0, rate),
    tracks: { ...item, OTIO_SCHEMA: 'Stack.1', name: 'tracks', children } }
}

// Resolve only against the open project's catalogue. An OTIO target URL is a lookup key, never a file to import.
function resolver(open: OpenProject, file: string, notes: Set<string>) {
  const paths = new Map<string, Asset>(), ids = new Map<string, Asset>(), names = new Map<string, Asset | null>()
  for (const asset of open.project.assets) {
    const path = resolve(dirname(open.entry.file), asset.path)
    paths.set(path, asset)
    ids.set(asset.id, asset)
    for (const key of new Set([basename(path), asset.name])) names.set(key, names.has(key) ? null : asset)
  }
  return (ref: AssetLink) => {
    if (!ref.target_url) throw new Error('OTIO 外部素材缺少路径')
    // Keep a foreign desktop's path usable for the ID/name lookup, even without a local drive letter.
    const url = /^[a-z]:[\\/]/i.test(ref.target_url) ? pathToFileURL(ref.target_url, { windows: true })
      : new URL(ref.target_url, pathToFileURL(file))
    if (url.protocol !== 'file:') throw new Error(`OTIO 仅支持本机素材路径：${ref.target_url}`)
    const windows = process.platform === 'win32' && (!!url.hostname || /^\/[a-z]:\//i.test(url.pathname))
    const path = fileURLToPath(url, { windows })
    const id = ref.metadata?.oneiron?.assetId
    const exact = paths.get(path) ?? (id && ids.get(id))
    if (exact) return exact
    const key = names.has(basename(path)) ? basename(path) : ref.name || basename(path)
    const asset = names.get(key)
    if (asset === null) throw new Error(`素材重名，请指定工程内原件路径：${key}`)
    if (!asset) throw new Error(`素材尚未入库，请先导入或重连：${path}`)
    notes.add(`按名称重连「${asset.name}」`)
    return asset
  }
}

function readTime(at: Time) {
  if (at?.OTIO_SCHEMA !== 'RationalTime.1' || !Number.isFinite(at.value) || !Number.isFinite(at.rate) || at.rate <= 0) {
    throw new Error('OTIO 时间码或帧率无效')
  }
  return time(at.value, at.rate)
}
function readRange(span?: Range) {
  if (span?.OTIO_SCHEMA !== 'TimeRange.1') throw new Error('OTIO 缺少有效的剪辑时间范围')
  return range(readTime(span.start_time), readTime(span.duration))
}

function importTimeline(open: OpenProject, format: Sequence, file: string, input: Timeline, { notes, extensions }: Report): Movie {
  if (input?.OTIO_SCHEMA !== 'Timeline.1' || input.tracks?.OTIO_SCHEMA !== 'Stack.1') throw new Error('请选择 OTIO Timeline.1 时间线')
  const { width, height, fps, fpsDen, sampleRate } = format
  const rate = fps / fpsDen
  const movie: Movie = { id: randomUUID(), name: `${input.name || basename(file, extname(file))} · 导入`,
    width, height, fps, fpsDen, sampleRate, tracks: [], updatedAt: Date.now() }
  if (input.global_start_time) movie.otioGlobalStartTime = readTime(input.global_start_time)
  const extra = input.metadata?.oneiron
  const ratio = rate / (extra?.rate ?? rate)
  if (extra?.bus) { movie.bus = extra.bus; extensions.add('总线') }
  if (extra?.captions?.length) {
    extensions.add('字幕')
    movie.captions = extra.captions.map(cue => {
      const start = Math.round(cue.start * ratio)
      const duration = Math.max(1, Math.round((cue.start + cue.duration) * ratio) - start)
      return { ...cue, id: randomUUID(), start, duration }
    })
  }
  const match = resolver(open, file, notes)
  function inspect(item: Item) {
    if (item.effects?.some(e => /^(?:LinearTimeWarp|FreezeFrame|TimeEffect)\./.test(e.OTIO_SCHEMA))) throw new Error('请先烘焙 OTIO 变速或定帧')
    if (item.effects?.length) notes.add('已略过外部 OTIO 效果')
    if (item.markers?.length) notes.add('已略过标记')
  }
  function children(parent: Item) {
    inspect(parent)
    if (parent.source_range || !Array.isArray(parent.children)) throw new Error('请先展平 OTIO 轨道或堆栈裁切')
    return parent.children
  }
  let length = 0, content = 0
  for (const lane of children(input.tracks).toReversed()) {
    if (lane.OTIO_SCHEMA !== 'Track.1' || (lane.kind !== 'Video' && lane.kind !== 'Audio')) throw new Error('仅支持 OTIO 音频和视频轨道')
    const audio = lane.kind === 'Audio'
    const track: Lane = { id: randomUUID(), name: lane.name || (audio ? '音频' : '视频'), start: 0, duration: 0,
      kind: audio ? 'audio' : 'video', clips: [] }
    if (lane.enabled === false || input.tracks.enabled === false) track[audio ? 'muted' : 'hidden'] = true
    // Keep a fractional cursor. Round each absolute boundary just once, including gaps and mixed-rate cuts.
    let cursor = 0
    for (const item of children(lane)) {
      inspect(item)
      const gap = item.OTIO_SCHEMA === 'Gap.1'
      const ref = item.OTIO_SCHEMA === 'Clip.1' ? item.media_reference
        : item.OTIO_SCHEMA === 'Clip.2' ? item.media_references?.[item.active_media_reference_key ?? 'DEFAULT_MEDIA'] : undefined
      if (item.OTIO_SCHEMA === 'Transition.1') throw new Error('请先烘焙 OTIO 转场')
      if (item.OTIO_SCHEMA === 'Stack.1' || item.OTIO_SCHEMA === 'Track.1') throw new Error('请先展平 OTIO 嵌套')
      if (!gap && ref?.OTIO_SCHEMA !== 'ExternalReference.1') throw new Error(`请先转换为 OTIO 外部素材引用：${ref?.OTIO_SCHEMA ?? item.OTIO_SCHEMA}`)
      const available = ref?.available_range && readRange(ref.available_range)
      const source = readRange(item.source_range ?? available)
      const start = Math.round(cursor), phase = cursor - start
      cursor += frames(source.duration, rate)
      const end = Math.round(cursor)
      if (!Number.isSafeInteger(end) || source.duration.value < 0 || (!gap && end <= start)) throw new Error('OTIO 片段时长无效或不足一帧')
      if (!ref) continue
      if (item.enabled === false) { notes.add('停用片段转为空隙'); continue }
      const asset = match(ref)
      const stream = ref.metadata?.oneiron?.stream ?? 0
      if (audio) {
        if (!Number.isSafeInteger(stream) || stream < 0 || stream >= (asset.audioStreams ?? (asset.kind === 'audio' ? 1 : 0))) {
          throw new Error(`找不到对应音流：${asset.name}`)
        }
      } else {
        if (asset.kind === 'audio') throw new Error(`请将音频放到音频轨：${track.name}`)
      }
      const settings: Settings = item.metadata?.oneiron
        ? clipSettings(item.metadata.oneiron, extensions, ratio, phase, frames(source.duration, extra?.rate ?? rate)) : {}
      if (settings.grade?.lutId && item.metadata?.oneiron?.lut) {
        settings.grade = { ...settings.grade, lutId: match(item.metadata.oneiron.lut).id }
        extensions.add('Hald 调色表')
      }
      // Subtract the recording origin on the cut's own clock before rescaling its subframe phase.
      const head = source.start_time
      const local = head.value - (available ? frames(available.start_time, head.rate) : 0)
      const relative = frames(time(local, head.rate), rate)
      const offset = settings.speed !== undefined || settings.speedKeys?.length || (extra && !Number.isInteger(local))
        ? relative : Math.round(relative)
      if (!Number.isSafeInteger(Math.floor(offset)) || offset < 0) throw new Error(`OTIO 入点早于素材起始时间：${asset.name}`)
      const clip: Cut = { id: randomUUID(), assetId: asset.id, start, duration: end - start, offset, ...settings }
      if (clip.speed !== undefined || clip.speedKeys?.length) retimePlan(clip)
      if (available) clip.otioAvailableRange = available
      if (audio) clip.stream = stream
      if (audio && stream) extensions.add('音流序号')
      track.clips.push(clip)
    }
    if (lane.metadata?.oneiron?.kind === 'aiVideo' || lane.metadata?.oneiron?.kind === 'aiAudio') {
      notes.add(aiNote(!!track.clips.length))
    }
    const last = track.clips.at(-1)
    const end = Math.round(cursor)
    track.start = track.clips[0]?.start ?? end
    if (last) track.duration = last.start + last.duration - track.start
    if (end > track.start + track.duration) track.otioEnd = end
    movie.tracks.push(track)
    content = Math.max(content, track.start + track.duration)
    length = Math.max(length, end)
  }
  // The native timeline derives its extent from clips or an empty track's insertion point.
  if (length > content) {
    const padding: Lane = { id: randomUUID(), name: '尾部留白', kind: 'video', start: length, duration: 0, clips: [], otioPadding: true }
    movie.tracks.push(padding)
    notes.add('末尾空隙保存在「尾部留白」轨')
  }
  return movie
}

export async function exchange(open: OpenProject, op: 'exchange.import' | 'exchange.export', args: Record<string, unknown>): Promise<string> {
  const seq = open.project.sequences.find(item => item.id === args.sequenceId)
  if (!seq) throw new Error('请选择视频')
  const file = String(args.file ?? '')
  if (extname(file).toLowerCase() !== '.otio') throw new Error('请指定 .otio 时间线文件')
  const report: Report = { notes: new Set(), extensions: new Set() }
  let result: string
  if (op === 'exchange.export') {
    await writeAtomicJson(file, exportTimeline(open, seq, report), undefined, true)
    result = `已导出 OTIO 到 ${file}`
  } else {
    const movie = importTimeline(open, seq, file, JSON.parse(await readFile(file, 'utf8')), report)
    open.project.sequences.push(movie)
    result = `已导入新视频「${movie.name}」· ${movie.tracks.length} 轨`
  }
  const list = [...report.extensions].join('、')
  if (list) report.notes.add(op === 'exchange.export' ? `仅存于 Oneiron 扩展，其他软件可能忽略：${list}` : `从 Oneiron 扩展恢复：${list}`)
  return [result, ...report.notes].join('；')
}
