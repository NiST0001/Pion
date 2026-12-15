import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual } from 'node:util'
import { animationClock, retimeDuration, retimePlan, retimeRange } from './retime'
import { entrance } from './effects'
import { sliceFades } from './fades'
import type { Asset, AudioCue, Clip, CreationCommand, CreationProject, Keyframe, Sequence, Shot, Track } from '../../shared/creation'
import { editable, editGroup, members, resizeResult, resultClip, trim, type Trim } from './trim'

// timeline.edit { sequenceId, edits: [{ op, args }] }. Times are sequence frames; shot/frame/cue times are track-local.
// clips.move / clips.copy { ids, delta?, trackId? }; clips.remove { ids }. Only an explicit target changes lanes.
// track.add { id?, kind, start?, duration?, snap?, ...track settings }; all remaining edits take trackId.
// track.set { name?, locked?, hidden?, muted?, solo?, director?, model?, mode?, resolution?, preview? }
// track.move { start }; track.resize { duration, head?, scale?, snap? }; track.remove {}
// clip.add { id?, assetId, start?, duration?, offset?, speed?, speedKeys? }; clip.move { id, start }
// clip.trim { id, start?, duration?, offset?, speed?, speedKeys? }; omit offset to follow the source at the cut.
// clip.split { id, at }; clip.unlink / clip.remove { id }
// clip.ripple / clip.roll / clip.slip / clip.slide { clipId, delta }; signed sequence frames, ripple and roll at the right cut.
// shot.set / frame.set / cue.set take inline Shot / Keyframe / AudioCue fields (id optional); *.remove { id }
// version.select { assetId }; version.convert { assetId?, id?, targetTrackId?, start? }

type Rate = Pick<Sequence, 'fps' | 'fpsDen'>
type Assets = Map<string, Asset>
type Args = Partial<Track & Shot & Keyframe & AudioCue> & Trim & {
  trackId?: string; targetTrackId?: string; clipId?: string; ids?: string[]; snap?: boolean | number[]; scale?: boolean; head?: boolean
}
type HeadTrim = NonNullable<Track['headTrim']>
const names = { video: '视频', image: '图像', audio: '音频', aiVideo: 'AI 视频', aiAudio: 'AI 音频' }
const ai = (track: Track) => track.kind === 'aiVideo' || track.kind === 'aiAudio'

export function secondsToFrames(rate: Rate, seconds: number): number {
  return Math.round(seconds * rate.fps / rate.fpsDen)
}
export function framesToSeconds(rate: Rate, frames: number): number {
  return frames * rate.fpsDen / rate.fps
}

function frame(value: unknown, minimum = 0): number {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < minimum) throw new Error(`帧数须为大于等于 ${minimum} 的整数`)
  return value
}

// Snap once in seconds, then convert the chosen duration back to frames. A rounded one-second step would drift at 30000/1001.
export function snapDuration(rate: Rate, duration: number, snap: number[] | boolean = true): number {
  frame(duration, 1)
  if (snap === false) return duration
  const seconds = framesToSeconds(rate, duration)
  const nearest = Array.isArray(snap) && snap.length
    ? snap.reduce((best, n) => Math.abs(n - seconds) < Math.abs(best - seconds) ? n : best)
    : Math.max(1, Math.round(seconds))
  return frame(secondsToFrames(rate, nearest), 1)
}

/** Edit and remap every stored mark, including the hidden head. Playback uses only the public arrays. */
export function trackMarks({ headTrim, shots, frames, cues }: Track) {
  return {
    shots: [...headTrim?.shots ?? [], ...shots ?? []],
    frames: [...headTrim?.frames ?? [], ...frames ?? []],
    cues: [...headTrim?.cues ?? [], ...cues ?? []]
  }
}

/** Partition local frames at cuts, including an implicit opening when compiling an unfinished draft. */
export function shotPlan(track: Track): (Shot & { end: number; duration: number; frames: Keyframe[] })[] {
  const frames = (track.frames ?? []).filter(f => f.at >= 0 && f.at < track.duration).sort((a, b) => a.at - b.at)
  const shots = (track.shots ?? []).filter(s => s.start >= 0 && s.start < track.duration).sort((a, b) => a.start - b.start)
  if (track.duration && shots[0]?.start !== 0) shots.unshift({ id: '', start: 0, prompt: '' })
  let i = 0
  return shots.map((shot, index) => {
    const end = shots[index + 1]?.start ?? track.duration
    const first = i
    while (i < frames.length && frames[i].at < end) i++
    return { ...shot, end, duration: end - shot.start, frames: frames.slice(first, i) }
  })
}

/** Local preview includes frames omitted from submission. A cut owns the frame at its start. */
export function previewFrame(track: Track, at: number): Keyframe | undefined {
  if (at < 0 || at >= track.duration) return
  const shot = shotPlan(track).find(s => at < s.end)
  return shot?.frames.findLast(f => f.at <= at) ?? (shot?.extendFirst ? shot.frames[0] : undefined)
}

function item<T extends { id: string }>(items: T[] | Map<string, T>, id: unknown, name: string): T {
  const found = Array.isArray(items) ? items.find(value => value.id === id) : items.get(id as string)
  if (!found) throw new Error(`找不到${name}：${id}`)
  return found
}

// The renderer resamples before trimming. Source fps never changes a sequence-frame in/out point.
function mediaFrames(seq: Sequence, asset: Asset) {
  return Math.max(1, secondsToFrames(seq, asset.duration ?? 5))
}

function checkTiming(clip: Clip) {
  frame(clip.start); frame(clip.duration, 1)
  if (!Number.isFinite(clip.offset) || clip.offset < 0) throw new Error('源入点须为大于等于 0 的帧数')
}

function checkRange(seq: Sequence, asset: Asset, clip: Clip) {
  checkTiming(clip)
  const end = retimePlan(clip).sourceEnd
  if (asset.kind !== 'image' && asset.duration !== undefined && end > mediaFrames(seq, asset) + 1e-9) {
    throw new Error(`片段超出素材时长：${asset.name}，可用源范围 0–${mediaFrames(seq, asset) - 1} 帧，当前需要到第 ${Math.ceil(end) - 1} 帧`)
  }
}

function normalize(track: Track) {
  track.id ||= randomUUID()
  track.name ||= names[track.kind]
  track.start = frame(track.start ?? 0)
  track.clips ??= []
  if (!ai(track)) {
    track.clips.sort((a, b) => a.start - b.start)
    if (track.clips.length) {
      track.start = track.clips[0].start
      track.duration = track.clips.reduce((end, c) => Math.max(end, c.start + c.duration), 0) - track.start
    } else {
      // A lane that lost its last clip no longer owns the old in-point.
      // New empty lanes and OTIO gaps may have a deliberate insertion point.
      if (track.duration) track.start = 0
      track.duration = 0
    }
    return
  }
  if (track.clips.length) throw new Error('AI 轨道使用整轨生成，普通片段请放到普通轨道')
  frame(track.duration, 1)
  if (track.modelSpec?.model !== track.model || track.mode === 'animatic' && track.modelSpec?.mode === 't2v') delete track.modelSpec
  track.director ??= { prompt: '' }
  if (track.kind === 'aiAudio') {
    (track.cues ??= []).sort((a, b) => a.at - b.at)
  } else {
    track.frames ??= []
    track.shots ??= []
    track.frames.sort((a, b) => a.at - b.at)
    track.shots.sort((a, b) => a.start - b.start)
    if (track.shots[0]?.start !== 0) track.shots.unshift({ id: randomUUID(), start: 0, prompt: '' })
  }
}

export function modelDurations(track: Track) {
  if (track.mode === 'tts' || track.mode === 'sfx') return
  const spec = track.modelSpec
  if (spec?.model !== track.model || !spec?.durations?.length) return
  if (spec.mode === 't2v' && (track.mode === 'animatic' || track.director?.assetIds?.length
    || track.shots?.some(s => s.start < track.duration && s.assetIds?.length)
    || track.frames?.some(f => f.at < track.duration && (f.submit || f.assetIds?.some(id => id !== f.assetId))))) return
  return spec.durations
}

function durationSteps(track: Track, snap: Args['snap']) {
  if (snap === false || Array.isArray(snap)) return snap
  return modelDurations(track) ?? (track.model || track.mode === 'tts' || track.mode === 'sfx' ? false : snap)
}

function resize(seq: Sequence, track: Track, args: Args) {
  if (!ai(track)) throw new Error('请裁切普通轨道中的片段')
  const duration = snapDuration(seq, frame(args.duration, 1), durationSteps(track, args.snap))
  const delta = track.duration - duration
  if (args.head) track.start = frame(track.start + delta)
  // Right trims leave all marks in place, including those beyond the end.
  if (args.scale || args.head) {
    resizeResult(track, duration, args.scale)
    const marks = trackMarks(track), hidden: HeadTrim = {}
    const scale = (at: number) => Math.round(at * duration / track.duration)
    const position = (at: number) => {
      if (!args.scale) return at - delta
      if (at < 0) return Math.min(-1, scale(at))
      return at < track.duration ? Math.min(duration - 1, scale(at)) : scale(at)
    }
    if (track.shots) {
      // Continue the shot spanning the new head. Only its original start is hidden,
      // so edits to the visible direction survive another trim or extension.
      const opening = track.shots.find(s => s.start === 0)
      if (opening && track.headTrim?.opening !== undefined) opening.start = track.headTrim.opening
      const shots = marks.shots.sort((a, b) => a.start - b.start)
      for (const shot of shots) shot.start = position(shot.start)
      const openingCut = shots.findIndex(s => s.start === 0)
      const count = openingCut >= 0 ? openingCut : shots.findLastIndex(s => s.start < 0)
      if (count > 0) hidden.shots = shots.splice(0, count)
      if (shots[0]?.start < 0) {
        hidden.opening = shots[0].start
        shots[0].start = 0
      }
      track.shots = shots
    }
    function shift<T extends { at: number; duration?: number }>(marks: T[]) {
      const before: T[] = [], visible: T[] = []
      for (const mark of marks) {
        const at = position(mark.at)
        if (args.scale && mark.duration !== undefined) mark.duration = Math.max(1, scale(mark.at + mark.duration) - at)
        mark.at = at
        if (at < 0) before.push(mark)
        else visible.push(mark)
      }
      return [before.length ? before : undefined, visible] as const
    }
    if (track.frames) [hidden.frames, track.frames] = shift(marks.frames)
    if (track.cues) [hidden.cues, track.cues] = shift(marks.cues)
    if (hidden.shots || hidden.frames || hidden.cues || hidden.opening !== undefined) track.headTrim = hidden
    else delete track.headTrim
  }
  track.duration = duration
}

// One ordinary track per stream. An AI source owns its soundtrack until it is unlinked or converted.
function pair(seq: Sequence, video: Track, asset: Asset, source: Clip) {
  if (asset.kind !== 'video') return
  if (!asset.audioStreams) { delete source.link; return }
  const { start, duration, offset, assetId } = source
  const streams = new Set<number>()
  if (source.link) for (const { track, clip } of members(seq, [source])) {
    if (track.kind !== 'audio' || clip.assetId !== assetId) continue
    streams.add(clip.stream ?? 0)
    if (ai(video)) track.linkedTrackId = video.id
  }
  const link = source.link ??= randomUUID()
  const index = seq.tracks.indexOf(video) + 1
  for (let stream = 0; stream < asset.audioStreams; stream++) {
    if (streams.has(stream)) continue
    const clip: Clip = { id: randomUUID(), start, duration, offset, assetId, link, stream }
    if (source.speed !== undefined) clip.speed = source.speed
    if (source.speedKeys) clip.speedKeys = structuredClone(source.speedKeys)
    const audio: Track = { id: randomUUID(), name: `原声 ${stream + 1} · ${asset.name}`, kind: 'audio', start, duration, clips: [clip] }
    if (ai(video)) audio.linkedTrackId = video.id
    seq.tracks.splice(index + stream, 0, audio)
  }
}

function removeSoundtrack(seq: Sequence, link: string, keep?: Asset) {
  seq.tracks = seq.tracks.filter(sound => {
    if (sound.kind !== 'audio') return true
    const retired = (c: Clip) => c.link === link && (!keep || c.assetId !== keep.id || (c.stream ?? 0) >= (keep.audioStreams ?? 0))
    if (!sound.clips.some(retired)) return true
    editable(sound)
    sound.clips = sound.clips.filter(c => !retired(c))
    if (sound.linkedTrackId === link) delete sound.linkedTrackId
    return sound.clips.length > 0
  })
}

// Align a full save with the picture, and flush AI timing before a later unlink/convert in the same batch.
function syncSoundtracks(seq: Sequence, owners = seq.tracks) {
  const pictures = new Map<string, Pick<Clip, 'start' | 'duration' | 'offset' | 'speed' | 'speedKeys'>>()
  for (const track of owners) {
    if (track.kind === 'aiVideo' && track.selectedId) pictures.set(track.id, resultClip(track, track.selectedId))
    if (track.kind === 'video') for (const c of track.clips) if (c.link) pictures.set(c.link, c)
  }
  for (const sound of seq.tracks) {
    if (sound.kind !== 'audio') continue
    if (sound.linkedTrackId && !sound.clips.some(c => c.link === sound.linkedTrackId)) delete sound.linkedTrackId
    for (const clip of sound.clips) {
      const source = clip.link && pictures.get(clip.link)
      if (!source || (clip.start === source.start && clip.duration === source.duration && clip.offset === source.offset
        && clip.speed === source.speed && isDeepStrictEqual(clip.speedKeys, source.speedKeys))) continue
      editable(sound)
      clip.start = source.start
      clip.duration = source.duration
      clip.offset = source.offset
      clip.speed = source.speed
      clip.speedKeys = structuredClone(source.speedKeys)
    }
  }
}

function choose(seq: Sequence, track: Track, asset: Asset, pairAudio = true) {
  if (!ai(track) || asset.kind !== (track.kind === 'aiVideo' ? 'video' : 'audio')) throw new Error('生成结果和 AI 轨道类型不匹配')
  track.versions ??= []
  if (!track.versions.includes(asset.id)) track.versions.push(asset.id)
  track.selectedId = asset.id
  if (asset.kind === 'video' && pairAudio) {
    removeSoundtrack(seq, track.id, asset)
    pair(seq, track, asset, { ...resultClip(track, asset.id), link: track.id })
  }
}

function convert(seq: Sequence, track: Track, asset: Asset, { id, targetTrackId, start = track.start }: Args) {
  // Keep the storyboard and its version history on the original track; hand its sound to the editable copy.
  const clip = { ...resultClip(track, asset.id), id: randomUUID(), start: frame(start) }
  if (targetTrackId === undefined) {
    const ordinary: Track = { id: id ?? randomUUID(), name: track.name, kind: asset.kind, start, duration: clip.duration, clips: [clip] }
    if (track.kind === 'aiAudio') ordinary.solo = track.solo
    seq.tracks.splice(seq.tracks.indexOf(track) + 1, 0, ordinary)
  } else {
    const target = item(seq.tracks, targetTrackId, '目标轨道')
    editable(target)
    if (target.kind !== asset.kind || target.linkedTrackId) throw new Error('请将生成结果放到同类型的普通轨道')
    target.clips.push(clip)
  }
  for (const sound of seq.tracks) {
    if (sound.linkedTrackId !== track.id) continue
    editable(sound)
    for (const c of sound.clips) if (c.link === track.id) {
      c.link = clip.link ??= randomUUID()
      c.start += start - track.start
    }
    delete sound.linkedTrackId
  }
  if (track.kind === 'aiAudio') {
    delete track.solo
    track.muted = true
  } else track.hidden = true
}

function selectedClips(seq: Sequence, ids?: string[]) {
  if (!Array.isArray(ids) || !ids.length) throw new Error('请选择片段')
  const wanted = new Set(ids)
  const selected = new Map<string, Clip>()
  for (const track of seq.tracks) for (const clip of track.clips) {
    if (!wanted.has(clip.id)) continue
    if (selected.has(clip.id)) throw new Error(`片段 ID 重复：${clip.id}`)
    selected.set(clip.id, clip)
  }
  return Array.from(wanted, id => item(selected, id, '片段'))
}

function editClip(seq: Sequence, track: Track, op: string, args: Args, assets: Assets) {
  if (ai(track)) throw new Error('请先将生成结果转为普通轨道')
  if (track.linkedTrackId && op !== 'clip.unlink') throw new Error('请先解绑 AI 原声，或编辑对应的 AI 轨道')
  if (op === 'clip.add') {
    const asset = item(assets, args.assetId, '素材')
    if (track.kind !== asset.kind) throw new Error('素材和轨道类型不匹配')
    const offset = args.offset ?? 0
    const duration = args.duration ?? retimeDuration(mediaFrames(seq, asset) - offset, args)
    const clip: Clip = { id: args.id ?? randomUUID(), assetId: asset.id, start: args.start ?? track.start, duration, offset }
    if (args.speed !== undefined) clip.speed = args.speed
    if (args.speedKeys) clip.speedKeys = args.speedKeys
    checkRange(seq, asset, clip)
    track.clips.push(clip)
    pair(seq, track, asset, clip)
    return
  }
  const source = item(track.clips, args.clipId ?? args.id, '片段')
  if (op === 'clip.move') return editGroup(seq, [source], 'clips.move', frame(args.start) - source.start)
  if (op === 'clip.remove') return editGroup(seq, [source], 'clips.remove')
  if (op !== 'clip.split' && op !== 'clip.unlink') {
    if (op === 'clip.trim' && args.start !== undefined) frame(args.start)
    return trim(seq, { track, clip: source }, op, args, c => checkRange(seq, item(assets, c.assetId, '素材'), c))
  }
  const rightLink = op === 'clip.split' && source.link ? randomUUID() : undefined
  for (const { track: t, clip } of members(seq, [source])) {
    editable(t)
    if (t.linkedTrackId) {
      if (op !== 'clip.unlink') throw new Error('请先解绑 AI 原声，或编辑对应的 AI 轨道')
      editable(item(seq.tracks, t.linkedTrackId, 'AI 轨道'))
    }
    switch (op) {
      case 'clip.split': {
        const at = frame(args.at)
        const length = at - clip.start
        if (length <= 0 || length >= clip.duration) throw new Error('请在片段内部切分')
        const right = retimeRange(clip, length, clip.duration - length)
        if (t.kind === 'image') right.offset = 0
        const left = retimeRange(clip, 0, length)
        const continued = { ...clip, ...right, ...animationClock(clip, right.offset, length),
          ...sliceFades(clip, length, clip.duration), id: randomUUID(), link: rightLink }
        if (clip.transition) {
          continued.transition = entrance(clip, undefined, length)
          clip.transition = entrance(clip)
        }
        t.clips.push(continued)
        Object.assign(clip, animationClock(clip, left.offset, 0), sliceFades(clip, 0, length), left)
        break
      }
      case 'clip.unlink': delete clip.link; delete t.linkedTrackId; break
    }
  }
}

function mark<T extends { id: string }>(items: T[], op: string, args: Partial<T>, defaults: Omit<T, 'id'>, position: keyof T) {
  if (op.endsWith('.remove')) {
    const value = item(items, args.id, '标记')
    items.splice(items.indexOf(value), 1)
    return
  }
  const old = items.find(m => m.id === args.id) ?? items.find(m => (!args.id || op === 'shot.set') && m[position] === args[position])
  if (old) Object.assign(old, args)
  else items.push({ ...defaults, id: args.id ?? randomUUID(), ...args } as T)
}

function settings(track: Track, args: Args) {
  for (const key of ['name', 'locked', 'hidden', 'muted', 'solo', 'director', 'model', 'modelSpec', 'mode', 'resolution', 'preview'] as const) {
    if (key in args) Object.assign(track, { [key]: args[key] })
  }
}

function edit(seq: Sequence, { op, args }: CreationCommand, assets: Assets) {
  const { trackId, ...a } = args as Args
  if (op === 'clips.move' || op === 'clips.copy' || op === 'clips.remove') {
    const target = trackId === undefined || op === 'clips.remove' ? undefined : item(seq.tracks, trackId, '轨道')
    if (target && ai(target)) throw new Error('请选择普通轨道')
    return editGroup(seq, selectedClips(seq, a.ids), op, a.delta, target)
  }
  if (op === 'track.add') {
    if (!a.kind || !Object.hasOwn(names, a.kind)) throw new Error('请选择轨道类型')
    const track: Track = { id: a.id ?? randomUUID(), kind: a.kind, name: names[a.kind], start: frame(a.start ?? 0), duration: 0, clips: [] }
    settings(track, a)
    if (ai(track)) track.duration = snapDuration(seq, a.duration ?? secondsToFrames(seq, 15), durationSteps(track, a.snap))
    normalize(track)
    seq.tracks.push(track)
    return
  }
  const track = item(seq.tracks, trackId, '轨道')
  if (op === 'track.set') {
    if (track.locked && a.locked !== false && Object.keys(a).some(key => !['locked', 'hidden', 'muted', 'solo'].includes(key))) editable(track)
    return settings(track, a)
  }
  editable(track)
  if (op.startsWith('clip.')) return editClip(seq, track, op, a, assets)
  switch (op) {
    case 'track.move': {
      normalize(track)
      const start = frame(a.start)
      const delta = start - track.start
      if (track.linkedTrackId) throw new Error('请先解绑 AI 原声，或移动对应的 AI 轨道')
      editGroup(seq, track.clips, 'clips.move', delta)
      track.start = start
      if (track.kind === 'aiVideo') syncSoundtracks(seq, [track])
      break
    }
    case 'track.resize':
      resize(seq, track, a)
      if (track.kind === 'aiVideo') syncSoundtracks(seq, [track])
      break
    case 'track.remove': {
      if (track.kind === 'aiVideo') removeSoundtrack(seq, track.id)
      if (track.linkedTrackId) editable(item(seq.tracks, track.linkedTrackId, 'AI 轨道'))
      seq.tracks.splice(seq.tracks.indexOf(track), 1)
      const rest = members(seq, track.clips)
      const sounds = new Set(rest.filter(m => m.track.kind === 'audio').map(m => m.clip.link))
      for (const member of rest) {
        if (track.kind === 'audio' && sounds.has(member.clip.link)) continue
        editable(member.track)
        delete member.clip.link
      }
      break
    }
    case 'shot.set': case 'shot.remove':
      if (track.kind !== 'aiVideo') throw new Error('请选择 AI 视频轨道')
      mark<Shot>(track.shots ??= [], op, a, { start: 0, prompt: '' }, 'start')
      break
    case 'frame.set': case 'frame.remove':
      if (track.kind !== 'aiVideo') throw new Error('请选择 AI 视频轨道')
      mark<Keyframe>(track.frames ??= [], op, a, { at: 0, prompt: '', assetId: '', submit: true }, 'at')
      break
    case 'cue.set': case 'cue.remove':
      if (track.kind !== 'aiAudio') throw new Error('请选择 AI 音频轨道')
      mark<AudioCue>(track.cues ??= [], op, a, { at: 0, text: '' }, 'at')
      break
    case 'version.select': case 'version.convert': {
      const asset = item(assets, a.assetId ?? track.selectedId, '生成结果')
      // Dropping the current take only transfers still-paired streams. Explicit selection can recreate them.
      const drop = op === 'version.convert' && (a.targetTrackId !== undefined || a.start !== undefined)
      choose(seq, track, asset, !drop || asset.id !== track.selectedId)
      track.preview = false
      if (op === 'version.convert') convert(seq, track, asset, a)
      break
    }
    default: throw new Error(`未知时间线操作：${op}`)
  }
}

function checkPositions(list: number[]) {
  let previous = -1
  for (const position of list) {
    if (frame(position) === previous) throw new Error('两个标记落在同一帧，请调整位置或时长')
    previous = position
  }
}

function finish(seq: Sequence, byId: Assets) {
  syncSoundtracks(seq)
  for (const track of seq.tracks) {
    normalize(track)
    if (track.kind === 'aiVideo') {
      checkPositions(track.shots!.map(s => s.start))
      checkPositions(track.frames!.map(f => f.at))
      for (const key of track.frames!) if (byId.get(key.assetId)?.kind !== 'image') throw new Error('请给预览帧选择图片')
    } else if (track.kind === 'aiAudio') {
      for (const cue of track.cues!) {
        frame(cue.at)
        if (cue.duration !== undefined) frame(cue.duration, 1)
      }
    } else {
      for (const clip of track.clips) {
        const asset = byId.get(clip.assetId)
        if (!asset || (asset.kind !== track.kind && !(track.kind === 'audio' && asset.kind === 'video' && asset.audioStreams))) {
          throw new Error('片段素材与轨道类型不匹配')
        }
        if (clip.speed !== undefined || clip.speedKeys?.length) checkRange(seq, asset, clip)
        else checkTiming(clip)
      }
    }
  }
  seq.updatedAt = Date.now()
}

// A full save or a rebased edit must respect the same locks as individual cuts.
// Visibility and audio monitoring remain available on a locked lane.
export function checkTrackLocks(previous: Sequence, next: Sequence) {
  const content = ({ hidden, muted, solo, locked, ...rest }: Track) => rest
  const locked = previous.tracks.filter(t => t.locked)
  if (!locked.length) return
  const tracks = new Map(next.tracks.map(t => [t.id, t]))
  for (const old of locked) {
    const track = tracks.get(old.id)
    if (track?.locked === false) continue
    if (!track || !isDeepStrictEqual(content(old), content(track))) editable(old)
  }
}

function save(seq: Sequence, old: Sequence | undefined, assets: Assets) {
  seq.id ||= randomUUID()
  seq.name ||= '短片'
  seq.fps = frame(seq.fps ?? 30, 1)
  seq.fpsDen = frame(seq.fpsDen ?? 1, 1)
  seq.width = frame(seq.width ?? 1920, 1)
  seq.height = frame(seq.height ?? 1080, 1)
  seq.sampleRate = frame(seq.sampleRate ?? 48000, 1)
  seq.tracks ??= []
  // GPUI may supply the streams itself. Only complete new sources, never re-link an independent edit on save.
  for (const track of seq.tracks) normalize(track)
  for (const track of old?.tracks ?? []) {
    if (track.kind === 'aiVideo' && track.selectedId && !seq.tracks.some(t => t.id === track.id && t.selectedId)) {
      removeSoundtrack(seq, track.id)
    }
  }
  // A lane change keeps the clip identity, including any intentionally detached streams.
  const originals = new Map(old?.tracks.flatMap(t => t.clips.map(c => [`${t.kind}:${c.id}`, c] as const)))
  for (const track of [...seq.tracks]) {
    const previous = old?.tracks.find(t => t.id === track.id)
    if (ai(track) && track.selectedId) choose(seq, track, item(assets, track.selectedId, '生成结果'), previous?.selectedId !== track.selectedId)
    for (const clip of track.clips) {
      const before = originals.get(`${track.kind}:${clip.id}`)
      // Editing one fade re-anchors just that edge to the visible clip.
      if (before && before.fadeIn !== clip.fadeIn) delete clip.fadeInElapsed
      if (before && before.fadeOut !== clip.fadeOut) delete clip.fadeOutTail
      if (before?.transition && clip.transition && (before.transition.duration !== clip.transition.duration ||
        before.transition.kind !== clip.transition.kind)) delete clip.transition.elapsed
      if (track.kind !== 'video' || before?.assetId === clip.assetId) continue
      const asset = item(assets, clip.assetId, '素材')
      if (before?.link) removeSoundtrack(seq, before.link, asset)
      pair(seq, track, asset, clip)
    }
  }
}

/** The project owner commits the complete batch as one revision. No intermediate sequence escapes on failure. */
export function applyTimelineEdit(project: CreationProject, op: string, args: Record<string, unknown>): void {
  let sequence: Sequence
  const assets = new Map(project.assets.map(a => [a.id, a]))
  if (op === 'sequences.save') {
    sequence = structuredClone(args.sequence as Sequence)
    save(sequence, project.sequences.find(s => s.id === sequence.id), assets)
  } else if (op === 'timeline.edit') {
    sequence = structuredClone(item(project.sequences, args.sequenceId, '短片'))
    for (const command of structuredClone(args.edits as CreationCommand[])) edit(sequence, command, assets)
  } else throw new Error(`未知短片操作：${op}`)
  finish(sequence, assets)
  const index = project.sequences.findIndex(s => s.id === sequence.id)
  if (index < 0) project.sequences.push(sequence)
  else {
    if (op === 'sequences.save') checkTrackLocks(project.sequences[index], sequence)
    project.sequences[index] = sequence
  }
}

export function selectVersion(project: CreationProject, sequenceId: string, trackId: string, assetId: string): void {
  applyTimelineEdit(project, 'timeline.edit', { sequenceId, edits: [{ op: 'version.select', args: { trackId, assetId } }] })
}
