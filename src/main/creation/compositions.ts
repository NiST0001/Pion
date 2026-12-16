import type { Asset, Clip, CreationProject, Sequence, Track } from '../../shared/creation'
import { entrance, mapAnimation } from './effects'
import { sliceFades } from './fades'
import { animationClock, retimeRange } from './retime'
import { localFrames } from './lanes'
import { storyboardFrames } from './storyboard'
import { resultClip } from './trim'

type Composition = NonNullable<Sequence['compositions']>[number]
type Window = { origin: number; first: number; end: number; picture: boolean; sound: boolean }
const audio = (t: Track) => t.kind === 'audio' || t.kind === 'aiAudio'

// AI results have separate soundtrack lanes. In a local composition all storyboard marks participate.
export function trackClips(track: Track): Clip[] {
  if (track.generations?.length) {
    const takes = track.generations.filter(g => !g.hidden && !g.muted).flatMap(trackClips)
    return track.clips.concat(takes).sort((a, b) => a.start - b.start)
  }
  if (track.kind !== 'aiVideo' && track.kind !== 'aiAudio') return track.clips
  const { id, start, selectedId } = track
  if (selectedId && !track.preview) return [resultClip(track, selectedId)]
  if (track.kind === 'aiAudio') return []
  return storyboardFrames(track).flatMap(frame => frame.assetId ? [{
    id: `${id}:${frame.start}`, assetId: frame.assetId, start: start + frame.start, duration: frame.duration, offset: 0,
    ...(track.effects?.length && { effects: track.effects, animationShift: frame.start })
  }] : [])
}

// The first angle owns the opening until an explicit cut. A replacement at the same tick wins.
function cuts(part: Composition) {
  const changes = new Map([[0, part.angles[0]?.id ?? '']])
  for (const { at, angleId } of part.cuts) if (at >= 0 && at < part.duration) changes.set(at, angleId)
  const ordered = [...changes].sort(([a], [b]) => a - b)
  return ordered.filter(([, id], i) => id !== ordered[i - 1]?.[1])
}

// The renderer first samples the media at the destination rate. Convert source offsets and
// speed-key positions into that same clock before slicing, including reverse and mixed speeds.
function slice(clip: Clip, window: Window, ratio: number, fit: number, seq: Sequence, root: Sequence, asset?: Asset): Clip | undefined {
  const position = (frame: number) => Math.round(window.origin + frame * ratio)
  const start = position(clip.start), end = position(clip.start + clip.duration)
  const first = Math.max(window.first, start), last = Math.min(window.end, end)
  if (last <= first) return
  const local = first - start
  const timing = retimeRange({ start, duration: end - start, offset: clip.offset * ratio, speed: clip.speed,
    speedKeys: clip.speedKeys?.map(key => ({ ...key, at: position(clip.start + key.at) - start })) }, local, last - first)
  const tick = (at: number) => position(clip.start + at)
  const out = { ...clip, ...timing, ...animationClock(clip, timing.offset, local, ratio), ...sliceFades(clip, first, last, tick) }
  if (clip.transition) out.transition = entrance(clip, tick, first)
  if (clip.x) out.x = clip.x * fit
  if (clip.y) out.y = clip.y * fit
  let scaleFit = 1
  if (asset?.width && asset.height && seq.width * root.height !== root.width * seq.height) {
    const { width, height } = asset
    const scale = (s: Sequence) => Math.min(s.width / width, s.height / height)
    scaleFit = fit * scale(seq) / scale(root)
    out.scale = (clip.scale ?? 1) * scaleFit
  }
  if (ratio !== 1 && clip.effects) out.effects = clip.effects.map(effect => !effect.keys ? effect : {
    ...effect, keys: effect.keys.map(point => ({ ...point, at: Math.round(point.at * ratio) }))
  })
  if (clip.animation) out.animation = mapAnimation(clip.animation, ratio, fit, scaleFit)
  return out
}

/** Expand only into the render plan. Keep the project and all editable sequence references intact. */
export function compose(project: CreationProject, sequence: Sequence): Sequence {
  if (!sequence.compositions?.length) return sequence
  const sources = new Map(project.sequences.map(s => [s.id, s]))
  const assets = new Map(project.assets.map(a => [a.id, a]))
  const path = new Set<string>()
  const tracks: Track[] = [], captions = sequence.captions?.slice() ?? []
  const footage = new Map<Track, Clip[]>()
  let visit = 0

  function expand(seq: Sequence, window: Window) {
    if (path.has(seq.id)) throw new Error(`视频循环嵌套：${seq.name}`)
    path.add(seq.id)
    // Keep the origin fractional through nested edits. Round absolute boundaries only on the root clock.
    const ratio = sequence.fps * seq.fpsDen / (sequence.fpsDen * seq.fps)
    const position = (frame: number) => Math.round(window.origin + frame * ratio)
    const solo = seq.tracks.some(t => audio(t) && t.solo)
    const sound = window.sound && !solo
    // The most recently placed composition overlays earlier ones and the original picture.
    for (const part of seq.compositions?.toReversed() ?? []) {
      const first = Math.max(window.first, position(part.start))
      const end = Math.min(window.end, position(part.start + part.duration))
      if (end <= first || (!window.picture && !sound)) continue
      const angles = new Map(part.angles.map(a => [a.id, a]))
      function play(id: string, span: Omit<Window, 'origin'>) {
        if (span.first >= span.end) return
        const angle = angles.get(id)
        if (!angle) throw new Error(`找不到「${part.name}」的机位：${id}`)
        const source = sources.get(angle.sequenceId)
        if (!source) throw new Error(`找不到嵌套视频：${angle.sequenceId}`)
        expand(source, { ...span, origin: window.origin + (part.start - angle.offset) * ratio })
      }
      // Absent: follow picture. Empty: muted. A pinned mix runs continuously across picture cuts.
      if (sound && part.audioId) play(part.audioId, { first, end, picture: false, sound: true })
      const follow = sound && part.audioId === undefined
      if (!window.picture && !follow) continue
      const shots = cuts(part)
      shots.forEach(([at, id], index) => play(id, { picture: window.picture, sound: follow,
        first: Math.max(first, position(part.start + at)),
        end: Math.min(end, position(part.start + (shots[index + 1]?.[0] ?? part.duration))) }))
    }
    path.delete(seq.id)
    if (seq === sequence) return
    const prefix = `nested:${visit++}:`
    const fit = Math.min(sequence.width / seq.width, sequence.height / seq.height)
    for (const t of seq.tracks) {
      if (audio(t) ? !window.sound || t.muted || (solo && !t.solo) : !window.picture || t.hidden) continue
      let originals = footage.get(t)
      if (!originals) {
        originals = trackClips(localFrames(t))
        footage.set(t, originals)
      }
      const clips: Clip[] = []
      for (const clip of originals) {
        const out = slice(clip, window, ratio, fit, seq, sequence, assets.get(clip.assetId))
        if (!out) continue
        out.id = prefix + clip.id
        if (clip.link) out.link = prefix + clip.link
        clips.push(out)
      }
      if (!clips.length) continue
      const start = clips[0].start
      const duration = clips.reduce((end, c) => Math.max(end, c.start + c.duration), start) - start
      const kind = t.kind === 'aiVideo' ? (t.selectedId && !t.preview ? 'video' : 'image') : t.kind === 'aiAudio' ? 'audio' : t.kind
      // Resolve solo inside its own sequence; forwarding it would mute unrelated tracks in the parent.
      tracks.push({ id: prefix + t.id, name: t.name, kind, start, duration, clips })
    }
    if (window.picture) for (const cue of seq.captions ?? []) {
      const start = Math.max(window.first, position(cue.start))
      const end = Math.min(window.end, position(cue.start + cue.duration))
      if (end > start) captions.push({ ...cue, id: prefix + cue.id, start, duration: end - start,
        size: cue.size && Math.max(1, Math.round(cue.size * fit)) })
    }
  }

  const end = sequence.compositions.reduce((last, p) => Math.max(last, p.start + p.duration), 0)
  expand(sequence, { origin: 0, first: 0, end, picture: true, sound: true })
  tracks.push(...sequence.tracks)
  // Empty ordinary tracks carry timing in the renderer, even when the last angle ends early.
  if (!tracks.some(t => t.start + t.duration >= end)) {
    tracks.push({ id: `nested:${visit}:end`, kind: 'video', name: '', clips: [], start: 0, duration: end })
  }
  return { ...sequence, tracks, captions, compositions: undefined }
}
