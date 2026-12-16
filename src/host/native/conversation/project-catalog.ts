import { basename } from 'node:path'
import { setImmediate } from 'node:timers/promises'
import type { ProjectMeta, SessionMeta } from '../../../shared/types'
import {
  validateNativeWorkspaceParams, type NativeProjectCatalogItem, type NativeProjectCatalogPage, type NativeWorkspaceResponses
} from '../../../shared/desktop-protocol/native-workspace'
import { AGENT_FRAME_BYTES, agentResponseBytes } from '../../frame-codec'

type Guard = () => void
type Worktrees = NativeWorkspaceResponses['project.worktrees']
interface Sources {
  listProjects(): Promise<ProjectMeta[]>
  readWorktrees(cwd: string, guard: Guard): Promise<Worktrees | null>
  listSessions(cwd: string): Promise<SessionMeta[]>
  streamSessions?(cwd: string): AsyncIterable<SessionMeta>
}
export type CatalogPublication = (settle: (published: boolean) => void) => void

const boundary = Symbol('publish ready sources before waiting')
function label(value: string | undefined): string {
  let result = ''
  for (const point of value?.trim() ?? '') {
    result += point.replace(/[\u0000-\u001f\u007f]/u, ' ').replace(/[\uD800-\uDFFF]/u, '\uFFFD')
  }
  return result.trimEnd()
}

export function catalogSessionLabel({ name, preview }: SessionMeta) {
  return label(name) || (preview !== '(no messages)' && label(preview)) || '未命名'
}

function catalogSession(cwd: string, session: SessionMeta): NativeProjectCatalogItem {
  const { path, id, mtime, totalTokens } = session
  return {
    kind: 'session', cwd, path, id, label: catalogSessionLabel(session),
    mtime,
    ...(totalTokens === undefined ? {} : { totalTokens })
  }
}


type Item = NativeProjectCatalogItem | typeof boundary
interface Cursor {
  generation: number
  nextOffset: number
  stream: AsyncGenerator<Item, void>
  carry?: NativeProjectCatalogItem
}

/** One published cursor per connection. Independent projects and branches
 * prepare concurrently; each branch identity precedes its streamed metadata. */
export function createNativeProjectCatalog(sources: Sources) {
  let cursor: Cursor | undefined
  let highWater = 0, pending = false, retired = false
  let awaitingPublication = false
  const reads = new Set<Promise<unknown>>()

  function observe<T>(operation: Promise<T>): Promise<T> {
    reads.add(operation)
    void operation.then(() => reads.delete(operation), () => reads.delete(operation))
    return operation
  }
  const discard = () => {
    const old = cursor
    cursor = undefined
    if (old) observe(old.stream.return())
  }
  const check = (guard: Guard) => {
    guard()
    if (retired) throw new Error('Project catalog unavailable')
  }
  async function read<T>(guard: Guard, operation: () => Promise<T>) {
    check(guard)
    try {
      const value = await observe(operation())
      check(guard)
      return { ok: true, value } as const
    } catch {
      check(guard)
      return { ok: false } as const
    }
  }

  // Keep one observed next() per source, draining ready rows before waiting.
  // Readiness order keeps a large hot bucket from starving other sources.
  async function* merge(streams: AsyncGenerator<Item, void>[], guard: Guard): AsyncGenerator<Item, void> {
    type Ready = { index: number, result: IteratorResult<Item, void> } | { index: number, error: unknown }
    let remaining = streams.length
    const ready = new Map<number, Ready>()
    let wake: (() => void) | undefined
    const publish = (value: Ready) => {
      ready.set(value.index, value)
      wake?.()
      wake = undefined
    }
    const advance = (index: number) => {
      void streams[index].next().then(
        result => publish({ index, result }), error => publish({ index, error })
      )
    }
    streams.forEach((_, index) => advance(index))
    try {
      while (remaining) {
        // A ready async iterator can cross several promise reactions before
        // advance publishes it. Give that chain one event-loop turn before
        // deciding this source needs a new page; slow sources stay independent.
        if (!ready.size) await setImmediate()
        if (!ready.size) {
          yield boundary
          // The consumer can pause at the boundary while a source becomes ready.
          if (!ready.size) await new Promise<void>(resolve => { wake = resolve })
        }
        check(guard)
        const index = ready.keys().next().value!
        const next = ready.get(index)!
        ready.delete(index)
        if ('error' in next) throw next.error
        if (next.result.done) remaining--
        else {
          advance(index)
          yield next.result.value
        }
      }
    } finally {
      await Promise.allSettled(streams.map(stream => observe(stream.return())))
    }
  }

  async function* rows(guard: Guard): AsyncGenerator<Item, void> {
    const grouped = await read(guard, () => sources.listProjects())
    if (!grouped.ok) throw new Error('Project list unavailable')
    const projects = grouped.value
    const registered = new Set(projects.map(project => project.cwd))
    for (const { cwd, name } of projects) {
      yield { kind: 'project', cwd, name: label(name) || label(basename(cwd)) || '未命名' }
    }
    if (projects.length) yield boundary // First paint needs no session discovery.
    async function* branch(projectCwd: string, tree: { cwd: string, isMain: boolean, gitBranch?: string, standalone?: string }): AsyncGenerator<Item, void> {
      const directory = tree.cwd
      yield { kind: 'worktree', projectCwd, cwd: directory,
        name: label(tree.gitBranch) || tree.standalone || '游离 HEAD',
        ...(tree.gitBranch && { gitBranch: tree.gitBranch }) }
      if (sources.streamSessions) {
        try {
          const iterator = sources.streamSessions(directory)[Symbol.asyncIterator]()
          try {
            for (;;) {
              const next = await read(guard, () => iterator.next())
              if (!next.ok) { yield { kind: 'unavailable', cwd: directory }; break }
              if (next.value.done) break
              yield catalogSession(directory, next.value.value)
            }
          } finally {
            if (iterator.return) {
              await observe(iterator.return())
            }
          }
        } catch {
          check(guard)
          yield { kind: 'unavailable', cwd: directory }
        }
      } else {
        const sessions = await read(guard, () => sources.listSessions(directory))
        if (sessions.ok) {
          for (const session of sessions.value) yield catalogSession(directory, session)
        } else yield { kind: 'unavailable', cwd: directory }
      }
    }
    async function* project({ cwd, name }: ProjectMeta): AsyncGenerator<Item, void> {
      const topology = await read(guard, () => sources.readWorktrees(cwd, () => check(guard)))
      const registry = topology.ok ? topology.value : undefined
      if (registry === undefined) yield { kind: 'topologyUnavailable', cwd }
      // Registered linked worktrees retain their independently grouped project.
      const branches = registry?.worktrees.filter(tree => tree.cwd === cwd || !registered.has(tree.cwd))
        ?? [{ cwd, isMain: true, standalone: label(name) || label(basename(cwd)) }]
      yield* merge(branches.map(tree => branch(cwd, tree)), guard)
    }
    yield* merge(projects.map(project), guard)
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
        const next = await observe(current.stream.next())
        check(guard)
        if (next.done) { done = true; break }
        item = next.value
      }
      if (item === boundary) {
        if (items.length) break
        continue
      }
      const cost = Buffer.byteLength(JSON.stringify(item)) + Number(items.length > 0)
      const shell = agentResponseBytes({ generation: current.generation, offset, nextOffset: offset + items.length + 1, items: [] })
      if (items.length && shell + wire + cost > AGENT_FRAME_BYTES) {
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
    async request(input: unknown, guard: Guard, onPublication?: CatalogPublication): Promise<NativeProjectCatalogPage> {
      check(guard)
      const { generation, offset } = validateNativeWorkspaceParams('project.catalog', input)
      if (pending || awaitingPublication) throw new Error('Project catalog read pending')
      if (offset === 0 && generation > highWater) {
        highWater = generation
        discard()
        const sourceGuard = () => {
          check(guard)
          if (cursor?.generation !== generation) throw new Error('Project catalog cursor retired')
        }
        cursor = { generation, nextOffset: 0, stream: rows(sourceGuard) }
      }
      const current = cursor
      if (!current || current.generation !== generation || current.nextOffset !== offset) throw new Error('Project catalog cursor retired')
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
    async drain() {
      // Retirement removes display ownership immediately. Keep the original
      // next/return chain until the source's own finalizer has actually settled.
      while (reads.size) await Promise.allSettled([...reads])
    },
    assertClosed() {
      if (pending || awaitingPublication || reads.size) throw new Error('Project catalog read still pending')
    }
  }
}
