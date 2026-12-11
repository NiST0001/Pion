import { lstat } from 'node:fs/promises'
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

  async function captureUsage(root: string, assertCurrent?: () => Promise<void>) {
    if (root !== sourceProfile) throw new Error('Usage capture source profile mismatch')
    if (typeof assertCurrent !== 'function') throw new Error('Usage capture requires a cooperative migration lease check')
    if (pending) throw new Error('Usage capture already pending')
    const operation = (async () => {
      await assertCurrent()
      const before = await lstat(sessionRoot, { bigint: true })
      if (!before.isDirectory() || before.isSymbolicLink()) throw new Error('Existing sessions directory required')
      await ledger.captureAllForMigration(assertCurrent)
      return { sourceProfile, captured: true as const }
    })()
    pending = operation
    try { return await operation } finally { pending = undefined }
  }

  return {
    captureUsage,
    async drain(): Promise<void> {
      if (pending) { try { await pending } catch { /* Original caller receives the actual failure. */ } }
      // No fresh scan or retry: captureAllForMigration already awaited its actual flush.
    }
  }
}
