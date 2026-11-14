/** Offline migration DTOs. These records grant no runtime capability. */
export const DATA_MIGRATION_VERSION = 1 as const
export const MIGRATION_CONFIG_FILES = [
  'pion-settings.json', 'pion-theme.json', 'pion-questions.json', 'pion-subagents.json',
  'pion-session-organization.json', 'pion-capabilities.json', 'projects.json',
  'pion-tool-permissions.json', 'pion-provider-visibility.json', 'pion-usage-ledger.json'
] as const
export const MIGRATION_NATIVE_FILES = ['pion-native-display.json', 'pion-native-reading.json'] as const
export type MigrationConfigFile = typeof MIGRATION_CONFIG_FILES[number]
export type MigrationStatus = 'published' | 'not-published' | 'failed' | 'unknown'
export interface RendererMigrationSnapshot {
  version: 1
  /** Exact old origin, supplied by the old application's explicit export. */
  origin: string
  entries: Array<{ key: string; version: number; kind: 'layout' | 'visibility' | 'reading' | 'favorites' | 'sort' | 'display'; value: string }>
  [key: string]: unknown
}
export interface MigrationIntent {
  requestId: string
  sourceProfile: string
  bundlePath: string
}
export interface MigrationExportIntent extends MigrationIntent {
  operation: 'export'
  files: MigrationConfigFile[]
  rendererSnapshot?: RendererMigrationSnapshot
}
export interface MigrationImportIntent extends MigrationIntent {
  operation: 'import'
  targetProfile: string
}
export interface MigrationBundle {
  format: 'pion-offline-data'
  version: 1
  sourceProfile: string
  requestId: string
  files: Array<{ name: MigrationConfigFile; raw: string; sha256: string }>
  rendererSnapshot?: RendererMigrationSnapshot
  usage: 'excluded' | 'captured'
  /** Unknown bundle fields survive in the backup stored at the destination. */
  [key: string]: unknown
}
/** Physical facts are independent of a later receipt-file failure. Unknown link outcomes stay unknown. */
export interface MigrationPublicationFacts {
  link: 'not-attempted' | 'unknown' | 'confirmed'
  targetVerified: boolean
  directorySynced: boolean
  fileClosed: boolean
}
export interface MigrationReceipt {
  domain: string
  status: MigrationStatus
  sha256?: string
  reason?: string
  publication?: MigrationPublicationFacts
}
export interface MigrationManifest {
  version: 1
  requestId: string
  sourceProfile: string
  targetProfile: string
  bundlePath: string
  bundleSha256: string
  receipts: MigrationReceipt[]
  usageExcluded: boolean
  sourcePreserved: true
  /** Includes real FD close, directory sync, profile marker release uncertainty. */
  resourceState: 'closed' | 'unknown'
  error?: string
}
export interface MigrationInspection {
  manifest: MigrationManifest
  observations: Array<{ domain: string; recorded: MigrationStatus; observed: MigrationStatus; reason?: string }>
  readOnly: true
}
