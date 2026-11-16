import { afterEach, describe, expect, it, vi } from 'vitest'
import * as fs from 'node:fs/promises'
import type { FileHandle } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { NativeHistoryReader, NATIVE_HISTORY_LIMITS, NATIVE_HISTORY_RESPONSE_BYTES } from '../../../../src/host/native/conversation/history-reader'

// No SDK client/factory/runtime is loaded by this focused reader suite. Capture
// the public inMemory boundary and emulate only getBranch's parent walk.
const memory = vi.hoisted(() => vi.fn((_cwd: string, _options: unknown, entries: Record<string, any>[]) => {
  const tree = entries.slice(1)
  const byId = new Map(tree.map(entry => [entry.id, entry]))
  const branch: Record<string, any>[] = []
  let node = tree.at(-1)
  while (node) { branch.unshift(node); node = byId.get(node.parentId) }
  return { getLeafId: () => tree.at(-1)?.id ?? null, getBranch: () => branch }
}))
vi.mock('@earendil-works/pi-coding-agent', () => ({ SessionManager: { inMemory: memory } }))
vi.mock('node:fs/promises', async importOriginal => {
  const original = await importOriginal<typeof import('node:fs/promises')>()
  return { ...original, open: vi.fn(original.open), lstat: vi.fn(original.lstat) }
})
const actualFs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
const roots: string[] = []
const readers: NativeHistoryReader[] = []
const leakedForCleanup: FileHandle[] = []
const header = { type: 'session', version: 3, id: 'session-real', timestamp: '2026-01-01T00:00:00.000Z', cwd: '/workspace' }
const entry = (id: string, parentId: string | null, role = 'user', content: unknown = id) => ({
  type: 'message', id, parentId, timestamp: '2026-01-01T00:00:01.000Z',
  message: { role, content, timestamp: 1767225601000.5, usage: { cost: { total: 0.0123 } }, source: 'private' }
})
async function fixture(lines: unknown[] = [header, entry('u1', null)]) {
  const root = await fs.mkdtemp(join(tmpdir(), 'pion-native-history-'))
  roots.push(root)
  const bucket = sessionDiscoveryDirectory('/workspace', root)
  await fs.mkdir(bucket, { recursive: true })
  const path = join(bucket, 'history.jsonl')
  await fs.writeFile(path, lines.map(line => JSON.stringify(line)).join('\n'))
  const reader = new NativeHistoryReader(root)
  readers.push(reader)
  const target = { cwd: '/workspace', sessionPath: path, sessionId: 'session-real', selectionRevision: 1 }
  const params = { target, before: null, limit: 200, sourceRevision: null }
  return { root, bucket, path, reader, target, params }
}
const deferred = () => {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}
afterEach(async () => {
  vi.mocked(fs.open).mockImplementation(actualFs.open)
  vi.mocked(fs.lstat).mockImplementation(actualFs.lstat)
  await Promise.allSettled(readers.splice(0).map(reader => reader.shutdown()))
  for (const handle of leakedForCleanup.splice(0)) await handle.close()
  for (const root of roots.splice(0)) await fs.rm(root, { recursive: true, force: true })
  memory.mockClear()
})

describe.skipIf(process.platform !== 'linux')('NativeHistoryReader', () => {
  it('constructs with metadata only; preserves bytes, IDs, floating-point JSON and real branch offsets', async () => {
    const f = await fixture([header, entry('u1', null), entry('discarded', 'u1'),
      { type: 'custom', id: 'hidden', parentId: 'u1', timestamp: header.timestamp, data: { private: 'widget' } },
      entry('a1', 'hidden', 'assistant', [{ type: 'text', text: 'answer', textSignature: 'private' },
        { type: 'toolCall', name: 'write', arguments: { secret: true } }])])
    expect(fs.open).not.toHaveBeenCalled()
    expect(memory).not.toHaveBeenCalled()
    const before = await fs.readFile(f.path)
    const response = await f.reader.page({ ...f.params, limit: 2 }, () => {})
    expect(response.page).toMatchObject({ start: 1, end: 3, total: 3, leafId: 'a1', toolResults: [] })
    expect(response.page.entries.map(value => value.id)).toEqual(['hidden', 'a1'])
    expect(response.page.entries[0]).toEqual({ type: 'custom', id: 'hidden', parentId: 'u1', timestamp: header.timestamp })
    expect(response.page.entries).toHaveLength(response.page.end - response.page.start)
    expect(response.page.entries[1]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: 'answer' }], timestamp: 1767225601000.5 })
    expect(JSON.stringify(response)).not.toMatch(/widget|private|usage|source"|toolCall|discarded/)
    expect(await fs.readFile(f.path)).toEqual(before)
    expect(before.at(-1)).not.toBe(10)
    expect(memory.mock.calls[0]![2][1].message.usage.cost.total).toBe(0.0123)
    const older = await f.reader.page({ ...f.params, before: 1, limit: 1, sourceRevision: response.sourceRevision }, () => {})
    expect(older.page.entries[0]!.id).toBe('u1')
    const indexed = await f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {})
    expect(indexed.index.landmarks).toEqual([{ entryId: 'u1', entryIndex: 0, ordinal: 1, snippet: 'u1', timestamp: header.timestamp.replace('00.000', '01.000'), messageTimestamp: 1767225601000.5 }])
    await fs.appendFile(f.path, '\n')
    await expect(f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {})).rejects.toThrow()
  })

  it('preserves actual call/result IDs and text-only results without arguments, usage or images', async () => {
    const result = entry('result-sdk', 'assistant-sdk', 'toolResult', [
      { type: 'text', text: 'original failure' }, { type: 'image', data: 'private-bytes', mimeType: 'image/png' }])
    Object.assign(result.message, { toolCallId: 'call-sdk', isError: true })
    const f = await fixture([header, entry('assistant-sdk', null, 'assistant', [
      { type: 'toolCall', id: 'call-sdk', name: 'write', arguments: { secret: 'raw-param' } }]), result])
    const page = await f.reader.page(f.params, () => {})
    expect(page.page.entries[0]).toMatchObject({ id: 'assistant-sdk', message: { role: 'assistant',
      content: [{ type: 'toolCall', id: 'call-sdk', name: 'write' }] } })
    expect(page.page.entries[1]).toMatchObject({ id: 'result-sdk', message: { role: 'toolResult',
      toolCallId: 'call-sdk', isError: true, content: [{ type: 'text', text: 'original failure' }] } })
    expect(JSON.stringify(page)).not.toMatch(/arguments|raw-param|private-bytes|usage|source"/)
  })

  it('projects full selected-branch tasks independently of history windows without replay', async () => {
    const snapshot = (id: string, parentId: string | null, tasks: unknown[]) => ({
      type: 'custom', customType: 'pion-task-state', id, parentId, timestamp: header.timestamp,
      data: { native: 'pion', tasks }
    })
    const f = await fixture([header,
      snapshot('task', null, [{ id: 1, subject: 'selected', status: 'pending' }]),
      snapshot('abandoned', 'task', [{ id: 2, subject: 'wrong branch', status: 'pending' }]),
      entry('leaf', 'task')])
    const before = await fs.readFile(f.path)
    const display = await f.reader.taskDisplay(f.target, () => {})
    expect(display).toMatchObject({ status: 'persisted-display', target: f.target, leafId: 'leaf',
      tasks: [{ id: 1, title: 'selected', status: 'pending' }] })
    expect(display.sourceRevision).toMatch(/^nh1:[a-f0-9]{64}$/)
    const page = await f.reader.page({ ...f.params, limit: 1 }, () => {})
    expect(page.sourceRevision).toBe(display.sourceRevision)
    expect(page.page.entries.map(e => e.id)).toEqual(['leaf'])
    expect(await fs.readFile(f.path)).toEqual(before)
    await fs.appendFile(f.path, `\n${JSON.stringify(snapshot('clear', 'leaf', []))}`)
    expect(await f.reader.taskDisplay(f.target, () => {})).toMatchObject({ leafId: 'clear', tasks: [] })
  })
  it('keeps task display pending until actual descriptor closes and rejects old selections', async () => {
    const f = await fixture()
    const entered = deferred(); const released = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args: Parameters<typeof fs.open>) => {
      const handle = await actualFs.open(...args)
      if (String(args[0]).endsWith('/history.jsonl')) {
        const close = handle.close.bind(handle)
        handle.close = async () => { entered.resolve(); await released.promise; return close() }
      }
      return handle
    })
    let current = true
    const pending = f.reader.taskDisplay(f.target, () => { if (!current) throw new Error('old selection') })
    const outcome = pending.catch(error => error)
    await entered.promise
    let shutdownDone = false
    current = false
    const shutdown = f.reader.shutdown().then(() => { shutdownDone = true })
    await Promise.resolve()
    expect(shutdownDone).toBe(false)
    released.resolve()
    expect(await outcome).toBeInstanceOf(Error)
    await shutdown
    expect(shutdownDone).toBe(true)
  })

  it('retires a caller selection without retiring the connection-owned shared reader', async () => {
    const f = await fixture()
    await expect(f.reader.taskDisplay(f.target, () => { throw new Error('old selection') })).rejects.toBeInstanceOf(Error)
    const current = await f.reader.taskDisplay(f.target, () => {})
    expect(current.status).toBe('persisted-display')
    expect(current.target).toEqual(f.target)
  })

  it('projects only selected-branch validated turn receipts across page boundaries', async () => {
    const startedAt = 1767225601000.5
    const timing = { startedAt, finishedAt: startedAt + 1200, durationMs: 1200, outcome: 'completed' }
    const receipt = (id: string, parentId: string, data: unknown) => ({
      type: 'custom', id, parentId, timestamp: header.timestamp, customType: 'pion-turn-timing', data
    })
    const record = { version: 1, userEntryId: 'u1', inputId: 'runtime:1', ...timing }
    const f = await fixture([header, entry('u1', null),
      receipt('abandoned', 'u1', { ...record, finishedAt: startedAt + 9999, durationMs: 9999 }),
      entry('a1', 'u1', 'assistant'), receipt('receipt', 'a1', record)])
    const bytes = await fs.readFile(f.path)
    const response = await f.reader.page({ ...f.params, before: 1, limit: 1 }, () => {})
    expect(response.page.entries[0]!.message).toMatchObject({ timestamp: startedAt, _pionTurnTiming: timing })
    expect(JSON.stringify(response)).not.toMatch(/runtime:1|pion-turn-timing|abandoned/)
    expect(await fs.readFile(f.path)).toEqual(bytes)
    for (const data of [{ ...record, version: 2 }, { ...record, startedAt: startedAt + 1 },
      { ...record, userEntryId: 'missing' }, { ...record, durationMs: -1 }]) {
      const invalid = await fixture([header, entry('u1', null), receipt('receipt', 'u1', data)])
      const page = await invalid.reader.page({ ...invalid.params, before: 1 }, () => {})
      expect(page.page.entries[0]!.message).not.toHaveProperty('_pionTurnTiming')
    }
    const conflict = await fixture([header, entry('u1', null), receipt('r1', 'u1', record),
      receipt('r2', 'r1', { ...record, outcome: 'failed' })])
    const page = await conflict.reader.page({ ...conflict.params, before: 1 }, () => {})
    expect(page.page.entries[0]!.message).not.toHaveProperty('_pionTurnTiming')
  })

  it.each([
    ['surrogate-pair boundary', `${'a'.repeat(159)}😀tail`, 'a'.repeat(159)],
    ['NUL display replacement', 'before\0after', 'before\uFFFDafter']
  ])('generates a wire-safe index snippet for %s while preserving source text', async (_name, body, snippet) => {
    const f = await fixture([header, entry('u1', null, 'user', body)])
    const before = await fs.readFile(f.path)
    const indexed = await f.reader.index({ target: f.target, sourceRevision: null }, () => {})
    expect(indexed.index.landmarks).toEqual([{
      entryId: 'u1', entryIndex: 0, ordinal: 1, snippet,
      timestamp: '2026-01-01T00:00:01.000Z', messageTimestamp: 1767225601000.5
    }])
    expect(indexed.index.landmarks[0]!.snippet.length).toBeLessThanOrEqual(160)
    const response = await f.reader.page({ ...f.params, sourceRevision: indexed.sourceRevision }, () => {})
    expect(response.target).toEqual(f.target)
    expect(response.sourceRevision).toBe(indexed.sourceRevision)
    expect(response.page.entries[0]).toMatchObject({
      id: 'u1', parentId: null, message: { content: [{ type: 'text', text: body }] }
    })
    expect(await fs.readFile(f.path)).toEqual(before)
  })

  it.each([
    ['duplicate decoded keys', '{"type":"session","version":3,"id":"session-real","cwd":"/workspace","timestamp":"2026-01-01","nested":{"a":1,"\\u0061":2}}'],
    ['partial last line', `${JSON.stringify(header)}\n{"type":`],
    ['old version', JSON.stringify({ ...header, version: 2 })],
    ['wrong header owner', JSON.stringify({ ...header, cwd: '/other' })],
    ['oversized header identity', JSON.stringify({ ...header, id: 's'.repeat(513) })],
    ['NUL header identity', JSON.stringify({ ...header, id: 'session-real\0' })],
    ['oversized entry identity', [header, entry('u'.repeat(513), null)].map(value => JSON.stringify(value)).join('\n')],
    ['NUL entry identity', [header, entry('u\0', null)].map(value => JSON.stringify(value)).join('\n')],
    ['header as parent', [header, entry('u1', header.id)].map(value => JSON.stringify(value)).join('\n')],
    ['missing parent', [header, { ...entry('u1', null), parentId: undefined }].map(value => JSON.stringify(value)).join('\n')],
    ['duplicate entry identity', [header, entry('u1', null), entry('u1', null)].map(value => JSON.stringify(value)).join('\n')],
    ['forward parent/cycle', [header, entry('u1', 'u2'), entry('u2', 'u1')].map(value => JSON.stringify(value)).join('\n')],
    ['orphan parent', [header, entry('u1', 'missing')].map(value => JSON.stringify(value)).join('\n')]
  ])('rejects %s without source repair or SDK intake', async (_name, raw) => {
    const f = await fixture()
    await fs.writeFile(f.path, raw)
    const before = await fs.readFile(f.path)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    expect(memory).not.toHaveBeenCalled()
    expect(await fs.readFile(f.path)).toEqual(before)
  })

  it('preserves physical slots, explicit empty bodies, real stop reasons and optional SDK clocks', async () => {
    const empty = { ...entry('empty', null, 'assistant', []), message: { role: 'assistant', content: [], stopReason: 'stop' } }
    const tool = entry('tool', 'empty', 'toolResult', [{ type: 'text', text: 'private tool output' }])
    const image = entry('image', 'tool', 'user', [{ type: 'image', data: 'private image', source: 'private source' }])
    const text = { ...entry('text', 'image', 'assistant', [{ type: 'text', text: '' }]),
      message: { role: 'assistant', content: [{ type: 'text', text: '' }], stopReason: 'aborted', timestamp: 0 } }
    const unknown = { ...entry('unknown', 'text', 'assistant', 'unfinished'), message: { role: 'assistant', content: 'unfinished' } }
    const f = await fixture([header, empty, tool, image, text, unknown])
    const response = await f.reader.page({ ...f.params, before: 5 }, () => {})
    expect(response.page.entries).toHaveLength(5)
    expect(response.page.entries.map(value => value.id)).toEqual(['empty', 'tool', 'image', 'text', 'unknown'])
    expect(response.page.entries[0]!.message).toEqual({ role: 'assistant', content: [], stopReason: 'stop' })
    for (const [index, source] of [[1, tool], [2, image]] as const) {
      expect(response.page.entries[index]).toEqual({ type: source.type, id: source.id, parentId: source.parentId, timestamp: source.timestamp })
    }
    expect(response.page.entries[3]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: '' }], stopReason: 'aborted', timestamp: 0 })
    expect(response.page.entries[4]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: 'unfinished' }] })
    expect(JSON.stringify(response)).not.toMatch(/private|source"|usage/)
    const indexed = await f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {})
    expect(indexed.index.landmarks[0]).toMatchObject({ entryId: 'image', entryIndex: 2, snippet: '' })
  })

  it.each(['stop', 'length', 'toolUse', 'error', 'aborted', 'pending', 'deferred'])('retains actual assistant stopReason %s', async stopReason => {
    const assistant = entry('a', null, 'assistant', 'answer')
    const f = await fixture([header, { ...assistant, message: { ...assistant.message, stopReason } }])
    const response = await f.reader.page(f.params, () => {})
    expect(response.page.entries[0]!.message?.stopReason).toBe(stopReason)
  })

  it.each(['2026-01-01', null, 8640000000000001])('rejects an invalid SDK numeric clock %s', async timestamp => {
    const user = entry('u', null)
    const f = await fixture([header, { ...user, message: { ...user.message, timestamp } }])
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it('accepts a 512-character real entry identity and strict parent chain', async () => {
    const id = 'u'.repeat(512)
    const f = await fixture([header, entry(id, null), entry('child', id)])
    const response = await f.reader.page(f.params, () => {})
    expect(response.page.entries.map(value => [value.id, value.parentId])).toEqual([[id, null], ['child', id]])
    expect(response.page.leafId).toBe('child')
  })

  it('rejects malformed UTF-8, symlink files, buckets, and direct-path escapes', async () => {
    const f = await fixture()
    await fs.writeFile(f.path, Buffer.from([0xff]))
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await fs.unlink(f.path)
    const other = join(f.root, 'other.jsonl')
    await fs.writeFile(other, JSON.stringify(header))
    await fs.symlink(other, f.path)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await expect(f.reader.page({ ...f.params, target: { ...f.target, sessionPath: other } }, () => {})).rejects.toThrow()
    await fs.unlink(f.path)
    await fs.rmdir(f.bucket)
    const external = join(f.root, 'external')
    await fs.mkdir(external)
    await fs.writeFile(join(external, 'history.jsonl'), JSON.stringify(header))
    await fs.symlink(external, f.bucket)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it('pins the first opened root across requests and permanently retires on replacement', async () => {
    const f = await fixture()
    await f.reader.page(f.params, () => {})
    memory.mockClear()
    const moved = `${f.root}-original`
    roots.push(moved)
    await fs.rename(f.root, moved)
    await fs.mkdir(f.bucket, { recursive: true })
    await fs.writeFile(f.path, [header, entry('replacement', null)].map(value => JSON.stringify(value)).join('\n'))
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await fs.rm(f.root, { recursive: true })
    await fs.rename(moved, f.root)
    // Restoring the original inode does not revive a retired owner.
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    expect(memory).not.toHaveBeenCalled()
    await f.reader.shutdown()
  })

  it.each(['replacement', 'unreadable'] as const)('permanently retires after final-pass ancestor %s even after restoration', async kind => {
    const f = await fixture()
    const ancestor = join(f.root, 'ancestor')
    const root = join(ancestor, 'agent')
    const bucket = sessionDiscoveryDirectory('/workspace', root)
    await fs.mkdir(bucket, { recursive: true })
    const path = join(bucket, 'history.jsonl')
    await fs.writeFile(path, [header, entry('u1', null)].map(line => JSON.stringify(line)).join('\n'))
    const reader = new NativeHistoryReader(root)
    readers.push(reader)
    const params = { ...f.params, target: { ...f.target, sessionPath: path } }
    await reader.page(params, () => {})
    memory.mockClear()
    const moved = `${ancestor}-held`
    let finalPass = false
    const opened = new Set<FileHandle>()
    const closed = new Set<FileHandle>()
    vi.mocked(fs.lstat).mockImplementation(async (...args) => {
      if (kind === 'unreadable' && finalPass && String(args[0]) === ancestor) throw new Error('ancestor unavailable')
      return actualFs.lstat(...args)
    })
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      opened.add(handle)
      return new Proxy(handle, { get(target, property) {
        if (property === 'read' && String(args[0]).endsWith('/history.jsonl')) return async (...readArgs: unknown[]) => {
          const result = await Reflect.apply(target.read, target, readArgs)
          if (!result.bytesRead && !finalPass) {
            finalPass = true
            if (kind === 'replacement') {
              await fs.rename(ancestor, moved)
              await fs.mkdir(ancestor)
            }
          }
          return result
        }
        if (property === 'close') return async () => { await target.close(); closed.add(target) }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    await expect(reader.page(params, () => {})).rejects.toThrow()
    expect(finalPass).toBe(true)
    expect(opened.size).toBeGreaterThan(0)
    expect(closed).toEqual(opened)
    if (kind === 'replacement') {
      await fs.rmdir(ancestor)
      await fs.rename(moved, ancestor)
    }
    vi.mocked(fs.lstat).mockImplementation(actualFs.lstat)
    const openCalls = vi.mocked(fs.open).mock.calls.length
    await expect(reader.page(params, () => {})).rejects.toThrow()
    await expect(reader.index({ target: params.target, sourceRevision: null }, () => {})).rejects.toThrow()
    expect(vi.mocked(fs.open).mock.calls.length).toBe(openCalls)
    expect(memory).not.toHaveBeenCalled()
    await reader.shutdown()
  })

  it('rejects symlinks in root ancestors before SDK intake', async () => {
    const f = await fixture()
    const alias = `${f.root}-alias`
    roots.push(alias)
    await fs.symlink(f.root, alias)
    const root = join(alias, 'nested', 'agent')
    const bucket = sessionDiscoveryDirectory('/workspace', root)
    await fs.mkdir(bucket, { recursive: true })
    const path = join(bucket, 'history.jsonl')
    await fs.writeFile(path, JSON.stringify(header))
    const reader = new NativeHistoryReader(root)
    readers.push(reader)
    await expect(reader.page({ ...f.params, target: { ...f.target, sessionPath: path } }, () => {})).rejects.toThrow()
    expect(memory).not.toHaveBeenCalled()
  })

  it.each(['source bytes', 'line bytes', 'line nodes', 'total nodes', 'depth', 'entries'] as const)(
    'rejects the %s intake budget without repair, truncation or SDK intake', async kind => {
      const f = await fixture()
      if (kind === 'source bytes') await fs.truncate(f.path, NATIVE_HISTORY_LIMITS.sourceBytes + 1)
      else {
        let raw: string
        const custom = (id: string, data?: unknown) => ({ type: 'custom', id, parentId: null, timestamp: header.timestamp,
          ...(data === undefined ? {} : { data }) })
        if (kind === 'line bytes') raw = JSON.stringify(custom('c', 'x'.repeat(NATIVE_HISTORY_LIMITS.lineBytes)))
        else if (kind === 'line nodes') raw = JSON.stringify(custom('c', Array(NATIVE_HISTORY_LIMITS.lineNodes).fill(null)))
        else if (kind === 'depth') raw = `${JSON.stringify(header)}\n${JSON.stringify(custom('c')).slice(0, -1)},"data":${'['.repeat(NATIVE_HISTORY_LIMITS.depth + 1)}0${']'.repeat(NATIVE_HISTORY_LIMITS.depth + 1)}}`
        else if (kind === 'entries') raw = [JSON.stringify(header), ...Array.from({ length: NATIVE_HISTORY_LIMITS.entries + 1 }, (_, i) => JSON.stringify(custom(`c${i}`)))].join('\n')
        else raw = [JSON.stringify(header), ...Array.from({ length: 20 }, (_, i) => JSON.stringify(custom(`c${i}`, Array(60_000).fill(null))))].join('\n')
        if (kind === 'line bytes' || kind === 'line nodes') raw = `${JSON.stringify(header)}\n${raw}`
        await fs.writeFile(f.path, raw)
      }
      const before = await fs.stat(f.path, { bigint: true })
      await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
      expect(memory).not.toHaveBeenCalled()
      const after = await fs.stat(f.path, { bigint: true })
      expect([after.ino, after.size, after.mtimeNs]).toEqual([before.ino, before.size, before.mtimeNs])
    }
  )

  it('holds ancestor descriptor closes after owner retirement', async () => {
    const f = await fixture()
    const entered = deferred()
    const release = deferred()
    let current = true
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (String(args[0]) !== '/') return handle
      return new Proxy(handle, { get(target, property) {
        if (property === 'stat') return async (...statArgs: unknown[]) => {
          const result = await Reflect.apply(target.stat, target, statArgs)
          current = false
          return result
        }
        if (property === 'close') return async () => { entered.resolve(); await release.promise; await target.close() }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    const request = expect(f.reader.page(f.params, () => { if (!current) throw new Error('retired owner') })).rejects.toThrow()
    await entered.promise
    let settled = false
    const shutdown = f.reader.shutdown().then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    release.resolve()
    await request
    await shutdown
    expect(memory).not.toHaveBeenCalled()
  })

  it('rejects a path/FD stamp change and holds actual close work after retirement', async () => {
    const f = await fixture()
    const entered = deferred()
    const release = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (!String(args[0]).endsWith('/history.jsonl')) return handle
      return new Proxy(handle, { get(target, property) {
        if (property === 'read') return async (...readArgs: unknown[]) => {
          const result = await Reflect.apply(target.read, target, readArgs)
          await fs.appendFile(f.path, '\n')
          return result
        }
        if (property === 'close') return async () => { entered.resolve(); await release.promise; await target.close() }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    const request = f.reader.page(f.params, () => {})
    const rejection = expect(request).rejects.toThrow()
    await entered.promise
    let settled = false
    const shutdown = f.reader.shutdown().then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    release.resolve()
    await rejection
    await shutdown
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it.each(['source', 'ancestor'])('quarantines unknown %s close, retaining the descriptor and rejecting clean shutdown', async kind => {
    const f = await fixture()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (kind === 'ancestor' ? String(args[0]) !== '/' : !String(args[0]).endsWith('/history.jsonl')) return handle
      leakedForCleanup.push(handle)
      return new Proxy(handle, { get(target, property) {
        if (property === 'close') return async () => { throw new Error('unknown close') }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    await expect(f.reader.page(f.params, () => {})).rejects.toMatchObject({ closeUnknown: true })
    const openCalls = vi.mocked(fs.open).mock.calls.length
    const statCalls = vi.mocked(fs.lstat).mock.calls.length
    // Even a fresh caller selection and restored close implementation cannot
    // revive this connection's quarantined reader or admit new filesystem I/O.
    vi.mocked(fs.open).mockImplementation(actualFs.open)
    await expect(f.reader.page(f.params, () => {})).rejects.toMatchObject({ closeUnknown: true })
    await expect(f.reader.index({ target: f.target, sourceRevision: null }, () => {})).rejects.toMatchObject({ closeUnknown: true })
    await expect(f.reader.taskDisplay(f.target, () => {})).rejects.toMatchObject({ closeUnknown: true })
    expect(vi.mocked(fs.open).mock.calls.length).toBe(openCalls)
    expect(vi.mocked(fs.lstat).mock.calls.length).toBe(statCalls)
    expect(leakedForCleanup.every(handle => handle.fd >= 0)).toBe(true)
    await expect(f.reader.shutdown()).rejects.toMatchObject({ closeUnknown: true })
    expect(memory).not.toHaveBeenCalled()
  })

  it('refuses over-budget text without truncating or changing the source', async () => {
    const body = 'x'.repeat(NATIVE_HISTORY_RESPONSE_BYTES)
    const f = await fixture([header, entry('u1', null, 'user', body)])
    const before = await fs.readFile(f.path)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    expect(await fs.readFile(f.path)).toEqual(before)
    expect(memory.mock.calls[0]![2][1].message.content).toBe(body)
    // A response budget failure occurs after verified source close; it leaves
    // the reader available for a smaller physical page, without trimming text.
    const empty = await f.reader.page({ ...f.params, before: 0 }, () => {})
    expect(empty.page).toMatchObject({ entries: [], start: 0, end: 0, total: 1 })
  })

  it('fences stale selections before I/O and keeps the connection reader available for a current caller', async () => {
    const f = await fixture()
    await f.reader.page(f.params, () => {})
    const openCalls = vi.mocked(fs.open).mock.calls.length
    const statCalls = vi.mocked(fs.lstat).mock.calls.length
    memory.mockClear()
    let current = true
    const assertCurrent = () => { if (!current) throw new Error('retired selection') }
    const pending = f.reader.page(f.params, assertCurrent)
    current = false
    await expect(pending).rejects.toThrow()
    await expect(f.reader.page(f.params, assertCurrent)).rejects.toThrow()
    expect(vi.mocked(fs.open).mock.calls.length).toBe(openCalls)
    expect(vi.mocked(fs.lstat).mock.calls.length).toBe(statCalls)
    expect(memory).not.toHaveBeenCalled()
    current = true
    const response = await f.reader.page(f.params, assertCurrent)
    expect(response.page.entries.map(value => value.id)).toEqual(['u1'])
  })
})
