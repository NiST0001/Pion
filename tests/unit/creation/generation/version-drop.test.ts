import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished } from 'vitest'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'
import type { CreationCommand, CreationProject } from '../../../../src/shared/creation'

const cmd = (op: string, trackId: string, args: Record<string, unknown>) => ({ op, args: { trackId, ...args } })
const drop = (targetTrackId: string, start: number) => cmd('version.convert', 'story', { assetId: 'take', targetTrackId, start })
const edit = (project: CreationProject, ...edits: CreationCommand[]) =>
  applyTimelineEdit(project, 'timeline.edit', { sequenceId: 's', edits })

function fixture(): CreationProject {
  const project: CreationProject = {
    version: 1, id: 'p', name: '短片', revision: 1, updatedAt: 1, assets: [], types: [], entities: [], sequences: [], jobs: []
  }
  for (const id of ['silent', 'take', 'voice']) project.assets.push({
    id, name: id, path: id, folder: '', tags: [], updatedAt: 1, duration: 10,
    kind: id === 'voice' ? 'audio' : 'video', audioStreams: id === 'take' ? 2 : 0
  })
  applyTimelineEdit(project, 'sequences.save', { sequence: { id: 's', fps: 30, tracks: [
    { id: 'story', kind: 'aiVideo', start: 37, duration: 120, versions: ['silent'], selectedId: 'take' },
    { id: 'cut', kind: 'video', clips: [{ id: 'pre', assetId: 'silent', start: 4, duration: 10, offset: 2 }] },
    { id: 'tts', name: '车站广播', kind: 'aiAudio', start: 70, duration: 60, resultTiming: { offset: 12, speed: 2 }, selectedId: 'voice' },
    { id: 'mix', kind: 'audio', solo: true, clips: [] }
  ] } })
  edit(project, cmd('track.resize', 'story', { duration: 90, head: true }),
    cmd('track.resize', 'story', { duration: 60, scale: true }),
    cmd('track.resize', 'story', { duration: 59, head: true, snap: false }))
  return project
}

it('按落帧转入已有视频轨，保留剪辑源相位、两路原声和分镜，整组撤销与重做', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-version-drop-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const store = new CreationProjects(join(root, 'profile'))
  const open = await store.create(root, '短片')
  const { assets, sequences } = fixture()
  Object.assign(open.project, { assets, sequences })
  const { project: before } = await store.checkpoint(open)
  const { project } = await store.edit(before.id, before.revision, 'window', draft => edit(draft, drop('cut', 203)))
  const [story, left, right, cut] = project.sequences[0].tracks
  const original = before.sequences[0].tracks
  expect(project.sequences[0].tracks.map(t => t.id)).toEqual(original.map(t => t.id))
  expect(story).toEqual({ ...original[0], hidden: true, preview: false })
  expect(cut.clips[0]).toEqual(original[3].clips[0])
  const picture = cut.clips[1]
  expect(picture.link).toBeTruthy()
  expect(picture.link).not.toBe(story.id)
  for (const c of [picture, left.clips[0], right.clips[0]]) {
    expect(c).toMatchObject({ assetId: 'take', start: 203, duration: 59, offset: 31.5, speed: 1.5, link: picture.link })
  }
  for (const [i, sound] of [left, right].entries()) {
    expect(sound.linkedTrackId).toBeUndefined()
    expect(sound.clips[0]).toMatchObject({ id: original[i + 1].clips[0].id, stream: i })
  }
  const back = await store.undo(project.id, project.revision)
  expect(back.project.sequences).toEqual(before.sequences)
  expect((await store.redo(project.id, back.project.revision)).project.sequences).toEqual(project.sequences)
})

it('已解绑的人工剪辑留在原处；音频可落在第零帧，保留目标混音和原轨版本', () => {
  const project = fixture()
  const sound = project.sequences[0].tracks[1]
  const id = sound.clips[0].id
  edit(project, cmd('clip.unlink', sound.id, { id }), cmd('clip.move', sound.id, { id, start: 9 }),
    cmd('track.set', sound.id, { locked: true }))
  const detached = project.sequences[0].tracks.slice(1, 3)
  edit(project, drop('cut', 30), cmd('version.convert', 'tts', { targetTrackId: 'mix', start: 0 }))
  const tracks = project.sequences[0].tracks
  expect(tracks).toHaveLength(6)
  expect(tracks.slice(1, 3)).toEqual(detached)
  expect(tracks[3].clips[1].link).toBeUndefined()
  expect(tracks[4]).toMatchObject({ selectedId: 'voice', versions: ['voice'], muted: true, start: 70 })
  expect(tracks[5]).toMatchObject({ solo: true, clips: [{ name: '车站广播', assetId: 'voice', start: 0, duration: 60, offset: 12, speed: 2 }] })
})

it('锁定来源、任一关联原声或目标，拖到错轨或非法帧时整批保留原状', () => {
  const project = fixture()
  const before = structuredClone(project)
  const [, first, second] = project.sequences[0].tracks
  for (const lane of ['story', first.id, second.id, 'cut']) {
    expect(() => edit(project, cmd('track.set', lane, { locked: true }), drop('cut', 50))).toThrow('解锁')
  }
  for (const bad of [drop('mix', 1), drop('story', 1), drop('cut', -1), drop('cut', 0.5),
    cmd('version.convert', 'tts', { targetTrackId: first.id })]) expect(() => edit(project, bad)).toThrow()
  expect(project).toEqual(before)
})
