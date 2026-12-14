import { readFile } from 'node:fs/promises'
import { expect, it, vi } from 'vitest'
import { writeAtomicJson } from '../../../src/main/atomic-json-file'
import { SessionOrganizationStore } from '../../../src/main/session-organization'

vi.mock('node:fs/promises', () => ({ readFile: vi.fn() }))
vi.mock('../../../src/main/atomic-json-file', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../../src/main/atomic-json-file')>(), writeAtomicJson: vi.fn()
}))

it('holds queued reads and shutdown until the shared writer actually settles', async () => {
  const empty = { version: 1, revision: 0, folders: [], sessions: [] }
  vi.mocked(readFile).mockResolvedValue(JSON.stringify(empty))
  let finish!: () => void
  vi.mocked(writeAtomicJson).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve }))
  const store = new SessionOrganizationStore(() => '/organization.json')
  const guard = vi.fn()
  let saved = false, read = false, closed = false
  const update = store.update({ type: 'createFolder', id: 'f', cwd: '/project', name: 'F' }, guard).then((value) => { saved = true; return value })
  await vi.waitFor(() => { expect(writeAtomicJson).toHaveBeenCalledTimes(1) })
  expect(writeAtomicJson).toHaveBeenCalledWith('/organization.json', expect.objectContaining({ revision: 1 }), guard)
  const queued = store.get().then((value) => { read = true; return value })
  const shutdown = store.shutdown().then(() => { closed = true })
  await expect(store.get()).rejects.toThrow('正在退出')
  expect({ saved, read, closed }).toEqual({ saved: false, read: false, closed: false })
  expect(readFile).toHaveBeenCalledTimes(1)
  finish()
  await expect(update).resolves.toMatchObject({ revision: 1 })
  await expect(queued).resolves.toEqual(empty)
  await shutdown
  expect({ saved, read, closed }).toEqual({ saved: true, read: true, closed: true })
  expect(readFile).toHaveBeenCalledTimes(2)
})

it('round-trips disk extension fields while returning the canonical CAS snapshot', async () => {
  const stored = { version: 1, revision: 4, future: { keep: true },
    folders: [{ id: 'f', cwd: '/project', name: 'F', futureFolder: 7 }],
    sessions: [{ cwd: '/project', path: '/session', folderId: 'f', futureSession: 'kept' }] }
  vi.mocked(readFile).mockResolvedValue(JSON.stringify(stored))
  vi.mocked(writeAtomicJson).mockResolvedValue(undefined)
  const store = new SessionOrganizationStore(() => '/organization.json')
  await expect(store.get()).resolves.not.toHaveProperty('future')
  const next = await store.update({ type: 'deleteFolder', id: 'f' }, undefined, 4)
  expect(next.revision).toBe(5)
  expect(writeAtomicJson).toHaveBeenLastCalledWith('/organization.json', {
    version: 1, revision: 5, future: { keep: true }, folders: [],
    sessions: [{ cwd: '/project', path: '/session', futureSession: 'kept' }]
  }, expect.any(Function))
  await expect(store.update({ type: 'deleteFolder', id: 'f' }, undefined, 3)).rejects.toThrow('Organization changed')
})

it('round-trips nested archive folders without changing the normal parent or rank', async () => {
  const cwd = '/project'
  const original = { cwd, path: '/saved', folderId: 'regular', order: 3, archived: true }
  let disk = JSON.stringify({ version: 1, revision: 1, folders: [{ id: 'regular', name: 'Original', cwd }], sessions: [original] })
  vi.mocked(readFile).mockImplementation(async () => disk)
  vi.mocked(writeAtomicJson).mockImplementation(async (_, value) => { disk = JSON.stringify(value) })
  const store = new SessionOrganizationStore(() => '/organization.json')
  await store.update({ type: 'createFolder', cwd, id: 'a', name: 'A', archiveOnly: true })
  await store.update({ type: 'createFolder', cwd, id: 'b', name: 'B', archiveOnly: true, parentId: 'a' })
  const set = { type: 'setSession', cwd, path: original.path }
  await store.update({ ...set, archiveFolderId: 'b' })
  expect((await store.get()).sessions).toEqual([{ ...original, archiveFolderId: 'b' }])
  await expect(store.update({ ...set, archiveFolderId: 'regular' })).rejects.toThrow()
  await expect(store.update({ type: 'moveFolder', id: 'a', parentId: 'b' })).rejects.toThrow()
  await expect(store.update({ type: 'moveFolder', id: 'regular', parentId: 'a' })).rejects.toThrow()
  await store.update({ type: 'reorderItems', cwd, expectedRevision: 4, items: [{ kind: 'folder', id: 'regular' }] })
  await store.update({ type: 'deleteFolder', id: 'b' })
  expect((await store.get()).sessions).toEqual([{ ...original, archiveFolderId: 'a' }])
  await store.update({ ...set, archived: false })
  expect((await store.get()).sessions).toEqual([{ ...original, archived: false }])
  await store.shutdown()
})

it('allows explicit reread after bad JSON and a settled tagged publication failure', async () => {
  vi.mocked(readFile).mockResolvedValueOnce('{broken')
  const store = new SessionOrganizationStore(() => '/organization.json')
  await expect(store.get()).rejects.toThrow()
  vi.mocked(readFile).mockResolvedValue(JSON.stringify({ version: 1, revision: 0, folders: [], sessions: [] }))
  vi.mocked(writeAtomicJson).mockRejectedValueOnce(Object.assign(new Error('closed failure'), { closeUnknown: true }))
  const change = { type: 'createFolder', id: 'f', cwd: '/project', name: 'F' }
  await expect(store.update(change)).rejects.toThrow('closed failure')
  await expect(store.update(change)).resolves.toMatchObject({ revision: 1 })
  await expect(store.shutdown()).resolves.toBeUndefined()
})
