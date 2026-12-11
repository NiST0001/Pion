import { basename, isAbsolute, resolve } from 'node:path'
import { setImmediate } from 'node:timers/promises'
import type { ProjectMeta, SessionMeta } from '../../../shared/types'
import {
  parseNativeWorkspaceParams, type NativeProjectCatalogItem, type NativeProjectCatalogPage, type NativeWorkspaceResponses
} from '../../../shared/desktop-protocol/native-workspace'
import { NATIVE_HISTORY_RESPONSE_BYTES } from './history-encoding'

type Guard = () => void
type Worktrees = NativeWorkspaceResponses['project.worktrees']
interface Sources {
  listProjects(): Promise<ProjectMeta[]>
  readWorktrees(cwd: string, guard: Guard): Promise<Worktrees | null>
  listSessions(cwd: string): Promise<SessionMeta[]>
}
export type CatalogPublication = (settle: (published: boolean) => void) => void

const IDLE_MS = 60_000
const boundary = Symbol('publish before reading another source')
export const isExactPath = (value: string) => typeof value === 'string' && value.length <= 4096
  && isAbsolute(value) && resolve(value) === value && !/\0|[\uD800-\uDFFF]/u.test(value)

function label(value: string | undefined): string {
  let result = ''
  for (const point of value?.trim() ?? '') {
    result += point.replace(/[\u0000-\u001f\u007f]/u, ' ').replace(/[\uD800-\uDFFF]/u, '\uFFFD')
  }
  return result.trimEnd()
}

function catalogSession(cwd: string, session: SessionMeta): NativeProjectCatalogItem | undefined {
  if (session.projectCwd !== cwd || !isExactPath(session.path)
    || typeof session.id !== 'string' || session.id.length > 512
    || !/^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/.test(session.id)) return
  const { path, id, name, preview, mtime, totalTokens } = session
  return {
    kind: 'session', cwd, path, id, label: label(name) || (preview !== '(no messages)' && label(preview)) || '未命名',
    ...(Number.isFinite(mtime) ? { mtime } : {}),
    ...(typeof totalTokens === 'number' && Number.isSafeInteger(totalTokens) && totalTokens >= 0 ? { totalTokens } : {})
  }
}


type Item = NativeProjectCatalogItem | typeof boundary
interface Cursor {
  generation: number
  nextOffset: number
  stream: AsyncGenerator<Item, void>
  carry?: NativeProjectCatalogItem
}

/** One actual page operation and one progressive snapshot per connection. The
 * project order is captured once; each registry / exact-cwd bucket freezes on
 * first read. No global display array, rescan or replay on continuation. */
export function createNativeProjectCatalog(sources: Sources) {
  let cursor: Cursor | undefined
  let idle: ReturnType<typeof setTimeout> | undefined
  let highWater = 0, pending = false, retired = false
  let awaitingPublication = false
  let closeUnknown: unknown

  const clearIdle = () => { clearTimeout(idle); idle = undefined }
  const discard = () => { clearIdle(); cursor = undefined }
  const check = (guard: Guard) => {
    guard()
    if (retired || closeUnknown) throw new Error('Project catalog unavailable')
  }
  async function read<T>(guard: Guard, operation: () => Promise<T>) {
    check(guard)
    let value: T
    try {
      value = await operation()
    } catch (error) {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown === true) {
        closeUnknown = error
        throw error
      }
      check(guard)
      return { ok: false } as const
    }
    check(guard)
    return { ok: true, value } as const
  }

  async function* rows(guard: Guard): AsyncGenerator<Item, void> {
    const grouped = await read(guard, () => sources.listProjects())
    if (!grouped.ok) throw new Error('Project list unavailable')
    const projects = grouped.value
    const registered = new Set<string>()
    for (const { cwd } of projects) {
      if (!isExactPath(cwd) || registered.has(cwd)) throw new Error('Invalid grouped project identity')
      registered.add(cwd)
    }
    for (const { cwd, name } of projects) {
      yield { kind: 'project', cwd, name: label(name) || label(basename(cwd)) || '未命名' }
    }
    if (projects.length) yield boundary // First paint needs no session discovery.
    const ownedBranches = new Set<string>()
    for (const [index, { cwd, name }] of projects.entries()) {
      await setImmediate()
      const topology = await read(guard, () => sources.readWorktrees(cwd, () => check(guard)))
      const registry = topology.ok ? topology.value : undefined
      // Keep independently grouped records in their own project. Git can
      // still list a missing linked worktree that ProjectStore kept separate.
      const separate = (directory: string) => directory !== cwd && registered.has(directory)
      let worktrees = registry?.worktrees?.filter(tree => !separate(tree.cwd))
      if (registry === undefined || (registry && (registry.projectCwd !== cwd || !worktrees || !worktrees.some(tree => tree.cwd === cwd)
        || registry.worktrees.some(tree => !isExactPath(tree.cwd) || tree.projectCwd !== cwd)
        || worktrees.some(tree => ownedBranches.has(tree.cwd))))) {
        worktrees = undefined
        yield { kind: 'topologyUnavailable', cwd }
      }
      const branches = worktrees ?? [{ cwd, isMain: true, gitBranch: label(name) || label(basename(cwd)) }]
      for (const [branchIndex, tree] of branches.entries()) {
        const directory = tree.cwd
        ownedBranches.add(directory)
        yield { kind: 'worktree', projectCwd: cwd, cwd: directory,
          name: label(tree.gitBranch) || (tree.isMain ? 'main' : label(basename(directory))) || '未命名' }
        await setImmediate()
        const sessions = await read(guard, () => sources.listSessions(directory))
        let unavailable = !sessions.ok
        if (sessions.ok) {
          for (const session of sessions.value) {
            const item = catalogSession(directory, session)
            if (item) yield item
            else unavailable = true
          }
        }
        if (unavailable) yield { kind: 'unavailable', cwd: directory }
        // The next segment has at least a branch identity. No empty terminal
        // page is needed after the last (possibly empty) source.
        if (branchIndex + 1 < branches.length || index + 1 < projects.length) yield boundary
      }
    }
  }

  async function page(current: Cursor, offset: number, guard: Guard): Promise<NativeProjectCatalogPage> {
    const items: NativeProjectCatalogItem[] = []
    let wire = 0, done = false
    for (;;) {
      check(guard)
      let item: Item
      if (current.carry) {
        item = current.carry
        current.carry = undefined
      } else {
        const next = await current.stream.next()
        check(guard)
        if (next.done) { done = true; break }
        item = next.value
      }
      if (item === boundary) {
        if (items.length) break
        continue
      }
      const cost = Buffer.byteLength(JSON.stringify(item)) + Number(items.length > 0)
      const shell = Buffer.byteLength(JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true,
        value: { generation: current.generation, offset, nextOffset: offset + items.length + 1, items: [] } }))
      if (items.length && shell + wire + cost > NATIVE_HISTORY_RESPONSE_BYTES) {
        current.carry = item
        break
      }
      items.push(item)
      wire += cost
    }
    const nextOffset = offset + items.length
    if (!Number.isSafeInteger(nextOffset)) throw new Error('Project catalog offset exhausted')
    return { generation: current.generation, offset, nextOffset: done ? null : nextOffset, items }
  }

  return {
    async request(raw: unknown, guard: Guard, onPublication?: CatalogPublication): Promise<NativeProjectCatalogPage> {
      check(guard)
      const { generation, offset } = parseNativeWorkspaceParams('project.catalog', raw)
      if (pending || awaitingPublication) throw new Error('Project catalog read pending')
      if (offset === 0 && generation > highWater) {
        highWater = generation
        discard()
        cursor = { generation, nextOffset: 0, stream: rows(guard) }
      }
      const current = cursor
      if (!current || current.generation !== generation || current.nextOffset !== offset) throw new Error('Project catalog cursor retired')
      clearIdle()
      pending = true
      try {
        const result = await page(current, offset, guard)
        check(guard)
        const { nextOffset } = result
        let settled = false
        const settle = (delivered: boolean) => {
          if (settled || cursor !== current) return
          settled = true
          awaitingPublication = false
          if (!delivered || nextOffset === null) { discard(); return }
          current.nextOffset = nextOffset
          idle = setTimeout(discard, IDLE_MS)
          idle.unref()
        }
        awaitingPublication = true
        if (onPublication) onPublication(settle)
        else settle(true)
        return result
      } catch (error) {
        awaitingPublication = false
        discard()
        throw error
      } finally { pending = false }
    },
    retire() { retired = true; awaitingPublication = false; discard() },
    assertClosed() {
      if (closeUnknown) throw closeUnknown
      if (pending || awaitingPublication) throw new Error('Project catalog read still pending')
    }
  }
}
