import { mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { NativeDisplaySettingsStore, verifyNativeDisplayFavoriteTarget } from '../../../../src/host/native/system/display-settings'
import { projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import { ProfileWriter } from '../../../../src/host/profile-writer'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'

it('restores only verified profile/cwd favorites after writer restart, and preserves a changed display file', async () => {
  const root = await mkdtemp(join(await realpath(tmpdir()), 'pion-favorite-test-'))
  const cwd = join(root, 'work'), other = join(root, 'other-work'), agentDir = join(root, 'sdk')
  const bucket = sessionDiscoveryDirectory(cwd, agentDir), sessionPath = join(bucket, 'example.jsonl')
  const profile = join(root, 'profile'), otherProfile = join(root, 'other-profile')
  const json = JSON.stringify
  const useProfile = async (dir: string, run: (store: NativeDisplaySettingsStore, own: () => Promise<void>, file: string) => Promise<void>) => {
    const writer = await ProfileWriter.acquire(dir)
    const file = join(writer.userData, 'pion-native-display.json')
    const store = new NativeDisplaySettingsStore(file)
    try { await run(store, () => writer.assertOwned(), file) } finally { await writer.release(() => store.shutdown()) }
  }
  const load = async (store: NativeDisplaySettingsStore, own: () => Promise<void>, cwd: string) => {
    await store.read({}, own)
    return await store.collections({ kind: 'favorite-snapshot', cwd }, own) as { snapshotId: string; total: number }
  }
  const verify = (target: { cwd: string; sessionPath: string }) => verifyNativeDisplayFavoriteTarget(agentDir, target)
  try {
    await mkdir(cwd)
    await mkdir(other)
    await mkdir(bucket, { recursive: true })
    await writeFile(sessionPath, json({ type: 'session', id: 'wrong-project', cwd: other, timestamp: '2025-01-01T00:00:00.000Z' }) + '\n')
    await expect(verify({ cwd, sessionPath })).rejects.toThrow('header changed')
    await writeFile(sessionPath, json({ type: 'session', id: 'synthetic', cwd, timestamp: '2025-01-01T00:00:00.000Z' }) + '\n')
    await useProfile(profile, async (store, own, file) => {
      const { snapshotId } = await load(store, own, cwd)
      const set = { cwd, sessionPath, snapshotId, favorite: true }
      for (const invalid of [{ ...set, sessionPath: 'local-draft:example' }, { ...set, sessionPath: join(bucket, 'unknown.jsonl') }, { ...set, cwd: other }]) {
        await expect(store.setFavorite(invalid, own, () => {}, verify)).rejects.toThrow()
      }
      await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
      await expect(store.setFavorite(set, own, () => {}, verify)).resolves.toMatchObject(set)
      await expect(store.setFavorite(set, own, () => {}, verify)).rejects.toThrow('retired')
    })
    await useProfile(otherProfile, async (store, own, file) => {
      expect((await load(store, own, cwd)).total).toBe(0)
      await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
    })
    await useProfile(profile, async (store, own, file) => {
      expect((await load(store, own, other)).total).toBe(0)
      const { snapshotId, total } = await load(store, own, cwd)
      expect(total).toBe(1)
      expect((await load(store, own, cwd)).snapshotId).toBe(snapshotId)
      await expect(store.collections({ kind: 'favorite-paths', cwd, snapshotId, limit: 1, offset: 0 }, own))
        .resolves.toMatchObject({ snapshotId, items: [sessionPath], nextOffset: null })
      const set = { cwd, sessionPath, snapshotId, favorite: false }
      const original = await readFile(file, 'utf8')
      const external = json({ ...JSON.parse(original), future: 'preserve me' }) + '\n'
      await writeFile(file, external)
      await expect(store.setFavorite(set, own, () => {}, verify)).rejects.toThrow()
      expect(await readFile(file, 'utf8')).toBe(external)
      await store.setFavorite({ ...set, snapshotId: (await load(store, own, cwd)).snapshotId }, own, () => {}, verify)
      expect(JSON.parse(await readFile(file, 'utf8')).future).toBe('preserve me')
    })
    await useProfile(profile, async (store, own) => { expect((await load(store, own, cwd)).total).toBe(0) })
    const otherBucket = sessionDiscoveryDirectory(other, agentDir)
    const otherPath = join(otherBucket, 'example.jsonl')
    await mkdir(otherBucket, { recursive: true })
    await writeFile(otherPath, json({ type: 'session', id: 'second', cwd: other, timestamp: '2025-01-01T00:00:00.000Z' }) + '\n')
    await useProfile(otherProfile, async (store, own, file) => {
      const { display } = projectRendererDisplay({ version: 1, origin: 'fixture', entries: [
        { kind: 'favorites', key: 'pion:session-favorites-v1', version: 1, value: json([sessionPath]) },
      ] })
      await writeFile(file, json(display))
      const all = async () => {
        await store.read({}, own)
        return await store.collections({ kind: 'favorite-snapshot' }, own) as { snapshotId: string; total: number }
      }
      const add = { cwd: other, sessionPath: otherPath, favorite: true }
      const remove = { cwd, sessionPath, favorite: false }
      const first = await all()
      await expect(store.setFavorite({ ...add, cwd, snapshotId: first.snapshotId }, own, () => {}, verify)).rejects.toThrow()
      await store.setFavorite({ ...add, snapshotId: first.snapshotId }, own, () => {}, verify)
      const both = await all()
      expect(both.total).toBe(2)
      const cursor = { kind: 'favorite-paths', snapshotId: both.snapshotId, limit: 1 }
      await expect(store.collections({ ...cursor, offset: 0 }, own)).resolves.toEqual({
        kind: cursor.kind, snapshotId: both.snapshotId, version: 1, offset: 0, items: [sessionPath], total: 2, nextOffset: 1,
      })
      await expect(store.collections({ ...cursor, offset: 1 }, own)).resolves.toMatchObject({ items: [add], nextOffset: null })
      // Removing a saved preference still works when the session files have disappeared.
      await rm(sessionPath)
      await rm(otherPath)
      await store.setFavorite({ ...remove, snapshotId: both.snapshotId }, own, () => {}, verify)
      const last = await all()
      await expect(store.collections({ ...cursor, snapshotId: last.snapshotId, offset: 0, limit: 64 }, own))
        .resolves.toMatchObject({ items: [sessionPath, add, remove], nextOffset: null })
      await store.setFavorite({ ...add, favorite: false, snapshotId: last.snapshotId }, own, () => {}, verify)
      expect(JSON.parse(await readFile(file, 'utf8'))).toMatchObject({ favorites: [sessionPath], nativeFavoritesV1: [remove] })
    })
    await useProfile(otherProfile, async (store, own) => {
      expect((await load(store, own, cwd)).total).toBe(0)
      const { snapshotId, total } = await load(store, own, other)
      expect(total).toBe(1) // the imported path is suppressed only for its own worktree
      await expect(store.setFavorite({ cwd: other, sessionPath: otherPath, favorite: true, snapshotId }, own, () => {}, verify))
        .rejects.toMatchObject({ code: 'ENOENT' })
    })
  } finally { await rm(root, { recursive: true, force: true }) }
})
