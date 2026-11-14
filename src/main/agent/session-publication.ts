import { createHash, randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { link, open, realpath, stat, unlink } from 'node:fs/promises'
import { basename, dirname, join, resolve } from 'node:path'
import type { SessionManager } from '@earendil-works/pi-coding-agent'

type Handle = Awaited<ReturnType<typeof open>>
type Snapshot = { path: string; header: NonNullable<ReturnType<SessionManager['getHeader']>>; entries: ReturnType<SessionManager['getEntries']>; leaf: string | null; bytes: string }
/** Private recovery evidence only: a path alone never authorizes recovery. */
export interface SessionPublishedEvidence {
  path: string
  header: Snapshot['header']
  bytesDigest: string
  source: { path: string; cwd: string; sessionId: string; leafId: string | null; bytesDigest: string; stamp: string }
  origin: 'sdk-existing' | 'host-link'
  /** Software publication boundary; no power-loss guarantee. Absent at published. */
  durability?: 'file-synced-path-verified' | 'file-and-directory-synced'
}
const actualPublications = new WeakSet<object>()
/** Only helper-minted, immutable receipts cross the private composition callback. */
export function isSessionPublishedEvidence(value: unknown): value is SessionPublishedEvidence {
  return typeof value === 'object' && value !== null && actualPublications.has(value)
}
function publicationEvidence(value: SessionPublishedEvidence): SessionPublishedEvidence {
  Object.freeze(value.header)
  Object.freeze(value.source)
  Object.freeze(value)
  actualPublications.add(value)
  return value
}
/** Retain the original rejected close Promises/handles and SDK child on failure.
 * A retained fact never authorizes retrying the original fork operation. */
export interface SessionPublicationFact {
  evidence?: SessionPublishedEvidence
  /** POSIX file+directory synchronization only; Windows records durability below. */
  durable?: boolean
  durability?: SessionPublishedEvidence['durability']
  source?: Handle
  target?: Handle
  stage?: Handle
  directory?: Handle
  sourceClose?: Promise<void>
  targetClose?: Promise<void>
  stageClose?: Promise<void>
  directoryClose?: Promise<void>
  child?: SessionManager
  /** Original post-publication ledger operation; warnings preserve created files. */
  usageCapture?: Promise<string | undefined>
  path?: string
  temporary?: string
  published?: boolean
}
const stamp = (s: Awaited<ReturnType<Handle['stat']>>) => `${s.dev}:${s.ino}:${s.size}:${s.mtimeMs}:${s.ctimeMs}`
function snapshot(manager: SessionManager, child = false): Snapshot {
  const header = manager.getHeader(), file = manager.getSessionFile()
  if (!header || !file || header.id !== manager.getSessionId() || resolve(header.cwd) !== resolve(manager.getCwd())) throw new Error('Actual SDK session snapshot required')
  const path = resolve(file)
  if (child && !basename(path).endsWith(`_${header.id}.jsonl`)) throw new Error('SDK child filename/header identity mismatch')
  const entries = manager.getEntries(), leaf = manager.getLeafId()
  const ids = new Set<string>()
  for (const entry of entries) {
    if (ids.has(entry.id) || (entry.parentId !== null && !ids.has(entry.parentId))) throw new Error('SDK session snapshot parent chain mismatch')
    ids.add(entry.id)
  }
  if (leaf !== null && !ids.has(leaf)) throw new Error('SDK session snapshot leaf mismatch')
  const bytes = [header, ...entries].map(entry => JSON.stringify(entry)).join('\n') + '\n'
  // Retain values independently of createBranchedSession mutating the source manager.
  const [savedHeader, ...savedEntries] = JSON.parse(`[${[header, ...entries].map(entry => JSON.stringify(entry)).join(',')}]`)
  return { path, header: savedHeader, entries: savedEntries, leaf, bytes }
}
async function verify(handle: Handle, expected: Snapshot): Promise<string> {
  const before = await handle.stat()
  if (!before.isFile() || await realpath(expected.path) !== expected.path || stamp(before) !== stamp(await stat(expected.path))) throw new Error('Session publication path/FD changed')
  const buffer = Buffer.alloc(before.size)
  let offset = 0
  while (offset < buffer.length) {
    const { bytesRead } = await handle.read(buffer, offset, buffer.length - offset, offset)
    if (!bytesRead) throw new Error('Session publication snapshot truncated')
    offset += bytesRead
  }
  const bytes = buffer.toString('utf8')
  const lines = bytes.trimEnd().split('\n').map(line => JSON.parse(line))
  if (JSON.stringify(lines) !== JSON.stringify([expected.header, ...expected.entries])
    || stamp(before) !== stamp(await handle.stat()) || stamp(before) !== stamp(await stat(expected.path))) throw new Error('Session publication snapshot changed')
  return createHash('sha256').update(buffer).digest('hex')
}
/** Materialize only the real public SDK snapshot. No open(missing path), SDK
 * private flags, replay or synthetic entries. Host materialization is no-replace;
 * create's SDK writer retains its original software boundary. */
export async function publishSessionChild(source: SessionManager, create: (fact: SessionPublicationFact) => SessionManager, options: {
  assertCurrent(): void
  beforeMutation(): void
  retain(fact: SessionPublicationFact): void
  published?(evidence: SessionPublishedEvidence): void | Promise<void>
  committed?(path: string): void
}): Promise<{ path: string; header: Snapshot['header']; manager: SessionManager }> {
  const original = snapshot(source)
  // Select platform software capability before performing any mutation. Windows
  // uses file sync + verified path + positive close, without attempting dir sync.
  const directorySync = process.platform !== 'win32'
  // Windows FlushFileBuffers requires a writable handle; never add O_CREAT.
  const targetAccess = directorySync ? constants.O_RDONLY : constants.O_RDWR
  const fact: SessionPublicationFact = {}
  options.retain(fact)
  const close = async (key: 'source' | 'target' | 'stage' | 'directory') => {
    const closeKey = `${key}Close` as 'sourceClose' | 'targetClose' | 'stageClose' | 'directoryClose'
    if (!fact[key]) return
    fact[closeKey] ??= fact[key]!.close()
    await fact[closeKey]
    fact[key] = undefined
  }
  let sourceStamp: string | undefined
  try {
    options.assertCurrent()
    fact.source = await open(original.path, constants.O_RDONLY | constants.O_NOFOLLOW)
    const sourceDigest = await verify(fact.source, original)
    sourceStamp = stamp(await fact.source.stat())
    const current = async () => {
      // Once published, finish physical verification/closure even if the UI owner
      // retires. Source identity remains mandatory; adoption has its own fence.
      if (!fact.published) options.assertCurrent()
      if (stamp(await fact.source!.stat()) !== sourceStamp || stamp(await stat(original.path)) !== sourceStamp
        || await realpath(original.path) !== original.path) throw new Error('Fork source changed')
      if (!fact.published) options.assertCurrent()
    }
    await current()
    options.beforeMutation()
    fact.child = create(fact)
    fact.path = fact.child.getSessionFile() ? resolve(fact.child.getSessionFile()!) : undefined
    const child = snapshot(fact.child, true)
    fact.path = child.path
    if (child.path === original.path || child.header.parentSession !== original.path || child.header.id === original.header.id) throw new Error('Actual SDK child lineage required')
    // The fixed SDK counts user messages as conversation: an existing user-only
    // branch may already be flushed. Only metadata-only/empty branches are lazy.
    // Only ENOENT from this exact open authorizes snapshot materialization.
    try { fact.target = await open(child.path, targetAccess | constants.O_NOFOLLOW) }
    catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
    const published = async (origin: SessionPublishedEvidence['origin'], bytesDigest = createHash('sha256').update(child.bytes).digest('hex')) => {
      fact.published = true
      fact.evidence = publicationEvidence({
        path: child.path, header: child.header,
        bytesDigest,
        source: { path: original.path, cwd: original.header.cwd, sessionId: original.header.id,
          leafId: original.leaf, bytesDigest: sourceDigest, stamp: sourceStamp! },
        origin
      })
      await options.published?.(fact.evidence)
    }
    if (fact.target) {
      // Record the SDK's actual file before any owner/source recheck. The SDK
      // writer has its own software boundary; host no-replace applies to link only.
      const bytesDigest = await verify(fact.target, child)
      await published('sdk-existing', bytesDigest)
    } else {
      await current()
      if (await realpath(dirname(child.path)) !== dirname(child.path)) throw new Error('Fork destination directory changed')
      const directory = await stat(dirname(child.path))
      fact.temporary = join(dirname(child.path), `.${basename(child.path)}.${randomUUID()}.tmp`)
      fact.stage = await open(fact.temporary, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600)
      await fact.stage.writeFile(child.bytes, 'utf8')
      await fact.stage.sync()
      const stagedStamp = stamp(await fact.stage.stat())
      await close('stage')
      await current()
      const actualDirectory = await stat(dirname(child.path))
      if (actualDirectory.dev !== directory.dev || actualDirectory.ino !== directory.ino
        || await realpath(dirname(child.path)) !== dirname(child.path)
        || await realpath(fact.temporary) !== fact.temporary || stamp(await stat(fact.temporary)) !== stagedStamp) throw new Error('Fork stage/directory changed')
      await link(fact.temporary, child.path)
      await published('host-link')
      fact.target = await open(child.path, targetAccess | constants.O_NOFOLLOW)
    }
    await current()
    if (await verify(fact.target, child) !== fact.evidence!.bytesDigest) throw new Error('Published session bytes changed')
    await fact.target.sync()
    if (directorySync) {
      fact.directory = await open(dirname(child.path), constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
      const directory = await fact.directory.stat(), actualDirectory = await stat(dirname(child.path))
      if (directory.dev !== actualDirectory.dev || directory.ino !== actualDirectory.ino
        || await realpath(dirname(child.path)) !== dirname(child.path)) throw new Error('Fork destination directory changed')
      await fact.directory.sync()
      await close('directory')
    }
    // Reverify after synchronization on both platforms; POSIX errors propagate
    // and retain the original fact, with no downgrade to the Windows boundary.
    if (await verify(fact.target, child) !== fact.evidence!.bytesDigest) throw new Error('Published session bytes changed')
    await close('target')
    await close('source')
    if (fact.temporary) { await unlink(fact.temporary); fact.temporary = undefined }
    fact.durability = directorySync ? 'file-and-directory-synced' : 'file-synced-path-verified'
    fact.durable = directorySync
    fact.evidence = publicationEvidence({ ...fact.evidence!, durability: fact.durability })
    options.committed?.(child.path)
    // UI adoption still requires the original intent, independently of publication.
    options.assertCurrent()
    return { path: child.path, header: child.header, manager: fact.child }
  } catch (error) {
    // A rejected close is never retried or converted into positive closure.
    for (const key of ['target', 'stage', 'directory', 'source'] as const) {
      try { await close(key) } catch { /* retain exact handle and Promise */ }
    }
    if (fact.child) throw new Error(`分支已创建，发布或后续核验待完成，请保留原操作记录：${fact.path ?? fact.child.getSessionFile()}`, { cause: error })
    throw error
  }
}
