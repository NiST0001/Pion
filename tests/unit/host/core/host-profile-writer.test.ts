import { lstat, mkdtemp, readFile, rename, rm, symlink, writeFile, type FileHandle } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { ProfileWriter } from '../../../../src/host/profile-writer'

const roots: string[] = []
async function root() { const dir = await mkdtemp(join(tmpdir(), 'pion-writer-')); roots.push(dir); return dir }
afterEach(async () => { vi.restoreAllMocks(); await Promise.all(roots.splice(0).map(path => rm(path, { recursive: true, force: true }))) })

it('refuses the same directory and its alias until actual drain and marker close', async () => {
  const dir = await root()
  const profile = join(dir, 'profile')
  const lease = await ProfileWriter.acquire(profile)
  const before = await readFile(lease.lockPath, 'utf8')
  await expect(ProfileWriter.acquire(profile)).rejects.toMatchObject({ code: 'EEXIST' })
  const alias = join(dir, 'alias')
  await symlink(profile, alias, process.platform === 'win32' ? 'junction' : 'dir')
  await expect(ProfileWriter.acquire(alias)).rejects.toMatchObject({ code: 'EEXIST' })
  expect(await readFile(lease.lockPath, 'utf8')).toBe(before)
  let finish!: () => void
  const drain = new Promise<void>(resolve => { finish = resolve })
  const release = lease.release(() => drain)
  expect(lease.release(async () => {})).toBe(release)
  await Promise.resolve()
  await expect(ProfileWriter.acquire(profile)).rejects.toMatchObject({ code: 'EEXIST' })
  finish(); await release
  await expect(lstat(lease.lockPath)).rejects.toMatchObject({ code: 'ENOENT' })
  const next = await ProfileWriter.acquire(alias)
  await next.release(async () => {})
})

it('retains a marker on failed drain and permits a later explicit release', async () => {
  const lease = await ProfileWriter.acquire(join(await root(), 'profile'))
  await expect(lease.release(async () => { throw new Error('unknown worker') })).rejects.toThrow('unknown worker')
  await expect(ProfileWriter.acquire(lease.userData)).rejects.toMatchObject({ code: 'EEXIST' })
  await lease.assertOwned()
  await lease.release(async () => {})
  await expect(lstat(lease.lockPath)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('preserves a replacement marker owned by another inode', async () => {
  const lease = await ProfileWriter.acquire(join(await root(), 'profile'))
  const handle = (lease as unknown as { handle: FileHandle }).handle
  try {
    await rename(lease.lockPath, lease.lockPath + '.original')
    await writeFile(lease.lockPath, 'changed by fixture')
    await expect(lease.assertOwned()).rejects.toThrow('identity changed')
    await expect(lease.release(async () => {})).rejects.toThrow('identity changed')
    expect(await readFile(lease.lockPath, 'utf8')).toBe('changed by fixture')
  } finally { await handle.close() }
})

it('reports a settled close failure once and permits explicit marker release', async () => {
  const lease = await ProfileWriter.acquire(join(await root(), 'profile'))
  const handle = (lease as unknown as { handle: FileHandle }).handle
  const close = vi.spyOn(handle, 'close').mockRejectedValueOnce(new Error('fixture close unknown'))
  try {
    await expect(lease.release(async () => {})).rejects.toThrow('release unverified')
    await expect(ProfileWriter.acquire(lease.userData)).rejects.toMatchObject({ code: 'EEXIST' })
    await lease.release(async () => {})
    expect(close).toHaveBeenCalledOnce()
    await expect(lstat(lease.lockPath)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { close.mockRestore(); await handle.close() } // Fixture knows the mock never closed its FD.
})
