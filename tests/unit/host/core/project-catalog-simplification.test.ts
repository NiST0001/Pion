import { expect, it, vi } from 'vitest'
import { createNativeProjectCatalog } from '../../../../src/host/native/conversation/project-catalog'
import { AGENT_FRAME_BYTES } from '../../../../src/host/agent-pipe'
import type { SessionMeta } from '../../../../src/shared/types'
import type { NativeProjectCatalogItem } from '../../../../src/shared/desktop-protocol/native-workspace'

const guard = () => {}
const params = (generation: number, offset: number) => ({ generation, offset })
const project = (cwd: string) => ({ cwd, name: cwd, addedAt: 1, lastUsedAt: 1 })
const session = (cwd: string, id = cwd.slice(1), mtime = 1): SessionMeta => ({
  projectCwd: cwd, path: `${cwd}/${id}.jsonl`, id, name: id, preview: '', mtime,
  timestamp: '2025-01-01T00:00:00Z', messageCount: 1
})
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}

it('publishes independent sources while one Git read and one session stream wait, using real G1 JSON sizes', async () => {
  const git = deferred<null>(), bucket = deferred<void>()
  const sources = {
    listProjects: async () => ['/a', '/b', '/c'].map(project),
    readWorktrees: vi.fn((cwd: string) => cwd === '/a' ? git.promise : Promise.resolve(null)),
    listSessions: vi.fn(async (cwd: string) => [session(cwd)]),
    async *streamSessions(cwd: string) {
      if (cwd === '/b') { yield session(cwd, 'early'); await bucket.promise }
      yield session(cwd, 'final', 3)
    }
  }
  const catalog = createNativeProjectCatalog(sources)
  const collected: NativeProjectCatalogItem[] = []
  let offset: number | null = 0
  async function next() {
    const page = await catalog.request(params(1, offset!), guard)
    const wire = JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: page })
    expect(Buffer.byteLength(wire)).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
    collected.push(...JSON.parse(wire).value.items)
    offset = page.nextOffset
  }
  try {
    await next()
    expect(collected).toEqual(['/a', '/b', '/c'].map(cwd => ({ kind: 'project', cwd, name: cwd })))
    for (let count = 0; count < 6 && !collected.some(row => row.kind === 'session' && row.cwd === '/c'); count++) await next()
    expect(collected.some(row => row.kind === 'session' && row.cwd === '/c')).toBe(true)
    expect(collected.some(row => row.kind === 'session' && row.cwd === '/b' && row.id === 'early')).toBe(true)
    expect(collected.some(row => row.kind === 'worktree' && row.cwd === '/a')).toBe(false)
    git.resolve(null); bucket.resolve()
    while (offset !== null) await next()
    for (const cwd of ['/a', '/b', '/c']) {
      const parent = collected.findIndex(row => row.kind === 'worktree' && row.cwd === cwd)
      expect(parent).toBeGreaterThan(-1)
      expect(collected.findIndex(row => row.kind === 'session' && row.cwd === cwd)).toBeGreaterThan(parent)
    }
    expect(sources.listSessions).not.toHaveBeenCalled()
  } finally { git.resolve(null); bucket.resolve(); catalog.retire() }
})

it('allows same-path metadata updates and isolates old-generation reads after refresh', async () => {
  const held = deferred<void>()
  let calls = 0
  const catalog = createNativeProjectCatalog({
    listProjects: async () => [project('/a')], readWorktrees: async () => null, listSessions: async () => [],
    async *streamSessions() {
      const old = calls++ === 0
      yield session('/a', 'same', old ? 1 : 3)
      if (old) await held.promise
      yield session('/a', 'same', old ? 2 : 4)
    }
  })
  try {
    let first = await catalog.request(params(1, 0), guard)
    for (let count = 0; count < 5 && !first.items.some(row => row.kind === 'session'); count++) {
      first = await catalog.request(params(1, first.nextOffset!), guard)
    }
    expect(first.items.some(row => row.kind === 'session')).toBe(true)
    let page = await catalog.request(params(2, 0), guard)
    held.resolve()
    const current: NativeProjectCatalogItem[] = [...page.items]
    while (page.nextOffset !== null) {
      page = await catalog.request(params(2, page.nextOffset), guard)
      current.push(...page.items)
    }
    expect(current.filter(row => row.kind === 'session').map(row => row.mtime)).toEqual([3, 4])
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(() => catalog.assertClosed()).not.toThrow()
  } finally { held.resolve(); catalog.retire() }
})

it('keeps a published cursor after a long pause and permits ordinary source failure retry', async () => {
  vi.useFakeTimers()
  const unknown = Object.assign(new Error('Git source failure'), { closeUnknown: true })
  const readWorktrees = vi.fn().mockRejectedValueOnce(unknown).mockResolvedValue(null)
  const catalog = createNativeProjectCatalog({ listProjects: async () => [project('/a')], readWorktrees,
    listSessions: async () => [session('/a', 'sdk:id with spaces')] })
  try {
    const head = await catalog.request(params(1, 0), guard)
    await vi.advanceTimersByTimeAsync(120_000)
    let offset = head.nextOffset
    const rows: NativeProjectCatalogItem[] = []
    while (offset !== null) {
      const page = await catalog.request(params(1, offset), guard)
      rows.push(...page.items); offset = page.nextOffset
    }
    expect(rows).toContainEqual({ kind: 'topologyUnavailable', cwd: '/a' })
    expect(rows.some(row => row.kind === 'session' && row.id === 'sdk:id with spaces')).toBe(true)
    await catalog.drain()
    expect(() => catalog.assertClosed()).not.toThrow()
    expect((await catalog.request(params(2, 0), guard)).generation).toBe(2)
  } finally { catalog.retire(); vi.useRealTimers() }
})

it('prepares sibling branches independently and shares ready pages fairly with a hot bucket', async () => {
  const held = deferred<SessionMeta[]>()
  const branches = ['/a', '/slow', '/fast']
  const catalog = createNativeProjectCatalog({ listProjects: async () => [project('/a')],
    readWorktrees: async () => ({ cwd: '/a', projectCwd: '/a', selectionRevision: 1,
      worktrees: branches.map(cwd => ({ cwd, projectCwd: '/a', isMain: cwd === '/a', isCurrent: cwd === '/a' })) }),
    listSessions: async cwd => cwd === '/slow' ? held.promise : cwd === '/a'
      ? Array.from({ length: 1700 }, (_, index) => session(cwd, `${index}`)) : [session(cwd)] })
  const rows: NativeProjectCatalogItem[] = []
  try {
    let page = await catalog.request(params(1, 0), guard)
    for (let count = 0; count < 10 && !rows.some(row => row.kind === 'session' && row.cwd === '/fast'); count++) {
      page = await catalog.request(params(1, page.nextOffset!), guard)
      rows.push(...page.items)
    }
    const fast = rows.findIndex(row => row.kind === 'session' && row.cwd === '/fast')
    expect(fast).toBeGreaterThan(-1)
    expect(fast).toBeLessThan(20)
    expect(rows.some(row => row.kind === 'session' && row.cwd === '/slow')).toBe(false)
    held.resolve([])
    while (page.nextOffset !== null) page = await catalog.request(params(1, page.nextOffset), guard)
  } finally { held.resolve([]); catalog.retire() }
})

it.each([false, true])('packs 3000 ready rows into real byte-sized pages (stream=%s)', async streamed => {
  const sessions = Array.from({ length: 3000 }, (_, index) => session('/a', `${index}`))
  const catalog = createNativeProjectCatalog({ listProjects: async () => [project('/a')],
    readWorktrees: async () => null, listSessions: async () => sessions,
    ...(streamed ? { async *streamSessions() { yield* sessions } } : {}) })
  let offset: number | null = 0, rows = 0
  const encodedBytes: number[] = []
  try {
    while (offset !== null) {
      const page = await catalog.request(params(1, offset), guard)
      const wire = JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: page })
      const bytes = Buffer.byteLength(wire)
      expect(bytes).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      encodedBytes.push(bytes)
      rows += page.items.filter(row => row.kind === 'session').length
      offset = page.nextOffset
    }
    expect(rows).toBe(3000)
    expect(encodedBytes).toEqual([154, 266846])
  } finally { catalog.retire() }
})

it('drains results published during a page break while one source stays pending', async () => {
  const gates = Array.from({ length: 12 }, () => deferred<void>())
  const slow = deferred<void>()
  const catalog = createNativeProjectCatalog({ listProjects: async () => ['/slow', '/fast'].map(project),
    readWorktrees: async () => null, listSessions: async () => [],
    async *streamSessions(cwd) {
      if (cwd === '/slow') { await slow.promise; return }
      for (const [index, gate] of gates.entries()) {
        await gate.promise
        yield session(cwd, String(index))
      }
    } })
  try {
    let page = await catalog.request(params(1, 0), guard)
    const rows = [...page.items]
    for (const gate of gates) {
      gate.resolve()
      await new Promise<void>(done => setImmediate(done))
      page = await catalog.request(params(1, page.nextOffset!), guard)
      rows.push(...page.items)
    }
    slow.resolve()
    while (page.nextOffset !== null) {
      page = await catalog.request(params(1, page.nextOffset), guard)
      rows.push(...page.items)
    }
    expect(rows.filter(row => row.kind === 'session').map(row => row.id)).toEqual(gates.map((_, i) => String(i)))
  } finally { slow.resolve(); gates.forEach(gate => gate.resolve()); catalog.retire(); await catalog.drain() }
})

it('keeps emitted metadata and marks only a failed stream source unavailable', async () => {
  const catalog = createNativeProjectCatalog({ listProjects: async () => ['/a', '/b'].map(project),
    readWorktrees: async () => null, listSessions: async () => [],
    async *streamSessions(cwd: string) {
      yield session(cwd)
      if (cwd === '/a') throw Object.assign(new Error('source failed after a row'), { closeUnknown: true })
    } })
  let offset: number | null = 0
  const rows: NativeProjectCatalogItem[] = []
  try {
    while (offset !== null) {
      const page = await catalog.request(params(1, offset), guard)
      rows.push(...page.items); offset = page.nextOffset
    }
    expect(rows.filter(row => row.kind === 'session')).toHaveLength(2)
    expect(rows.filter(row => row.kind === 'unavailable')).toEqual([{ kind: 'unavailable', cwd: '/a' }])
    await catalog.drain()
    expect(() => catalog.assertClosed()).not.toThrow()
    expect((await catalog.request(params(2, 0), guard)).generation).toBe(2)
  } finally { catalog.retire() }
})

it('drains a retired source through both the pending next and its actual finalizer', async () => {
  const next = deferred<void>(), closing = deferred<void>(), started = deferred<void>()
  let closed = false
  const catalog = createNativeProjectCatalog({ listProjects: async () => ['/a', '/b'].map(project),
    readWorktrees: async () => null, listSessions: async () => [],
    async *streamSessions(cwd: string) {
      if (cwd === '/b') { yield session(cwd); return }
      try { started.resolve(); await next.promise; yield session(cwd) }
      finally { await closing.promise; closed = true }
    } })
  try {
    const head = await catalog.request(params(1, 0), guard)
    await catalog.request(params(1, head.nextOffset!), guard)
    await started.promise
    catalog.retire()
    let drained = false
    const drain = catalog.drain().then(() => { drained = true })
    expect(() => catalog.assertClosed()).toThrow('pending')
    next.resolve()
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(closed).toBe(false)
    expect(drained).toBe(false)
    expect(() => catalog.assertClosed()).toThrow('pending')
    closing.resolve()
    await drain
    expect(closed).toBe(true)
    expect(() => catalog.assertClosed()).not.toThrow()
    await expect(catalog.request(params(2, 0), guard)).rejects.toThrow('unavailable')
  } finally { next.resolve(); closing.resolve(); catalog.retire() }
})

it('projects display labels to valid Unicode scalars without narrowing identity strings', async () => {
  const catalog = createNativeProjectCatalog({ listProjects: async () => [{ ...project('/a'), name: ' 项\u0000目\uD800🙂 ' }],
    readWorktrees: async () => null, listSessions: async () => [{ ...session('/a', 'sdk:id with spaces'), name: '名\u0007称\uDC00🙂' }] })
  const rows: NativeProjectCatalogItem[] = []
  try {
    let offset: number | null = 0
    while (offset !== null) {
      const page = await catalog.request(params(1, offset), guard)
      rows.push(...page.items); offset = page.nextOffset
    }
    expect(rows).toContainEqual({ kind: 'project', cwd: '/a', name: '项 目�🙂' })
    expect(rows).toContainEqual(expect.objectContaining({ kind: 'session', id: 'sdk:id with spaces', label: '名 称�🙂' }))
    for (const row of rows) if (row.kind === 'project' || row.kind === 'worktree' || row.kind === 'session') {
      expect(row.kind === 'session' ? row.label : row.name).not.toMatch(/[\uD800-\uDFFF\u0000-\u001f\u007f]/u)
    }
  } finally { catalog.retire() }
})

it('observes background source reads through retirement without admitting their rows', async () => {
  const held = deferred<null>()
  const catalog = createNativeProjectCatalog({ listProjects: async () => ['/a', '/b'].map(project),
    readWorktrees: cwd => cwd === '/a' ? held.promise : Promise.resolve(null), listSessions: async () => [] })
  const head = await catalog.request(params(1, 0), guard)
  await catalog.request(params(1, head.nextOffset!), guard)
  catalog.retire()
  expect(() => catalog.assertClosed()).toThrow('pending')
  held.resolve(null)
  await new Promise(resolve => setTimeout(resolve, 0))
  expect(() => catalog.assertClosed()).not.toThrow()
})
