import { lstat, mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { openProfileService } from '../../../../src/host/profile-service'
import { createProfileSettings } from '../../../../src/host/profile-settings'
import { parseProfileRequest } from '../../../../src/shared/desktop-protocol/profile'

vi.mock('electron', () => { throw new Error('profile service must not load Electron') })
const roots: string[] = []
async function root() { const path = await mkdtemp(join(tmpdir(), 'pion-profile-service-')); roots.push(path); return path }
afterEach(async () => { await Promise.all(roots.splice(0).map(path => rm(path, { recursive: true, force: true }))) })
const request = (id: number, method: string, params: unknown = null) => parseProfileRequest(JSON.stringify({ kind: 'request', id, method, params }))

it('uses SDK-free stores and opens independent connections without creating the profile', async () => {
  const path = join(await root(), 'missing')
  const service = await openProfileService(path)
  const next = await openProfileService(path)
  try {
    expect(await service.request(request(1, 'control.status'))).toMatchObject({ agentEnabled: false })
    expect(await next.request(request(1, 'control.status'))).toMatchObject({ agentEnabled: false })
    await expect(lstat(path)).rejects.toMatchObject({ code: 'ENOENT' })
    await expect(service.request(request(2, 'theme.set', 'division-dark'))).resolves.toBe('division-dark')
    await expect(service.request(request(3, 'theme.get'))).resolves.toBe('division-dark')
    await expect(service.request(request(4, 'questions.set', { timeoutMinutes: null }))).resolves.toEqual({ timeoutMinutes: null })
    expect(JSON.parse(await readFile(join(path, 'pion-questions.json'), 'utf8'))).toEqual({ timeoutMinutes: null })
  } finally { await Promise.all([service.shutdown(), next.shutdown()]) }
})

it('passes the connection fence into the existing question-store publication guard', async () => {
  const path = await root()
  let check!: () => void, enter!: () => void, finish!: (value: { timeoutMinutes: null }) => void
  const entered = new Promise<void>(resolve => { enter = resolve })
  const pending = new Promise<{ timeoutMinutes: null }>(resolve => { finish = resolve })
  const service = await openProfileService(path, userData => {
    const stores = createProfileSettings(userData)
    vi.spyOn(stores.questionSettings, 'set').mockImplementation((_value, assertCurrent) => {
      check = assertCurrent!; enter(); return pending
    })
    return stores
  })
  const result = service.request(request(1, 'questions.set', { timeoutMinutes: null })).catch(error => error)
  await entered
  service.retire()
  expect(() => check()).toThrow('retired')
  finish({ timeoutMinutes: null })
  expect(await result).toBeInstanceOf(Error)
  await service.shutdown()
})

it('retirement and public read failure do not release a store’s still-pending physical work', async () => {
  const path = await root()
  let finish!: () => void
  const physical = new Promise<void>(resolve => { finish = resolve })
  const service = await openProfileService(path, userData => {
    const stores = createProfileSettings(userData)
    vi.spyOn(stores.themeSettings, 'get').mockRejectedValue(new Error('public deadline'))
    vi.spyOn(stores.themeSettings, 'shutdown').mockReturnValue(physical)
    return stores
  })
  await expect(service.request(request(1, 'theme.get'))).rejects.toThrow('public deadline')
  const shutdown = service.shutdown()
  let settled = false
  void shutdown.then(() => { settled = true }, () => { settled = true })
  try {
    expect(service.shutdown()).toBe(shutdown)
    await expect(service.request(request(2, 'control.status'))).rejects.toThrow('retired')
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(settled).toBe(false)
  } finally { finish(); await shutdown }
})
