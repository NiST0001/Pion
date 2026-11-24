/** Build this entry as Node ESM; the maintenance CLI never executes bare TypeScript. */
import { createNativeDataMigration } from './native/migration/data-migration'
import { createMigrationUsageCapture, migrationSeparate, type MigrationUsageOptions } from './native/migration/migration-usage'

export type MigrationToolOptions = Partial<MigrationUsageOptions>

/** Trusted factory options come from explicit CLI flags, never a migration bundle.
 * No capture configuration keeps lightweight migration available and usage blocked.
 */
export function createMigrationTool(options: MigrationToolOptions = {}) {
  if (Object.keys(options).some(key => !['captureSourceProfile', 'captureSessionsRoot'].includes(key))) {
    throw new Error('Unknown migration factory option')
  }
  const configured = options.captureSourceProfile !== undefined || options.captureSessionsRoot !== undefined
  if (configured && (typeof options.captureSourceProfile !== 'string' || typeof options.captureSessionsRoot !== 'string')) {
    throw new Error('Capture source profile and sessions root must be supplied together')
  }
  const capture = configured ? createMigrationUsageCapture(options as MigrationUsageOptions) : undefined
  const tool = createNativeDataMigration(capture ? { captureUsage: capture.captureUsage } : {})
  const guard = (intent: { sourceProfile: string; bundlePath: string; targetProfile?: string }) => {
    if (!capture) return
    if (intent.sourceProfile !== options.captureSourceProfile) throw new Error('Usage capture source profile mismatch')
    migrationSeparate(options.captureSessionsRoot!, intent.bundlePath)
    if (intent.targetProfile) migrationSeparate(options.captureSessionsRoot!, intent.targetProfile)
  }
  return {
    exportData: (intent: Parameters<typeof tool.exportData>[0]) => { guard(intent); return tool.exportData(intent) },
    importData: (intent: Parameters<typeof tool.importData>[0]) => { guard(intent); return tool.importData(intent) },
    inspect: tool.inspect,
    async drain() {
      // An unknown capture must reject before the migration owner can release its markers.
      await capture?.drain()
      await tool.drain()
    }
  }
}

export { createNativeDataMigration }
export type { NativeDataMigrationPorts } from './native/migration/data-migration'
