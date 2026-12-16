import type { LaneKind, Sequence, Track, TrackKind } from '../../shared/creation'

export const ai = (block: Track) => block.kind === 'aiVideo' || block.kind === 'aiAudio'
export const laneKind = (kind: TrackKind): LaneKind => kind === 'audio' || kind === 'aiAudio' ? 'audio' : 'video'

// Keep the storyboard ID: finished and in-flight jobs, soundtrack links and
// comparison requests already use it. Opening an old project never writes it.
export function lanes(sequence: Sequence): Sequence {
  if (!sequence.tracks.some(t => ai(t) || t.kind === 'image' || t.linkedTrackId)) return sequence
  return { ...sequence, tracks: sequence.tracks.map(track => {
    if (track.linkedTrackId) {
      // The individual stream link, not a whole audio lane, now follows the picture.
      const { linkedTrackId, ...sound } = track
      return sound
    }
    if (!ai(track)) return track.kind === 'image' ? { ...track, kind: 'video' as const } : track
    const { locked, hidden, muted, solo, ...block } = track
    const lane: Track = { id: `lane:${track.id}`, kind: laneKind(track.kind), name: track.name,
      start: track.start, duration: track.duration, clips: [], generations: [block] }
    if (locked !== undefined) lane.locked = locked
    if (hidden !== undefined) lane.hidden = hidden
    if (muted !== undefined) lane.muted = muted
    if (solo !== undefined) lane.solo = solo
    return lane
  }) }
}

export function sources(sequence: Sequence) {
  return sequence.tracks.flatMap(t => t.generations?.length ? [t, ...t.generations] : [t])
}

export function owner(sequence: Sequence, id: unknown) {
  return sequence.tracks.find(t => t.id === id || t.generations?.some(g => g.id === id))
}

export function subject(sequence: Sequence, id: unknown) {
  const lane = owner(sequence, id)
  return lane?.id === id ? lane : lane?.generations?.find(g => g.id === id)
}

export function localFrames(track: Track): Track {
  if (track.generations?.length) return { ...track, generations: track.generations.map(localFrames) }
  return track.kind === 'aiVideo' ? { ...track, frames: track.frames?.map(f => ({ ...f, submit: true })) } : track
}
