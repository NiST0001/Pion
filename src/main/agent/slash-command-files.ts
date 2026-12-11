import { link, mkdtemp, open, readFile, rmdir, unlink } from 'node:fs/promises'
import { homedir } from 'node:os'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { TextDecoder } from 'node:util'
import { SessionManager, VERSION, type SessionEntry } from '@earendil-works/pi-coding-agent'
import { piPackageDir } from '../pi-runtime'
import type { PiChangelog } from '../../shared/slash-command-protocol'

/** Compatibility for command callers; text has no artificial byte ceiling. */
export const SESSION_COMMAND_TEXT_MAX_BYTES = Infinity

/** Legacy caller compatibility; ordinary file failures use their original error. */
export class SessionCommandFileStateUnknownError extends Error {}

type AssertOwned = () => void

/** Flush the completed SDK scratch through its actual descriptor. */
async function prepareExportFile(path: string, assertOwned: AssertOwned): Promise<void> {
  assertOwned()
  const handle = await open(path, 'r+')
  try {
    assertOwned()
    await handle.sync()
    assertOwned()
  } finally {
    await handle.close()
  }
}

export async function readPiChangelog(assertOwned: AssertOwned): Promise<PiChangelog> {
  // Fixed trusted installation file.
  assertOwned()
  const data = await readFile(join(piPackageDir(), 'CHANGELOG.md'))
  assertOwned()
  const markdown = new TextDecoder('utf-8', { fatal: true }).decode(data)
  return { version: VERSION, markdown }
}

/** Quoting belongs to the renderer's command parser, not to a shell or this API. */
export function sessionCommandExportPath(cwd: string, outputPath?: string): string {
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd) throw new Error('导出工作目录无效')
  if (outputPath === undefined) {
    return join(cwd, `session-${new Date().toISOString().replace(/[:.]/g, '-')}-${randomUUID()}.html`)
  }
  if (typeof outputPath !== 'string' || !outputPath.trim()
    || /[\x00-\x1f\x7f]/.test(outputPath)) throw new Error('导出路径无效')
  const expanded = outputPath.startsWith('~/') || outputPath.startsWith('~\\')
    ? join(homedir(), outputPath.slice(2)) : outputPath
  return resolve(cwd, expanded)
}

/** Use only public SDK APIs on an in-memory manager. Opening a disk manager can
 * migrate/repair the source, so must not be used for a command's read-only export.
 * Like Pi's official JSONL export, make a fresh header and linearize the active
 * branch; abandoned branches, parentSession and unrelated labels are not copied.
 */
export function sessionCommandJsonl(
  cwd: string, sessionId: string, history: { entries: SessionEntry[]; leafId: string | null }
): string {
  if (!history || !Array.isArray(history.entries)
    || (history.leafId !== null && (typeof history.leafId !== 'string' || !history.leafId))) {
    throw new Error('会话分支数据无效')
  }
  const entries = new Map<string, SessionEntry>()
  for (const entry of history.entries) {
    if (!entry || typeof entry !== 'object' || typeof entry.type !== 'string' || (entry as { type: string }).type === 'session'
      || typeof entry.id !== 'string' || !entry.id || entries.has(entry.id)
      || (entry.parentId !== null && (typeof entry.parentId !== 'string' || !entry.parentId))
      || typeof entry.timestamp !== 'string') throw new Error('会话分支条目无效')
    entries.set(entry.id, entry)
  }
  // Validate before SDK traversal: broken chains/cycles must not truncate an
  // export or hang the main process. The SDK still selects the branch itself.
  const seen = new Set<string>()
  let id = history.leafId
  while (id !== null) {
    const entry = entries.get(id)
    if (!entry || seen.has(id)) throw new Error('会话分支链无效')
    seen.add(id)
    id = entry.parentId
  }
  const manager = SessionManager.inMemory(cwd, { id: sessionId }, history.entries)
  const header = manager.getHeader()
  if (!header || header.id !== sessionId || header.cwd !== cwd) throw new Error('会话导出身份无效')
  const branch = history.leafId === null ? [] : manager.getBranch(history.leafId)
  if (branch.length !== seen.size) throw new Error('会话分支已变化')
  const lines = [JSON.stringify(header)]
  let parentId: string | null = null
  for (const entry of branch) {
    lines.push(JSON.stringify({ ...entry, parentId }))
    parentId = entry.id
  }
  return `${lines.join('\n')}\n`
}

export async function writeSessionCommandJsonl(path: string, content: string, assertOwned: AssertOwned): Promise<void> {
  assertOwned()
  const handle = await open(path, 'wx', 0o600)
  try {
    assertOwned()
    await handle.writeFile(content, 'utf8')
    assertOwned()
    await handle.sync()
    assertOwned()
  } finally {
    await handle.close()
  }
  assertOwned()
}

/** Same-directory scratch + atomic hard-link no-replace publication.
 * Await the producer, scratch descriptor and cleanup through their real promises.
 * Failures retain scratch for recovery; post-publication cleanup reports a warning.
 */
export async function publishSessionCommandExport(
  destination: string, produce: (scratchPath: string) => Promise<void>, assertOwned: AssertOwned,
  warning: (message: string) => void = console.warn
): Promise<string> {
  let scratchDir: string | undefined
  let published = false
  try {
    assertOwned()
    const parent = dirname(destination)
    scratchDir = await mkdtemp(join(parent, '.pion-session-export-'))
    assertOwned()
    const scratchPath = join(scratchDir, basename(destination).toLowerCase().endsWith('.jsonl') ? 'session.jsonl' : 'session.html')
    await produce(scratchPath)
    assertOwned()
    await prepareExportFile(scratchPath, assertOwned)
    assertOwned()
    // No overwrite-capable rename/copy, even if the destination appeared after preflight.
    await link(scratchPath, destination)
    published = true
    await unlink(scratchPath)
    await rmdir(scratchDir)
    scratchDir = undefined
    return destination
  } catch (error) {
    const reason = (error as NodeJS.ErrnoException).code === 'EEXIST'
      ? '目标文件已存在，未覆盖' : error instanceof Error ? error.message : '导出失败'
    const message = `${published ? `已导出到 ${destination}，但后续收尾未完成` : '未发布导出文件'}：${reason}`
      + (scratchDir ? `；私有恢复目录：${scratchDir}` : '')
    if (published) {
      warning(message)
      return destination
    }
    throw new Error(message)
  }
}
