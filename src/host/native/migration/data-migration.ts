import * as fs from 'node:fs/promises'
import { constants, type BigIntStats } from 'node:fs'
import { createHash, randomUUID } from 'node:crypto'
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { ProfileWriter } from '../../profile-writer'
import { isThemeId } from '../../../shared/theme'
import { normalizeDockLayout } from '../../../shared/native-layout-migration'
import { projectRendererDisplay, nativeDisplayResponse } from '../../../shared/native-display-settings'
import { parseSettings } from '../../../main/app-settings'
import { parseProjects } from '../../../main/projects'
import { parseDisabledProviders } from '../../../main/provider-visibility'
import { parsePermissionFile } from '../../../main/tool-permissions'
import { validateCapabilityPreferences } from '../../../main/capability-settings'
import { validateUsageLedgerDocument } from '../../../main/usage-ledger-store'
import { validateQuestionSettings, QUESTION_SETTINGS_MAX_BYTES } from '../../../shared/question-settings'
import { validateSubagentSettings } from '../../../shared/subagents'
import { validateSessionOrganization } from '../../../shared/session-organization'
import {
  MIGRATION_CONFIG_FILES, MIGRATION_NATIVE_FILES, type MigrationConfigFile, type MigrationBundle, type MigrationExportIntent,
  type MigrationImportIntent, type MigrationManifest, type MigrationReceipt, type MigrationInspection,
  type RendererMigrationSnapshot, type MigrationPublicationFacts
} from '../../../shared/native-data-migration'

export const MIGRATION_CONFIG_MAX_BYTES = 4 * 1024 * 1024
export const MIGRATION_RENDERER_MAX_BYTES = 8 * 1024 * 1024
const PLAN = '.pion-migration-plan.json'
const FINAL = '.pion-migration-result.json'
const BACKUP = '.pion-migration-source-bundle.json'
const RENDERER = 'pion-renderer-import-v1.json'
const OFFLINE_EXCLUSIONS = ['credentials/auth', 'SDK sessions', 'SDK settings/packages', 'browser storage', 'usage ledger'] as const
const hash = (raw: string) => createHash('sha256').update(raw).digest('hex')
const message = (error: unknown) => error instanceof Error ? error.message : String(error)
const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value)
const absent = (error: unknown) => (error as NodeJS.ErrnoException)?.code === 'ENOENT'
const pick = (source: unknown, keys: string[]) => {
  if (!object(source)) throw new Error('Invalid migration schema object')
  return Object.fromEntries(keys.filter((key) => Object.hasOwn(source, key)).map((key) => [key, source[key]]))
}
// Validate owned fields only, then publish the original raw bytes (including extension fields).
const DEFAULT_VALIDATORS: Record<Exclude<MigrationConfigFile,
  'pion-theme.json' | 'pion-questions.json' | 'pion-subagents.json' | 'pion-session-organization.json'>, (value: unknown) => void> = {
  'pion-settings.json': parseSettings,
  'projects.json': parseProjects,
  'pion-capabilities.json': (value) => {
    const known = pick(value, ['version', 'revision', 'defaults', 'overrides'])
    known.defaults = pick(known.defaults, ['tool', 'mcp', 'skill', 'extension'])
    validateCapabilityPreferences(known)
  },
  'pion-provider-visibility.json': (value) => { parseDisabledProviders(pick(value, ['version', 'disabledProviderIds'])) },
  'pion-tool-permissions.json': parsePermissionFile,
  'pion-usage-ledger.json': (value) => {
    if (!object(value)) throw new Error('Invalid usage ledger envelope')
    validateUsageLedgerDocument(value.data)
  }
}
const identity = (a: BigIntStats, b: BigIntStats) => a.dev === b.dev && a.ino === b.ino
const stamp = (a: BigIntStats, b: BigIntStats) => identity(a, b) && a.size === b.size && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs

type Lease = Pick<ProfileWriter, 'userData' | 'assertOwned' | 'release'>
export interface NativeDataMigrationPorts {
  /** Trusted composition ports, never deserialized from a bundle. */
  io?: typeof fs
  acquireProfile?: (root: string) => Promise<Lease>
  /** Pure complete validators. Return values are ignored to preserve original unknown fields. */
  validators?: Partial<Record<MigrationConfigFile, (value: unknown) => void>>
  /** Must complete durable capture using the existing ledger owner; no SDK factory here. */
  captureUsage?: (sourceProfile: string, assertCurrent: () => Promise<void>) => Promise<{ sourceProfile: string; captured: true }>
  /** Optional trusted override of the default shared pure legacy layout converter. */
  convertLayout?: (value: unknown) => unknown
}

/** An instance retains admitted work, open descriptors, and uncertain leases. No deadline or auto retry. */
export function createNativeDataMigration(ports: NativeDataMigrationPorts = {}) {
  const io = ports.io ?? fs
  const convertLayout = ports.convertLayout ?? normalizeDockLayout
  const acquire = ports.acquireProfile ?? ((root: string) => ProfileWriter.acquire(root))
  const held = new Set<fs.FileHandle>()
  const leases = new Set<Lease>()
  let pending: Promise<unknown> | undefined
  let uncertainty = false

  async function close(handle: fs.FileHandle): Promise<void> {
    try { await handle.close(); held.delete(handle) }
    catch (error) { uncertainty = true; throw error }
  }
  async function open(path: string, flags: number, mode?: number): Promise<fs.FileHandle> {
    const handle = await io.open(path, flags, mode)
    held.add(handle)
    return handle
  }
  function absolute(path: string): void {
    if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0') || resolve(path) !== path || path === dirname(path)) {
      throw new Error('Explicit normalized absolute non-root path required')
    }
  }
  function separate(a: string, b: string): void {
    absolute(a); absolute(b)
    const within = (root: string, child: string) => {
      const rel = relative(root, child)
      return rel === '' || (!rel.startsWith(`..${sep}`) && rel !== '..' && !isAbsolute(rel))
    }
    if (within(a, b) || within(b, a)) throw new Error('Migration paths overlap')
  }
  async function canonical(path: string): Promise<void> {
    if (await io.realpath(path) !== path) throw new Error('Symlink or aliased migration path')
  }
  async function directory(path: string) {
    await canonical(path)
    const before = await io.lstat(path, { bigint: true })
    if (!before.isDirectory() || before.isSymbolicLink()) throw new Error('Migration directory required')
    const handle = await open(path, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
    const check = async () => {
      await canonical(path)
      const after = await io.lstat(path, { bigint: true })
      const fd = await handle.stat({ bigint: true })
      if (!after.isDirectory() || !identity(before, after) || !identity(before, fd)) throw new Error('Migration directory changed')
    }
    try { await check() } catch (error) { await close(handle); throw error }
    return { handle, check, id: `${before.dev}:${before.ino}` }
  }
  async function read(path: string, budget?: number): Promise<string> {
    const before = await io.lstat(path, { bigint: true })
    if (!before.isFile() || before.isSymbolicLink() || before.nlink !== 1n) throw new Error('Regular private migration file required')
    if (budget !== undefined && before.size > BigInt(budget)) throw new Error('Migration file budget exceeded')
    const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      const first = await handle.stat({ bigint: true })
      if (!stamp(before, first)) throw new Error('Migration read identity changed')
      const bytes = await handle.readFile()
      const last = await handle.stat({ bigint: true })
      const after = await io.lstat(path, { bigint: true })
      if (!stamp(first, last) || !stamp(last, after) || BigInt(bytes.length) !== last.size) throw new Error('Migration read snapshot changed')
      const raw = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
      return raw
    } finally { await close(handle) }
  }
  async function locks(root: string): Promise<void> {
    // Only names: excluded Chromium/SDK/auth files are never opened or recursively scanned.
    const names = await io.readdir(root)
    if (names.some((name) => /lock|\.tmp-/i.test(name))) throw new Error('Existing or unknown source lock/staging entry')
  }
  async function lease(root: string): Promise<Lease> {
    const result = await acquire(root)
    leases.add(result)
    await result.assertOwned()
    if (result.userData !== root) throw new Error('Profile writer root mismatch')
    return result
  }
  async function releaseAll(): Promise<void> {
    const errors: unknown[] = []
    // Every admitted operation awaited its own IO before reaching this drain.
    for (const handle of [...held]) {
      // A prior failed close has unknown outcome: retain original descriptor, no second close.
      if (uncertainty) break
      try { await close(handle) } catch (error) { errors.push(error) }
    }
    for (const writer of [...leases]) {
      if (uncertainty || held.size) continue
      try { await writer.release(async () => undefined); leases.delete(writer) }
      catch (error) { uncertainty = true; errors.push(error) }
    }
    if (uncertainty || held.size || leases.size || errors.length) throw new Error('Migration resource closure unknown; profile markers retained', { cause: errors })
  }
  async function publish(root: Awaited<ReturnType<typeof directory>>, path: string, raw: string,
    facts?: MigrationPublicationFacts): Promise<void> {
    await root.check()
    const temporary = join(dirname(path), `.${basename(path)}.tmp-${randomUUID()}`)
    const handle = await open(temporary, constants.O_RDWR | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600)
    let closed = false
    try {
      await handle.writeFile(raw, 'utf8')
      await handle.sync()
      const before = await handle.stat({ bigint: true })
      await root.check()
      const staged = await io.lstat(temporary, { bigint: true })
      if (!staged.isFile() || staged.nlink !== 1n || !stamp(before, staged)) throw new Error('Migration staging changed')
      // link is exclusive/no-replace. rename would overwrite an existing destination.
      if (facts) facts.link = 'unknown'
      await io.link(temporary, path)
      if (facts) facts.link = 'confirmed'
      const target = await io.lstat(path, { bigint: true })
      const owned = await io.lstat(temporary, { bigint: true })
      if (!identity(staged, target) || !identity(target, owned) || target.nlink !== 2n || owned.nlink !== 2n) {
        uncertainty = true
        throw new Error('Migration publication identity unknown')
      }
      await io.unlink(temporary)
      const final = await io.lstat(path, { bigint: true })
      const finalFd = await handle.stat({ bigint: true })
      if (!stamp(final, finalFd) || !identity(final, target) || final.nlink !== 1n
        || final.size !== before.size || final.mtimeNs !== before.mtimeNs) {
        uncertainty = true; throw new Error('Migration target identity unknown')
      }
      if (facts) facts.targetVerified = true
      await root.check()
      await root.handle.sync()
      if (facts) facts.directorySynced = true
      await close(handle); closed = true
      if (facts) facts.fileClosed = true
    } catch (error) {
      // Keep failed staging and any published destination for explicit inspection.
      if (!closed && held.has(handle) && !uncertainty) {
        await close(handle); closed = true
        if (facts) facts.fileClosed = true
      }
      throw error
    }
  }
  function validate(name: MigrationConfigFile, raw: string): void {
    if (!MIGRATION_CONFIG_FILES.includes(name)) throw new Error('Unknown migration filename')
    const value: unknown = JSON.parse(raw)
    if (object(value) && Object.hasOwn(value, 'version') && value.version !== 1) throw new Error(`Unsupported schema version: ${name}`)
    // Known schema versions are checked by the owning validator. No normalizing writeback.
    if (name === 'pion-theme.json') { if (!isThemeId(value)) throw new Error('Invalid theme'); return }
    if (name === 'pion-questions.json') {
      if (Buffer.byteLength(raw) > QUESTION_SETTINGS_MAX_BYTES) throw new Error('Question settings budget exceeded')
      validateQuestionSettings(pick(value, ['timeoutMinutes'])); return
    }
    if (name === 'pion-subagents.json') {
      const known = pick(value, ['maxParallel', 'timeoutMinutes', 'maxTurns', 'maxResultChars', 'defaultModel', 'defaultThinkingLevel'])
      if (known.defaultModel !== undefined && known.defaultModel !== null) known.defaultModel = pick(known.defaultModel, ['provider', 'id'])
      validateSubagentSettings(known); return
    }
    if (name === 'pion-session-organization.json') {
      const known = pick(value, ['version', 'revision', 'folders', 'sessions'])
      if (!Array.isArray(known.folders) || !Array.isArray(known.sessions)) throw new Error('Invalid organization arrays')
      known.folders = known.folders.map((entry) => pick(entry, ['id', 'cwd', 'name', 'parentId', 'collapsed', 'order']))
      known.sessions = known.sessions.map((entry) => pick(entry, ['cwd', 'path', 'folderId', 'archived', 'title', 'order']))
      validateSessionOrganization(known); return
    }
    const validator = ports.validators?.[name] ?? DEFAULT_VALIDATORS[name]
    validator(value)
  }
  function snapshot(value: unknown): asserts value is RendererMigrationSnapshot {
    if (!object(value) || value.version !== 1 || typeof value.origin !== 'string' || !value.origin || !Array.isArray(value.entries)) throw new Error('Invalid renderer snapshot envelope')
    if (Buffer.byteLength(JSON.stringify(value)) > MIGRATION_RENDERER_MAX_BYTES) throw new Error('Renderer snapshot budget exceeded')
    const seen = new Set<string>()
    for (const entry of value.entries) {
      if (!object(entry) || typeof entry.key !== 'string' || !entry.key || seen.has(entry.key) || !Number.isSafeInteger(entry.version) || (entry.version as number) < 1
        || !['layout', 'visibility', 'reading', 'favorites', 'sort', 'display'].includes(entry.kind as string) || typeof entry.value !== 'string') throw new Error('Invalid renderer snapshot entry')
      seen.add(entry.key)
      if (!(entry.kind === 'layout' ? [1, 2, 3] : [1]).includes(entry.version as number)) throw new Error('Unsupported renderer snapshot entry version')
      // Display IDs are raw storage text; preserve their exact original encoding.
      const parsed: unknown = entry.kind === 'display' ? entry.value : JSON.parse(entry.value)
      if (entry.kind === 'layout') {
        if (!object(parsed) || (parsed.version ?? 1) !== entry.version) throw new Error('Layout entry version mismatch')
        convertLayout(parsed)
      }
    }
  }
  function nativeSnapshot(value: RendererMigrationSnapshot): string {
    // Original values/origin/entry clocks remain in sourceSnapshot, never interpreted as execution.
    return JSON.stringify({ version: 1, mode: 'display-only-import', sourceSnapshot: value,
      layouts: value.entries.filter((entry) => entry.kind === 'layout').map((entry) => ({ key: entry.key, value: convertLayout(JSON.parse(entry.value)) })) }) + '\n'
  }
  async function capture(root: string, assertCurrent: () => Promise<void>): Promise<void> {
    if (!ports.captureUsage) throw new Error('usageExcluded/blocked: durable capture port unavailable')
    try {
      await assertCurrent()
      const receipt = await ports.captureUsage(root, assertCurrent)
      await assertCurrent()
      if (receipt?.captured !== true || receipt.sourceProfile !== root) throw new Error('Usage capture receipt mismatch')
    } catch (error) {
      if ((error as { closeUnknown?: unknown } | null)?.closeUnknown === true) uncertainty = true
      throw error
    }
  }
  function intent(value: MigrationExportIntent | MigrationImportIntent): void {
    if (!value || typeof value.requestId !== 'string' || !/^[A-Za-z0-9_-]{1,96}$/.test(value.requestId)) throw new Error('Explicit migration requestId required')
    separate(value.sourceProfile, value.bundlePath)
    if (value.operation === 'import') { separate(value.sourceProfile, value.targetProfile); separate(value.targetProfile, value.bundlePath) }
  }
  function bundle(raw: string, source: string): MigrationBundle {
    const value: unknown = JSON.parse(raw)
    if (!object(value) || value.format !== 'pion-offline-data' || value.version !== 1 || value.sourceProfile !== source || typeof value.requestId !== 'string'
      || !['excluded', 'captured'].includes(value.usage as string) || !Array.isArray(value.files)) throw new Error('Invalid migration bundle/version/source')
    const seen = new Set<string>()
    for (const file of value.files) {
      if (!object(file) || typeof file.name !== 'string' || !MIGRATION_CONFIG_FILES.includes(file.name as MigrationConfigFile)
        || seen.has(file.name) || typeof file.raw !== 'string' || file.sha256 !== hash(file.raw)) throw new Error('Invalid migration bundle file')
      seen.add(file.name)
      if (file.name !== 'pion-usage-ledger.json' && Buffer.byteLength(file.raw) > MIGRATION_CONFIG_MAX_BYTES) throw new Error('Config budget exceeded')
      validate(file.name as MigrationConfigFile, file.raw)
    }
    if (seen.has('pion-usage-ledger.json') !== (value.usage === 'captured')) throw new Error('Usage bundle coverage mismatch')
    if (value.rendererSnapshot !== undefined) snapshot(value.rendererSnapshot)
    return value as unknown as MigrationBundle
  }
  function run<T>(operation: () => Promise<T>): Promise<T> {
    if (pending || uncertainty || held.size || leases.size) return Promise.reject(new Error('Migration instance busy or quarantined'))
    const result = operation()
    pending = result
    void result.then(() => { pending = undefined }, () => { pending = undefined })
    return result
  }
  async function exportData(input: MigrationExportIntent): Promise<{ bundlePath: string; sha256: string; usageExcluded: boolean }> {
    input = structuredClone(input)
    return run(async () => {
      intent(input)
      if (input.operation !== 'export' || !Array.isArray(input.files) || new Set(input.files).size !== input.files.length
        || input.files.some((name) => !MIGRATION_CONFIG_FILES.includes(name))) throw new Error('Invalid export selection')
      try {
        const source = await directory(input.sourceProfile)
        await locks(input.sourceProfile)
        const owner = await lease(input.sourceProfile)
        await source.check(); await owner.assertOwned()
        const destination = await directory(dirname(input.bundlePath))
        if (input.rendererSnapshot !== undefined) snapshot(input.rendererSnapshot)
        const usage = input.files.includes('pion-usage-ledger.json')
        if (usage) {
          if (!ports.captureUsage) throw new Error('usageExcluded/blocked: durable capture port unavailable')
          // Reject every known bad schema before invoking the live owner's durable capture.
          for (const name of input.files) {
            await owner.assertOwned(); await source.check()
            validate(name, await read(join(input.sourceProfile, name), name === 'pion-usage-ledger.json' ? undefined : MIGRATION_CONFIG_MAX_BYTES))
          }
          await capture(input.sourceProfile, async () => { await source.check(); await owner.assertOwned() })
        }
        const files: MigrationBundle['files'] = []
        for (const name of input.files) {
          await owner.assertOwned(); await source.check()
          const raw = await read(join(input.sourceProfile, name), name === 'pion-usage-ledger.json' ? undefined : MIGRATION_CONFIG_MAX_BYTES)
          validate(name, raw)
          files.push({ name, raw, sha256: hash(raw) })
        }
        // Re-read each selected file. Matching hashes detect changes per file, with no atomic profile snapshot.
        for (const file of files) if (hash(await read(join(input.sourceProfile, file.name), file.name === 'pion-usage-ledger.json' ? undefined : MIGRATION_CONFIG_MAX_BYTES)) !== file.sha256) throw new Error('Source changed during export')
        await owner.assertOwned(); await source.check()
        const data: MigrationBundle = { format: 'pion-offline-data', version: 1, requestId: input.requestId, sourceProfile: input.sourceProfile,
          files, usage: usage ? 'captured' : 'excluded', ...(input.rendererSnapshot ? { rendererSnapshot: input.rendererSnapshot } : {}) }
        const raw = JSON.stringify(data) + '\n'
        await publish(destination, input.bundlePath, raw)
        return { bundlePath: input.bundlePath, sha256: hash(raw), usageExcluded: !usage }
      } finally { await releaseAll() }
    })
  }
  async function prepareImport(input: MigrationImportIntent, offline: boolean) {
    const bundleDirectory = await directory(dirname(input.bundlePath))
    const raw = await read(input.bundlePath) // Legacy ledger evidence has no aggregate budget.
    const data = bundle(raw, input.sourceProfile)
    if (offline && data.usage !== 'excluded') throw new Error('Usage ledger excluded from this offline import; export a bundle without it')
    // Finish every projection before target admission; no default tree on bad input.
    const domains = [{ name: BACKUP, raw }, ...data.files.map((file) => ({ name: file.name, raw: file.raw }))]
    if (data.rendererSnapshot) {
      const projected = projectRendererDisplay(data.rendererSnapshot)
      nativeDisplayResponse(projected.display)
      domains.push({ name: RENDERER, raw: nativeSnapshot(data.rendererSnapshot) },
        { name: MIGRATION_NATIVE_FILES[0], raw: JSON.stringify(projected.display) + '\n' })
      if (projected.reading.records.length) domains.push({ name: MIGRATION_NATIVE_FILES[1], raw: JSON.stringify(projected.reading) + '\n' })
    }
    return { data, domains, bundleDirectory, bundleSha256: hash(raw) }
  }
  async function verifyImportSource(input: MigrationImportIntent, data: MigrationBundle): Promise<void> {
    for (const file of data.files) {
      if (hash(await read(join(input.sourceProfile, file.name), file.name === 'pion-usage-ledger.json' ? undefined : MIGRATION_CONFIG_MAX_BYTES)) !== file.sha256) throw new Error(`Source differs from export: ${file.name}`)
    }
  }
  async function requireNewTarget(path: string): Promise<void> {
    try { await io.lstat(path) } catch (error) { if (absent(error)) return; throw error }
    throw new Error('Import requires a new target path; existing target preserved')
  }
  function offlinePlan(input: MigrationImportIntent, prepared: Awaited<ReturnType<typeof prepareImport>>, sourceId: string, targetParentId: string) {
    const plan = { version: 1, mode: 'offline-import', requestId: input.requestId, sourceProfile: input.sourceProfile,
      targetProfile: input.targetProfile, bundlePath: input.bundlePath, bundleSha256: prepared.bundleSha256,
      domains: prepared.domains.map(({ name, raw }) => ({ name, bytes: Buffer.byteLength(raw), sha256: hash(raw) })),
      excluded: OFFLINE_EXCLUSIONS, targetPolicy: 'new-only/no-overwrite', sourceId, targetParentId }
    return { ...plan, planSha256: hash(JSON.stringify(plan)) }
  }
  async function planImport(input: MigrationImportIntent) {
    input = structuredClone(input)
    return run(async () => {
      intent(input)
      if (input.operation !== 'import') throw new Error('Explicit import intent required')
      try {
        // Preview is a read-only observation; execution rechecks under a cooperative lease.
        const source = await directory(input.sourceProfile)
        await locks(input.sourceProfile)
        const targetParent = await directory(dirname(input.targetProfile))
        await requireNewTarget(input.targetProfile)
        const prepared = await prepareImport(input, true)
        await verifyImportSource(input, prepared.data)
        await source.check(); await locks(input.sourceProfile); await targetParent.check(); await prepared.bundleDirectory.check()
        await requireNewTarget(input.targetProfile)
        return offlinePlan(input, prepared, source.id, targetParent.id)
      } finally { await releaseAll() }
    })
  }
  async function executeImport(input: MigrationImportIntent, planSha256: string): Promise<MigrationManifest> {
    if (typeof planSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(planSha256)) throw new Error('Reviewed import plan SHA-256 required')
    return importData(input, planSha256)
  }
  // The trusted low-level API retains the separately composed usage capture workflow.
  async function importData(input: MigrationImportIntent, reviewedPlan?: string): Promise<MigrationManifest> {
    input = structuredClone(input)
    return run(async () => {
      intent(input)
      if (input.operation !== 'import') throw new Error('Explicit import intent required')
      let manifest: MigrationManifest | undefined
      try {
        const source = await directory(input.sourceProfile)
        await locks(input.sourceProfile)
        const owner = await lease(input.sourceProfile)
        await source.check(); await owner.assertOwned()
        const targetParent = await directory(dirname(input.targetProfile))
        await requireNewTarget(input.targetProfile)
        const prepared = await prepareImport(input, reviewedPlan !== undefined)
        const { data, domains, bundleSha256 } = prepared
        if (reviewedPlan !== undefined && offlinePlan(input, prepared, source.id, targetParent.id).planSha256 !== reviewedPlan) {
          throw new Error('Import plan changed; review a new plan before executing')
        }
        if (data.usage === 'captured') await capture(input.sourceProfile, async () => { await source.check(); await owner.assertOwned() })
        // Verify bundle contents against individually observed source files while holding the cooperative marker.
        await verifyImportSource(input, data)
        await source.check(); await owner.assertOwned(); await prepared.bundleDirectory.check(); await targetParent.check()
        // mkdir without recursive is the exclusive admission for a brand-new target (even empty existing directories reject).
        await io.mkdir(input.targetProfile, { mode: 0o700 })
        await targetParent.check()
        const target = await directory(input.targetProfile)
        const targetOwner = await lease(input.targetProfile)
        manifest = { version: 1, requestId: input.requestId, sourceProfile: input.sourceProfile, targetProfile: input.targetProfile,
          bundlePath: input.bundlePath, bundleSha256, usageExcluded: data.usage !== 'captured', sourcePreserved: true,
          resourceState: 'unknown', receipts: domains.map((domain) => ({ domain: domain.name, status: 'not-published', sha256: hash(domain.raw) })) }
        await targetParent.handle.sync()
        await publish(target, join(input.targetProfile, PLAN), JSON.stringify(manifest) + '\n')
        for (let index = 0; index < domains.length; index++) {
          const domain = domains[index], receipt = manifest.receipts[index]
          try {
            await owner.assertOwned(); await source.check(); await targetOwner.assertOwned()
            // Last source check immediately before each config publication.
            if (MIGRATION_CONFIG_FILES.includes(domain.name as MigrationConfigFile)
              && hash(await read(join(input.sourceProfile, domain.name))) !== receipt.sha256) throw new Error('Source changed before publication')
            receipt.publication = { link: 'not-attempted', targetVerified: false, directorySynced: false, fileClosed: false }
            await publish(target, join(input.targetProfile, domain.name), domain.raw, receipt.publication)
            receipt.status = 'published'
            await publish(target, join(input.targetProfile, `.pion-migration-receipt-${index}.json`), JSON.stringify(receipt) + '\n')
          } catch (error) {
            receipt.reason = message(error)
            // The domain already completed sync/close even if its separate receipt publication failed.
            if (receipt.status !== 'published') {
              try { await io.lstat(join(input.targetProfile, domain.name)); receipt.status = 'unknown' }
              catch (checkError) {
                receipt.status = absent(checkError) && (!receipt.publication || receipt.publication.link === 'not-attempted') ? 'failed' : 'unknown'
                // A rejected link followed by ENOENT proves absence only for this observation.
                if (absent(checkError) && receipt.publication?.link === 'unknown') receipt.status = 'failed'
              }
            }
            manifest.error = message(error)
            break
          }
        }
        try { await publish(target, join(input.targetProfile, FINAL), JSON.stringify(manifest) + '\n') }
        catch (error) { manifest.error = `Result manifest publication unknown: ${message(error)}` }
      } catch (error) {
        if (!manifest) throw error
        manifest.error = message(error)
      } finally {
        try { await releaseAll(); if (manifest) manifest.resourceState = 'closed' }
        catch (error) {
          if (!manifest) throw error
          manifest.resourceState = 'unknown'; manifest.error = message(error)
        }
      }
      return manifest!
    })
  }
  async function inspect(input: { operation: 'inspect' | 'reconcile'; targetProfile: string; sourceProfile: string; bundlePath: string; requestId: string }): Promise<MigrationInspection> {
    return run(async () => {
      intent({ ...input, operation: 'import' })
      if (!['inspect', 'reconcile'].includes(input.operation)) throw new Error('Read-only inspection intent required')
      try {
        const target = await directory(input.targetProfile)
        let raw: string
        try { raw = await read(join(input.targetProfile, FINAL)) }
        catch (error) { if (!absent(error)) throw error; raw = await read(join(input.targetProfile, PLAN)) }
        const value: unknown = JSON.parse(raw)
        if (!object(value) || value.version !== 1 || value.sourceProfile !== input.sourceProfile || value.targetProfile !== input.targetProfile
          || value.bundlePath !== input.bundlePath || value.requestId !== input.requestId || !Array.isArray(value.receipts)) throw new Error('Invalid inspection manifest')
        const allowed = new Set<string>([BACKUP, RENDERER, ...MIGRATION_CONFIG_FILES, ...MIGRATION_NATIVE_FILES])
        const seen = new Set<string>()
        const observations: MigrationInspection['observations'] = []
        for (const candidate of value.receipts) {
          if (!object(candidate) || typeof candidate.domain !== 'string' || !allowed.has(candidate.domain) || seen.has(candidate.domain)
            || !['published', 'not-published', 'failed', 'unknown'].includes(candidate.status as string) || typeof candidate.sha256 !== 'string'
            || !/^[a-f0-9]{64}$/.test(candidate.sha256)) throw new Error('Invalid inspection receipt')
          seen.add(candidate.domain)
          const receipt = candidate as unknown as MigrationReceipt
          let observed: MigrationReceipt['status'] = 'unknown'
          try {
            const current = await read(join(input.targetProfile, receipt.domain))
            // A matching file alone proves bytes, not the original sync/close result.
            if (hash(current) === receipt.sha256) {
              const index = observations.length
              try {
                const recorded = JSON.parse(await read(join(input.targetProfile, `.pion-migration-receipt-${index}.json`)))
                if (recorded.domain === receipt.domain && recorded.sha256 === receipt.sha256 && recorded.status === 'published') observed = 'published'
              } catch (error) { if (!absent(error)) throw error }
            }
          } catch (error) { if (absent(error)) observed = 'not-published' }
          observations.push({ domain: receipt.domain, recorded: receipt.status, observed })
        }
        await target.check()
        // On-disk records precede the original drain (including legacy records marked
        // closed). Marker absence and matching files do not prove closure or quiescence.
        value.resourceState = 'unknown'
        return { manifest: value as unknown as MigrationManifest, observations, readOnly: true }
      } finally { await releaseAll() }
    })
  }
  return { exportData, importData, planImport, executeImport, inspect, reconcile: inspect,
    /** Waits actual admitted work. An uncertain instance remains quarantined. */
    async drain(): Promise<void> { if (pending) await pending; if (uncertainty || held.size || leases.size) throw new Error('Migration resources unknown') } }
}
