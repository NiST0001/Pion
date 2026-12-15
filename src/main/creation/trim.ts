import { randomUUID } from 'node:crypto'
import { animationClock, retimePlan, retimeRange } from './retime'
import type { Clip, Sequence, Track } from '../../shared/creation'

type Member = { track: Track; clip: Clip }
type Range = Pick<Clip, 'start' | 'duration' | 'offset' | 'speed' | 'speedKeys'>
export type Trim = Partial<Range> & { delta?: number }

// The cut belongs to the AI lane, independent of both the take and the storyboard marks.
export function resultClip({ id, start, duration, resultTiming }: Track, assetId: string): Clip {
  return { id, assetId, start, duration, offset: 0, ...resultTiming }
}

export function resizeResult(track: Track, duration: number, scale?: boolean) {
  if (!track.selectedId || track.preview || track.duration === duration) return
  const clip = resultClip(track, track.selectedId)
  // Scaling holds both source edges. A head trim follows the current speed, including subframes.
  const offset = scale ? clip.offset : Math.max(0, retimeRange(clip, clip.duration - duration, duration).offset)
  const speed = scale ? (retimePlan(clip).sourceEnd - offset) / duration : clip.speed ?? 1
  if (speed !== 1) track.resultTiming = { offset, speed }
  else if (offset) track.resultTiming = { offset }
  else delete track.resultTiming
}

export function editable(track: Track) {
  if (track.locked) throw new Error(`请先解锁轨道：${track.name}`)
}

// A split creates a new link for its right half. Use object identity for independent clips.
const key = (clip: Clip) => clip.link ?? clip

export function members(seq: Sequence, clips: Clip[]): Member[] {
  if (!clips.length) return []
  const keys = new Set(clips.map(key))
  return seq.tracks.flatMap(track => track.clips.filter(c => keys.has(key(c))).map(clip => ({ track, clip })))
}

function editableLane(track: Track) {
  editable(track)
  if (track.linkedTrackId) throw new Error('请先解绑 AI 原声，或编辑对应的 AI 轨道')
}

/** Move each linked group once. The picture changes lanes; its streams keep their own mix and lane. */
export function editGroup(seq: Sequence, clips: Clip[], op: 'clips.move' | 'clips.copy' | 'clips.remove', delta = 0, target?: Track) {
  if (target) editableLane(target)
  if (!Number.isSafeInteger(delta)) throw new Error('片段位移须为整数帧')
  const links = new Map<string, string>()
  const detached = new Map<Track, Set<Clip>>()
  for (const { track, clip } of members(seq, clips)) {
    editableLane(track)
    const to = track.kind === 'audio' && clip.link ? track : target ?? track
    if (to.kind !== track.kind) throw new Error('片段和目标轨道类型不匹配')
    if (op === 'clips.remove' || (op === 'clips.move' && to !== track)) {
      if (!detached.has(track)) detached.set(track, new Set())
      detached.get(track)!.add(clip)
      if (op === 'clips.remove') continue
    }
    const next = op === 'clips.copy' ? structuredClone(clip) : clip
    if (op === 'clips.copy') {
      next.id = randomUUID()
      if (clip.link) {
        if (!links.has(clip.link)) links.set(clip.link, randomUUID())
        next.link = links.get(clip.link)
      }
    }
    next.start += delta
    if (to !== track || next !== clip) to.clips.push(next)
  }
  for (const [track, removed] of detached) track.clips = track.clips.filter(c => !removed.has(c))
}

/** Plan the edit on one lane, then apply each changed range to its linked streams exactly once. */
export function trim(seq: Sequence, selected: Member, op: string, args: Trim, checkRange: (clip: Clip) => void) {
  // Each inserted video may have its own audio lanes. The picture owns the neighboring cuts.
  const { track, clip } = selected.track.kind === 'audio' && selected.clip.link
    ? members(seq, [selected.clip]).find(m => m.track.kind === 'video') ?? selected : selected
  const { start, duration, offset } = clip
  const end = start + duration
  const changes = new Map<string | Clip, Range>()
  const head = (c: Clip, delta: number, length = c.duration - delta): Range => track.kind === 'image'
    ? { start: c.start + delta, duration: length, offset: 0 } : retimeRange(c, delta, length)
  const tail = (c: Clip, delta: number): Range => head(c, 0, c.duration + delta)
  const shift = (c: Clip, delta: number): Range => ({ start: c.start + delta, duration: c.duration, offset: c.offset })
  if (op === 'clip.trim') {
    const range = head(clip, (args.start ?? start) - start, args.duration)
    range.offset = args.offset ?? range.offset
    if (args.speed !== undefined) range.speed = args.speed
    if (args.speedKeys !== undefined) range.speedKeys = args.speedKeys
    changes.set(key(clip), range)
  } else {
    const { delta } = args
    if (delta === undefined || !Number.isSafeInteger(delta)) throw new Error('精剪位移须为整数帧')
    switch (op) {
      case 'clip.slip':
        if (track.kind === 'image') throw new Error('静态图片没有可滑动的源入点')
        changes.set(key(clip), { start, duration, offset: offset + delta })
        break
      case 'clip.ripple':
        changes.set(key(clip), tail(clip, delta))
        for (const c of track.clips) if (c.start >= end) changes.set(key(c), shift(c, delta))
        break
      case 'clip.roll': case 'clip.slide': {
        const right = track.clips.find(c => c.start === end)
        if (!right) throw new Error('右侧需要紧邻的片段')
        changes.set(key(right), head(right, delta))
        if (op === 'clip.roll') changes.set(key(clip), tail(clip, delta))
        else {
          const left = track.clips.find(c => c.start + c.duration === start)
          if (!left) throw new Error('左侧需要紧邻的片段')
          changes.set(key(left), tail(left, delta))
          changes.set(key(clip), shift(clip, delta))
        }
        break
      }
      default: throw new Error(`未知片段操作：${op}`)
    }
  }
  for (const t of seq.tracks) for (const c of t.clips) {
    const range = changes.get(key(c))
    if (!range) continue
    editableLane(t)
    const retimed = range.offset !== c.offset || range.duration !== c.duration || 'speed' in range || 'speedKeys' in range
    if (retimed) Object.assign(c, animationClock(c, range.offset, range.start - c.start))
    Object.assign(c, range)
    if (range.speedKeys) c.speedKeys = structuredClone(range.speedKeys)
    if (retimed) checkRange(c)
  }
}
