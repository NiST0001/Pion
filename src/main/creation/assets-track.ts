import { isDeepStrictEqual } from 'node:util'
import type { OpenProject } from '../../shared/creation'
import { trackMarks } from './timeline'

/** Keep the original IDs until transferAssets remaps the track, takes and their receipts together. */
export function trackSelection(open: OpenProject, args: Record<string, unknown>): OpenProject {
  const sequence = open.project.sequences.find(s => s.id === args.sequenceId)
  if (!sequence) throw new Error('找不到短片')
  const track = sequence.tracks.find(t => t.id === args.trackId)
  if (!track || (track.kind !== 'aiVideo' && track.kind !== 'aiAudio')) throw new Error('请选择 AI 视频轨或 AI 音频轨')

  const tracks = [track]
  if (track.kind === 'aiVideo') {
    for (const sound of sequence.tracks) {
      if (sound.kind !== 'audio') continue
      const clips = sound.clips.filter(clip => clip.link === track.id)
      if (clips.length) tracks.push({ ...sound, clips, linkedTrackId: track.id, start: track.start, duration: track.duration })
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
