import { link, mkdir } from 'node:fs/promises'
import { basename, dirname, resolve } from 'node:path'
import type { OpenProject, Sequence, Track } from '../../shared/creation'
import { sources } from './lanes'
import { renderPreview } from './render'

type Item = { id: string; name: string; file?: string; error?: string }

export async function compareFrames(open: OpenProject, args: Record<string, unknown>) {
  const { project } = open
  const { frame, trackId, compositionId } = args
  const sequence = project.sequences.find(s => s.id === args.sequenceId)
  if (!sequence) throw new Error('请选择视频')
  if ((trackId === undefined) === (compositionId === undefined)) throw new Error('请选择一个视频生成片段或嵌套段进行对比')
  if (typeof frame !== 'number' || !Number.isSafeInteger(frame) || frame < 0) throw new Error('对比位置须为非负整数帧')
  const track = sources(sequence).find(t => t.id === trackId && t.kind === 'aiVideo')
  const part = sequence.compositions?.find(c => c.id === compositionId)
  const target = track ?? part
  if (!target || frame < target.start || frame >= target.start + target.duration) {
    throw new Error('请选择播放头所在的视频生成片段或嵌套段')
  }

  const items: Item[] = []
  const cache = resolve(dirname(open.entry.file), 'Cache', 'Compare')
  await mkdir(cache, { recursive: true })
  const add = async (id: string, name: string, tracks: Track[], compositions: Sequence['compositions'] = []) => {
    // Replace only the root picture. Nested edits, rate conversion and AI result timing use the monitor's clock.
    const sequences = project.sequences.map(s => s === sequence ? { ...s, tracks, compositions, captions: [] } : s)
    try {
      const still = await renderPreview({ ...open, project: { ...project, sequences } }, sequence.id, frame)
      // Pin each PNG before the next view can evict it. Keep the monitor's content key without its eviction timestamp.
      const file = resolve(cache, basename(still).replace(/^\d+-/, ''))
      await link(still, file).catch(error => { if (error.code !== 'EEXIST') throw error })
      items.push({ id, name, file })
    } catch (error) {
      items.push({ id, name, error: error instanceof Error ? error.message : '对比画面生成失败' })
    }
  }

  if (track) {
    const versions = new Set(track.versions)
    if (track.selectedId) versions.add(track.selectedId)
    for (const id of versions) {
      const name = project.assets.find(a => a.id === id)?.name ?? id
      await add(id, name, [{ ...track, hidden: false, preview: false, selectedId: id }])
    }
  } else if (part) {
    for (const angle of part.angles) {
      const name = project.sequences.find(s => s.id === angle.sequenceId)?.name ?? angle.sequenceId
      await add(angle.id, name, [], [{ ...part, angles: [angle], cuts: [], audioId: '' }])
    }
  }
  return { projectId: project.id, revision: project.revision, sequenceId: sequence.id, frame,
    ...(track ? { trackId: track.id } : { compositionId: target.id }), items }
}
