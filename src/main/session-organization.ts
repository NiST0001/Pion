import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { settleJsonQueue, writeAtomicJson } from './atomic-json-file'
import {
  applyValidatedSessionOrganizationChange, FOLDER_FIELDS, PLACEMENT_FIELDS,
  validateSessionOrganization,
  validateSessionOrganizationChange,
  type SessionOrganization
} from '../shared/session-organization'

export function sessionOrganizationFilePath(userData: string): string {
  return join(userData, 'pion-session-organization.json')
}

/** One serial queue covers reads, publication and temporary-file cleanup.
 * The only filesystem target comes from the trusted constructor, never a placement. */
export class SessionOrganizationStore {
  private pending: Promise<unknown> = Promise.resolve()
  private closing = false

  constructor(private readonly path: () => string) {}

  private serial<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closing) return Promise.reject(new Error('应用正在退出，会话整理已停止接收新操作。'))
    const result = this.pending.then(operation)
    this.pending = settleJsonQueue(result)
    return result
  }

  private async read(path: string): Promise<{ value: SessionOrganization; stored: Record<string, unknown> }> {
    let content: string
    try { content = await readFile(path, 'utf8') } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return { value: { version: 1, revision: 0, folders: [], sessions: [] }, stored: {} }
      throw error
    }
    const stored = JSON.parse(content) as Record<string, unknown>
    // Disk extension fields round-trip separately from the public canonical snapshot.
    const select = (value: unknown, keys: string[]) => {
      if (!value || typeof value !== 'object' || Array.isArray(value)) return value
      return Object.fromEntries(Object.entries(value).filter(([key]) => keys.includes(key)))
    }
    const value = validateSessionOrganization({
      ...select(stored, ['version', 'revision', 'folders', 'sessions']) as object,
      folders: Array.isArray(stored?.folders) ? stored.folders.map(entry => select(entry, FOLDER_FIELDS)) : stored?.folders,
      sessions: Array.isArray(stored?.sessions) ? stored.sessions.map(entry => select(entry, PLACEMENT_FIELDS)) : stored?.sessions
    })
    return { value, stored }
  }

  get(): Promise<SessionOrganization> {
    return this.withSnapshot(value => Promise.resolve(value))
  }

  /** Keep archive edits ordered with the actual removal of selected session files. */
  withSnapshot<T>(work: (snapshot: SessionOrganization) => Promise<T>): Promise<T> {
    return this.serial(async () => work((await this.read(this.path())).value))
  }

  rename(paths: import('./project-paths').ProjectPaths): Promise<void> {
    return this.serial(async () => {
      const path = this.path()
      const { value, stored } = await this.read(path)
      if (![...value.folders, ...value.sessions].some(row => paths.directories.has(row.cwd))) return
      const folders = value.folders.map(row => ({ ...row, cwd: paths.cwd(row.cwd) }))
      const sessions = value.sessions.map(row => ({ ...row, cwd: paths.cwd(row.cwd), path: paths.session(row.path) }))
      const next = validateSessionOrganization({ ...value, revision: value.revision + 1, folders, sessions })
      const merge = (old: unknown, rows: object[]) => rows.map((row, i) => ({ ...(old as object[])[i], ...row }))
      await writeAtomicJson(path, { ...stored, revision: next.revision,
        folders: merge(stored.folders, folders), sessions: merge(stored.sessions, sessions) })
    })
  }

  shutdown(): Promise<void> {
    this.closing = true
    return this.pending.then(() => undefined)
  }

  async update(input: unknown, assertCurrent: () => void = () => {}, expectedRevision?: number): Promise<SessionOrganization> {
    // Capture the patch before it waits behind another filesystem transaction.
    const change = validateSessionOrganizationChange(input)
    return this.serial(async () => {
      assertCurrent()
      const path = this.path()
      const { value: current, stored } = await this.read(path)
      assertCurrent()
      if (expectedRevision !== undefined && current.revision !== expectedRevision) {
        throw new Error('Organization changed; refresh before saving')
      }
      const next = applyValidatedSessionOrganizationChange(current, change)
      assertCurrent()
      const folders = new Map((stored.folders as Record<string, unknown>[] | undefined)?.map(entry => [entry.id, entry]))
      const sessions = new Map((stored.sessions as Record<string, unknown>[] | undefined)?.map(entry => [JSON.stringify([entry.cwd, entry.path]), entry]))
      const extensions = (entry: Record<string, unknown> | undefined, known: string[]) =>
        Object.fromEntries(Object.entries(entry ?? {}).filter(([key]) => !known.includes(key)))
      await writeAtomicJson(path, {
        ...stored, ...next,
        folders: next.folders.map(entry => ({ ...extensions(folders.get(entry.id), FOLDER_FIELDS), ...entry })),
        sessions: next.sessions.map(entry => ({ ...extensions(sessions.get(JSON.stringify([entry.cwd, entry.path])), PLACEMENT_FIELDS), ...entry }))
      }, assertCurrent)
      return next
    })
  }
}
