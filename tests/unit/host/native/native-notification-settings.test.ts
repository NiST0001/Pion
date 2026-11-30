import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { AppSettings } from '../../../../src/main/app-settings'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { createNativeNotificationSettingsDomain } from '../../../../src/host/native/system/notification-settings'
import { NativeNotificationService } from '../../../../src/host/native/system/notifications'

it('reads and writes the real isolated profile setting without probing, sending, or accepting a session target', async () => {
  const root = await mkdtemp(join(tmpdir(), 'native-notification-settings-'))
  const path = join(root, 'pion-settings.json')
  const settings = new AppSettings(path)
  const run = vi.fn(() => { throw new Error('Unexpected helper invocation') })
  const service = new NativeNotificationService({ assertCurrent() {}, platform: 'linux', environment: {}, runner: { run } })
  const tracked = createNativeBusinessService({ ownerId: 1, assertCurrent() {}, assertTarget() {},
    domains: [createNativeNotificationSettingsDomain(settings, service)] })
  let intentRevision = 0
  const request = (operation: string, args: unknown, target: unknown = null) => tracked.request(JSON.stringify({
    domain: 'notifications', target, operation, args, intentRevision: ++intentRevision
  }))
  try {
    await writeFile(path, '{"completionNotificationsEnabled":false,"unknownPreference":42}')
    expect((await request('settings', {})).payload).toEqual({ completionEnabled: false, available: true, pending: 0,
      closeUnknown: false, activation: 'unavailable', lastDelivery: 'none' })
    await expect(request('settings', { enabled: false })).rejects.toThrow()
    for (const args of [null, [], {}, { enabled: 'true' }, { enabled: true, unexpected: true }]) {
      await expect(request('completion.set', args)).rejects.toThrow()
    }
    await expect(request('completion.set', { enabled: true }, { cwd: '/fixture', sessionPath: null, sessionId: null, selectionRevision: 1 })).rejects.toThrow(/global target/)
    expect(settings.completionNotificationsEnabled).toBe(false)
    expect((await request('completion.set', { enabled: true })).payload).toMatchObject({ completionEnabled: true, available: true })
    expect(JSON.parse(await readFile(path, 'utf8'))).toEqual({ completionNotificationsEnabled: true, unknownPreference: 42 })
    expect(run).not.toHaveBeenCalled()
  } finally {
    await tracked.shutdown()
    await service.shutdown()
    await settings.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
