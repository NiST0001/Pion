import type { AppSettings } from '../../../main/app-settings'
import type { NativeBusinessDomain } from '../business/types'
import type { NativeNotificationService } from './notifications'

const operations = ['settings', 'completion.set'] as const

/** Global settings for this profile, not an invitation to send a test notice. */
export function createNativeNotificationSettingsDomain(settings: Pick<AppSettings,
  'load' | 'completionNotificationsEnabled' | 'setCompletionNotificationsEnabled'>,
notifications: Pick<NativeNotificationService, 'snapshot'>): NativeBusinessDomain {
  return {
    domain: 'notifications', operations,
    parse(operation, args): boolean | undefined {
      if (!args || typeof args !== 'object' || Array.isArray(args)) throw new Error('Invalid native notification settings arguments')
      const [key, extra] = Object.keys(args)
      if (operation === 'settings' && key === undefined) return undefined
      if (operation === 'completion.set' && key === 'enabled' && extra === undefined
        && 'enabled' in args && typeof args.enabled === 'boolean') return args.enabled
      throw new Error('Invalid native notification settings operation')
    },
    async execute(operation, enabled, context) {
      if (context.target !== null) throw new Error('Notification settings require a global target')
      context.assertCurrent()
      if (operation === 'completion.set' && typeof enabled === 'boolean') {
        await settings.setCompletionNotificationsEnabled(enabled, context.assertCurrent)
      } else if (operation === 'settings') {
        await settings.load()
      } else throw new Error('Invalid native notification settings operation')
      context.assertCurrent()
      const { available, pending, closeUnknown, activation, lastDelivery } = notifications.snapshot()
      return { completionEnabled: settings.completionNotificationsEnabled, available, pending, closeUnknown, activation, lastDelivery }
    }
  }
}
