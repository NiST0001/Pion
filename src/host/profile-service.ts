import { resolve } from 'node:path'
import { createProfileSettings } from './profile-settings'
import { describeProfilePaths } from './profile-paths'
import { ConnectionOwner } from './connection-owner'
import { PROFILE_METHODS, type ProfileRequest } from '../shared/desktop-protocol/profile'

/** One connection owner; opening the settings service needs no filesystem writes or SDK. */
export async function openProfileService(userData: string, createSettings = createProfileSettings) {
  const paths = describeProfilePaths(userData)
  const owner = new ConnectionOwner()
  const assertCurrent = () => owner.assertCurrent()
  const stores = createSettings(resolve(paths.userData))
  let closing: Promise<void> | undefined
  return {
    retire() { owner.retire() },
    request(request: ProfileRequest): Promise<unknown> {
      return owner.run(async () => {
        if (request.method === 'control.status') return { agentEnabled: false, methods: [...PROFILE_METHODS] }
        switch (request.method) {
          case 'theme.get': return stores.themeSettings.get()
          case 'theme.set': return stores.themeSettings.set(request.params, assertCurrent)
          case 'questions.get': return stores.questionSettings.get()
          case 'questions.set': return stores.questionSettings.set(request.params, assertCurrent)
        }
      })
    },
    shutdown(): Promise<void> {
      owner.retire()
      return closing ??= Promise.resolve().then(async () => {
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
