import { mkdtemp, readFile, rename, rm, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { expect, it, onTestFinished } from 'vitest'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-position-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const restart = () => new CreationProjects(join(root, 'profile'))
  const store = restart()
  const { project: start } = await store.create(root, '原作')
  const { project, entry } = await store.edit(start.id, start.revision, 'window', draft => {
    for (const id of ['a', 'b']) applyTimelineEdit(draft, 'sequences.save', { sequence: { id, tracks: [
      { id: 'first', kind: 'aiVideo', duration: 8 }, { id: 'shot', kind: 'aiVideo', start: 20, duration: 100 }
    ] } })
  })
  return { root, restart, store, project, file: entry.file }
}

it('按工程和短片恢复上次保存的位置，重定位沿用原 ID，副本和其他用户独立', async () => {
  const { root, restart, store, project, file } = await fixture()
  const history = store.history(project.id)
  const original = await stat(file)
  const a = { frame: 50, trackId: 'shot', zoom: -1 }, b = { frame: 6, trackId: 'first', zoom: 3 }
  await store.savePosition(project, { sequenceId: 'a', ...a })
  await store.savePosition(project, { sequenceId: 'b', ...b })
  expect(await readFile(file, 'utf8')).toBe(`${JSON.stringify(project, null, 2)}\n`)
  expect((await stat(file)).ino).toBe(original.ino)
  expect(store.history(project.id)).toEqual(history)
  const expected = { projectId: project.id, last: 'b', sequences: { a, b } }
  const copy = await store.copy(project.id, root, '副本')
  expect((await store.position(copy.project)).sequences).toEqual({})
  await store.savePosition(copy.project, { sequenceId: 'b', ...a })
  const moved = join(root, '迁入')
  await rename(dirname(file), moved)
  const reopened = restart()
  await reopened.register(join(moved, basename(file)), project.id)
  for (const owner of [reopened, restart()]) {
    const current = await owner.open(project.id, true)
    expect(await owner.position(current.project)).toEqual(expected)
    expect(owner.history(project.id)).toEqual(history)
  }
  expect((await store.position(copy.project)).sequences.b).toEqual(a)
  expect((await new CreationProjects(join(root, 'other')).position(project)).sequences).toEqual({})
})

it('按当前修订裁短播放头和重选已删轨道，读回与撤销保留原位置，后续明确保存采用新末帧', async () => {
  const { restart, store, project } = await fixture()
  const position = { sequenceId: 'b', frame: 117, trackId: 'shot', zoom: 2 }
  const saved = await store.savePosition(project, position)
  const shortened = await store.edit(project.id, project.revision, 'session', draft => {
    applyTimelineEdit(draft, 'timeline.edit', { sequenceId: 'b', edits: [
      { op: 'track.resize', args: { trackId: 'shot', duration: 11, snap: false } }
    ] })
  })
  expect((await restart().position(shortened.project)).sequences.b).toEqual({ frame: 30, trackId: 'shot', zoom: 2 })
  const undo = await store.undo(project.id, shortened.project.revision)
  expect(await store.position(undo.project)).toEqual(saved)
  const removed = await store.edit(project.id, undo.project.revision, 'window', draft => {
    applyTimelineEdit(draft, 'timeline.edit', { sequenceId: 'b', edits: [{ op: 'track.remove', args: { trackId: 'shot' } }] })
  })
  await store.savePosition(removed.project, position)
  const restored = await store.undo(project.id, removed.project.revision)
  expect((await restart().position(restored.project)).sequences.b).toEqual({ frame: 7, trackId: 'first', zoom: 2 })
})
