import { mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { NativeDisplaySettingsStore, verifyNativeDisplayFavoriteTarget } from '../../../../src/host/native/system/display-settings'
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
  } finally { await rm(root, { recursive: true, force: true }) }
})
