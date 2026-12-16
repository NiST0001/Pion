import { isDeepStrictEqual } from 'node:util'
import type { OpenProject } from '../../shared/creation'
import { owner, subject } from './lanes'
import { trackMarks } from './timeline'

/** Keep the original IDs until transferAssets remaps the track, takes and their receipts together. */
export function trackSelection(open: OpenProject, args: Record<string, unknown>): OpenProject {
  const sequence = open.project.sequences.find(s => s.id === args.sequenceId)
  if (!sequence) throw new Error('找不到视频')
  const track = subject(sequence, args.trackId)
  if (!track || (track.kind !== 'aiVideo' && track.kind !== 'aiAudio')) throw new Error('请选择视频或音频生成片段')

  const lane = owner(sequence, track.id)!
  const tracks = [lane === track ? track : { ...lane, clips: [], generations: [track], start: track.start, duration: track.duration }]
  if (track.kind === 'aiVideo') {
    for (const sound of sequence.tracks) {
      if (sound.kind !== 'audio') continue
      const clips = sound.clips.filter(clip => clip.link === track.id)
      if (clips.length) tracks.push({ ...sound, clips, generations: undefined, linkedTrackId: lane === track ? track.id : undefined, start: track.start, duration: track.duration })
    }
  }
  // Keep the original frame origin so a trimmed head can be extended again in the destination.
  const { id, width, height, fps, fpsDen, sampleRate, updatedAt } = sequence
  const { shots, frames, cues } = trackMarks(track)
  const directions = [track.director, ...shots, ...frames, ...cues]
  const templates = sequence.directorTemplates?.filter(t => directions.some(d => isDeepStrictEqual(t.fields, d?.fields)))
  const selection = { id, name: `${sequence.name} · ${track.name}`, width, height, fps, fpsDen, sampleRate, updatedAt, tracks,
    ...(templates?.length && { directorTemplates: templates }) }
  return { ...open, project: { ...open.project, sequences: [selection] } }
}
