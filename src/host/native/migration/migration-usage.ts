import { lstat, realpath } from 'node:fs/promises'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { UsageLedger } from '../../../main/usage-ledger'

export interface MigrationUsageOptions {
  captureSourceProfile: string
  captureSessionsRoot: string
}

export function migrationAbsolute(path: string): void {
  if (typeof path !== 'string' || !isAbsolute(path) || resolve(path) !== path
    || path.includes('\0') || path === dirname(path)) throw new Error('Explicit normalized absolute non-root path required')
}

export function migrationSeparate(a: string, b: string): void {
  migrationAbsolute(a); migrationAbsolute(b)
  const contains = (root: string, child: string) => {
    const path = relative(root, child)
    return path === '' || (path !== '..' && !path.startsWith(`..${sep}`) && !isAbsolute(path))
  }
  if (contains(a, b) || contains(b, a)) throw new Error('Migration capture paths overlap')
}

/** Zero-IO construction. The offline migration owner supplies its cooperative lease check.
 * SDK JSONL is sampled as data only; the operator must also stop independent session writers.
 */
export function createMigrationUsageCapture(options: MigrationUsageOptions) {
  const { captureSourceProfile: sourceProfile, captureSessionsRoot: sessionRoot } = options
  migrationSeparate(sourceProfile, sessionRoot)
  const ledger = new UsageLedger({ ledgerPath: join(sourceProfile, 'pion-usage-ledger.json'), sessionRoot })
  let pending: Promise<{ sourceProfile: string; captured: true }> | undefined
  // Keep both the original ledger and Promise alive if its store reports unknown close.
  let closeUnknown: unknown
  let retained: Promise<unknown> | undefined

  async function captureUsage(root: string, assertCurrent?: () => Promise<void>) {
    if (root !== sourceProfile) throw new Error('Usage capture source profile mismatch')
    if (typeof assertCurrent !== 'function') throw new Error('Usage capture requires a cooperative migration lease check')
    if (closeUnknown) throw closeUnknown
    if (pending) throw new Error('Usage capture already pending')
    const operation = (async () => {
      await assertCurrent()
      if (await realpath(sessionRoot) !== sessionRoot) throw new Error('Canonical existing sessions directory required')
      const before = await lstat(sessionRoot, { bigint: true })
      if (!before.isDirectory() || before.isSymbolicLink()) throw new Error('Existing sessions directory required')
      const check = async () => {
        await assertCurrent()
        if (await realpath(sessionRoot) !== sessionRoot) throw new Error('Sessions directory changed')
        const after = await lstat(sessionRoot, { bigint: true })
        if (!after.isDirectory() || after.isSymbolicLink() || before.dev !== after.dev || before.ino !== after.ino) {
          throw new Error('Sessions directory changed')
        }
      }
      await ledger.captureAllForMigration(check)
      await check()
      return { sourceProfile, captured: true as const }
    })()
    pending = operation
    try { return await operation } catch (error) {
      if (error && typeof error === 'object' && 'closeUnknown' in error && error.closeUnknown === true) {
        closeUnknown = error
        retained = operation
      }
      throw error
    } finally { pending = undefined }
  }

  return {
    captureUsage,
    async drain(): Promise<void> {
      if (pending) { try { await pending } catch { /* Original caller receives the actual failure. */ } }
      if (closeUnknown) { void retained; throw closeUnknown }
      // No fresh scan or retry: captureAllForMigration already awaited its actual flush.
    }
  }
}
