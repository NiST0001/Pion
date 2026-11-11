import { createProfileSettings } from './profile-settings'
import { ProfileWriter } from './profile-writer'
import { ConnectionOwner } from './connection-owner'
import { PROFILE_METHODS, type ProfileRequest } from '../shared/desktop-protocol/profile'

/** One participating profile writer and one connection owner. No Agent/SDK factory is loaded. */
export async function openProfileService(userData: string, createSettings = createProfileSettings) {
  const writer = await ProfileWriter.acquire(userData)
  const owner = new ConnectionOwner()
  let stores: ReturnType<typeof createProfileSettings>
  try { stores = createSettings(writer.userData) } catch (error) {
    await writer.release(async () => {})
    throw error
  }
  let closing: Promise<void> | undefined
  return {
    retire() { owner.retire() },
    request(request: ProfileRequest): Promise<unknown> {
      return owner.run(async () => {
        if (request.method === 'control.status') return { agentEnabled: false, methods: [...PROFILE_METHODS] }
        await writer.assertOwned()
        owner.assertCurrent()
        let value: unknown
        switch (request.method) {
          case 'theme.get': value = await stores.themeSettings.get(); break
          case 'theme.set': value = await stores.themeSettings.set(request.params); break
          case 'questions.get': value = await stores.questionSettings.get(); break
          case 'questions.set': value = await stores.questionSettings.set(request.params, () => owner.assertCurrent()); break
        }
        await writer.assertOwned()
        owner.assertCurrent()
        return value
      })
    },
    shutdown(): Promise<void> {
      owner.retire()
      return closing ??= writer.release(async () => {
        await owner.drain()
        // Public read deadlines may have fired; store shutdown still waits real FS work.
        const outcomes = await Promise.allSettled(Object.values(stores).map(store => Promise.resolve().then(() => store.shutdown())))
        const failures = outcomes.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
        if (failures.length) throw new AggregateError(failures, 'Profile stores did not close cleanly')
      })
    }
  }
}

export type ProfileService = Awaited<ReturnType<typeof openProfileService>>
