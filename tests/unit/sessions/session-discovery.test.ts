import * as fs from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SessionDiscovery, sessionDiscoveryDirectory } from '../../../src/main/agent/session-discovery'
import { SessionListCache } from '../../../src/main/agent/session-list-cache'

vi.mock('node:fs/promises', async original => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual, open: vi.fn(actual.open), stat: vi.fn(actual.stat), readdir: vi.fn(actual.readdir) }
})
const actual = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
const roots: string[] = []
const timestamp = '2026-01-01T00:00:00.000Z', at = Date.parse(timestamp)
const header = (cwd: string, id = 'actual-header-id') => ({ type: 'session', version: 3, id, cwd, timestamp })
const message = (role: string, content: unknown, time: unknown = at + 1000) => ({
  type: 'message', timestamp, message: { role, content, timestamp: time }
})
const jsonl = (entries: unknown[]) => entries.map(entry => JSON.stringify(entry)).join('\n') + '\n'
async function fixture() {
  const root = await actual.mkdtemp(join(tmpdir(), 'pion-discovery-'))
  roots.push(root)
  const owner = join(root, 'project'), directory = sessionDiscoveryDirectory(owner, root)
  await actual.mkdir(directory, { recursive: true })
  return { root, owner, directory, path: join(directory, 'z-session.jsonl'), discovery: new SessionDiscovery(() => root) }
}
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(accept => { resolve = accept })
  return { promise, resolve }
}
beforeEach(() => {
  vi.mocked(fs.open).mockReset().mockImplementation(actual.open)
  vi.mocked(fs.stat).mockReset().mockImplementation(actual.stat)
  vi.mocked(fs.readdir).mockReset().mockImplementation(actual.readdir)
})
afterEach(async () => {
  vi.restoreAllMocks()
  await Promise.all(roots.splice(0).map(root => actual.rm(root, { recursive: true, force: true })))
})

describe('cold progressive session discovery', () => {
  it('collects all five SDK token sources in the one 244 MiB metadata traversal and warm reads reopen nothing', async () => {
    const { owner, path, discovery } = await fixture()
    const usage = (totalTokens: number) => ({ input: totalTokens, output: 0, cacheRead: 0, cacheWrite: 0,
      totalTokens, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } })
    const answer = { type: 'message', id: 'answer', message: { role: 'assistant', provider: 'provider',
      api: 'api', responseId: 'native-response', usage: usage(10), content: [], timestamp: at + 2000 } }
    const handle = await actual.open(path, 'w')
    try {
      await handle.writeFile(jsonl([header(owner), { type: 'session_info', name: 'real title' },
        message('user', 'visible🙂', at + 1000), answer, answer, { ...answer, id: 'same-response' },
        { type: 'usage', id: 'warm', usage: usage(20) }]))
      await handle.writeFile('{"type":"message","id":"tool","message":{"role":"toolResult","toolCallId":"native-tool","content":[{"type":"text","text":"')
      const chunk = Buffer.alloc(1024 * 1024, 120)
      for (let index = 0; index < 244; index++) await handle.writeFile(chunk)
      await handle.writeFile(`"}],"usage":${JSON.stringify(usage(30))}}}\n`)
      await handle.writeFile(jsonl([
        { type: 'compaction', id: 'compact', usage: usage(40) },
        { type: 'branch_summary', id: 'branch', usage: usage(50) }
      ]))
    } finally { await handle.close() }
    const cache = new SessionListCache(cwd => discovery.list(cwd), Date.now, 0, 64)
    const first = await cache.list(owner)
    await cache.drain()
    expect(first[0]).toMatchObject({ name: 'real title', preview: 'visible🙂', messageCount: 5,
      mtime: at + 2000, totalTokens: 150 })
    expect(fs.open).toHaveBeenCalledExactlyOnceWith(path, 'r')
    vi.mocked(fs.open).mockClear(); vi.mocked(fs.stat).mockClear()
    expect(await cache.list(owner)).toEqual(first)
    await cache.drain()
    expect(fs.stat).toHaveBeenCalledTimes(1)
    expect(fs.open).not.toHaveBeenCalled()
  }, 20_000)

  it('finishes metadata and five token sources after a giant first-user preview', async () => {
    const { owner, path, discovery } = await fixture()
    const first = '🙂'.repeat(119) + '\\"\n' + 'x'.repeat(2 * 1024 * 1024)
    await actual.writeFile(path, jsonl([header(owner), message('user', [
      { type: 'text', text: first }, { type: 'text', text: 'later'.repeat(512 * 1024) }
    ]), { type: 'message', id: 'a', message: { role: 'assistant', content: [], timestamp: at + 9000,
      provider: 'p', api: 'a', responseId: 'r', usage: { totalTokens: 1 } } },
    { type: 'message', id: 't', message: { role: 'toolResult', toolCallId: 't', usage: { totalTokens: 2 } } },
    { type: 'usage', id: 'u', usage: { totalTokens: 3 } },
    { type: 'compaction', id: 'c', usage: { totalTokens: 4 } },
    { type: 'branch_summary', id: 'b', usage: { totalTokens: 5 } },
    { type: 'session_info', name: 'latest after user text' }]))
    const close = vi.fn()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actual.open(...args)
      const original = handle.close.bind(handle)
      handle.close = async () => { await original(); close() }
      return handle
    })
    expect((await discovery.list(owner))[0]).toMatchObject({
      preview: [...first].slice(0, 120).join(''), name: 'latest after user text',
      messageCount: 3, mtime: at + 9000, totalTokens: 15
    })
    await discovery.drain()
    expect(close).toHaveBeenCalledTimes(1)
  })

  it('returns known zero and unknown totals with metadata in the same real discovery', async () => {
    const { owner, directory, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner, 'zero'), message('user', 'zero usage')]))
    await actual.writeFile(join(directory, 'unknown.jsonl'), jsonl([header(owner, 'unknown'),
      message('user', 'unknown usage'), { type: 'message', id: 'answer', message: {
        role: 'assistant', content: [], usage: { totalTokens: 'unknown' }
      } }]))
    const cache = new SessionListCache(cwd => discovery.list(cwd))
    const rows = await cache.list(owner)
    expect(rows.find(row => row.id === 'zero')).toMatchObject({ preview: 'zero usage', totalTokens: 0 })
    expect(rows.find(row => row.id === 'unknown')).toMatchObject({ preview: 'unknown usage', messageCount: 2 })
    expect(rows.find(row => row.id === 'unknown')?.totalTokens).toBeUndefined()
    await cache.drain()
    expect(fs.open).toHaveBeenCalledTimes(2)
    expect(await cache.list(owner)).toEqual(rows)
    expect(fs.open).toHaveBeenCalledTimes(2)
  })

  it('keeps complete basic metadata when one optional token scalar is unavailable', async () => {
    const { owner, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner), { type: 'session_info', name: 'kept' },
      message('user', 'visible', at + 1000),
      { type: 'message', id: 'answer', message: { role: 'assistant', content: [], timestamp: at + 2000,
        usage: { totalTokens: 'unknown' } } }]))
    expect((await discovery.list(owner))[0]).toMatchObject({ name: 'kept', preview: 'visible',
      messageCount: 2, mtime: at + 2000 })
    expect((await discovery.list(owner))[0].totalTokens).toBeUndefined()
    const streamed = []
    for await (const row of discovery.stream(owner)) streamed.push(row)
    expect(streamed).toHaveLength(1)
    expect(streamed[0].totalTokens).toBeUndefined()
  })

  it('enumerates once, treats ENOENT as empty, and leaves storage untouched', async () => {
    const { owner, directory, discovery } = await fixture()
    expect(await discovery.list(owner)).toEqual([])
    expect(fs.readdir).toHaveBeenCalledTimes(1)
    await actual.rmdir(directory)
    expect(await discovery.list(owner)).toEqual([])
    expect(fs.readdir).toHaveBeenCalledTimes(2)
    await expect(actual.stat(directory)).rejects.toMatchObject({ code: 'ENOENT' })
    expect(fs.open).not.toHaveBeenCalled()
  })

  it('keeps displayed rows on ordinary directory/file errors and advances healthy files', async () => {
    const { owner, directory, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner)]))
    const previous = await discovery.list(owner)
    vi.mocked(fs.readdir).mockRejectedValueOnce(new Error('unavailable'))
    await expect(discovery.list(owner)).rejects.toThrow('Session discovery unavailable')
    expect(previous[0].id).toBe('actual-header-id')
    await actual.appendFile(path, '{broken\n')
    await actual.writeFile(join(directory, 'a-healthy.jsonl'), jsonl([header(owner, 'healthy'), message('user', 'healthy')]))
    expect((await discovery.list(owner)).map(row => [row.id, row.messageCount])).toEqual([['healthy', 1], ['actual-header-id', 0]])
    await actual.writeFile(path, jsonl([header(owner, 'replacement'), message('user', 'recovered', at + 9000)]))
    expect((await discovery.list(owner))[0]).toMatchObject({ id: 'replacement', preview: 'recovered', messageCount: 1 })
    await actual.unlink(path)
    expect((await discovery.list(owner)).map(row => row.id)).toEqual(['healthy'])
  })

  it.each(['malformed', 'read error'] as const)('reports a partial %s scan after healthy and cached rows, then refreshes normally', async failure => {
    const { owner, directory, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner, 'cached'), message('user', 'original')]))
    const previous = (await discovery.list(owner))[0]
    await actual.appendFile(path, failure === 'malformed' ? '{broken\n' : jsonl([message('user', 'changed')]))
    if (failure === 'read error') vi.mocked(fs.open).mockRejectedValueOnce(new Error('ordinary read error'))
    const healthy = join(directory, 'a-healthy.jsonl')
    await actual.writeFile(healthy, jsonl([header(owner, 'healthy'), message('user', 'healthy')]))
    // A newly discovered bad file has no cached row to replay.
    await actual.writeFile(join(directory, 'b-broken.jsonl'), '{broken\n')
    const stream = discovery.stream(owner)[Symbol.asyncIterator]()
    expect((await stream.next()).value).toEqual(previous)
    const listed = discovery.list(owner)
    expect((await stream.next()).value).toMatchObject({ id: 'healthy', preview: 'healthy' })
    await expect(stream.next()).rejects.toThrow('Session discovery unavailable')
    expect((await listed).map(row => row.id)).toEqual(['cached', 'healthy'])
    await discovery.drain()

    await actual.writeFile(path, jsonl([header(owner, 'cached'), message('user', 'repaired', at + 9000)]))
    await actual.unlink(join(directory, 'b-broken.jsonl'))
    await actual.appendFile(healthy, jsonl([{ type: 'session_info', name: 'updated healthy' }]))
    const refreshed = []
    for await (const row of discovery.stream(owner)) refreshed.push(row)
    expect(refreshed).toMatchObject([
      { id: 'cached', preview: 'repaired', mtime: at + 9000 },
      { id: 'healthy', name: 'updated healthy' }
    ])
    await actual.unlink(path)
    expect((await discovery.list(owner)).map(row => row.id)).toEqual(['healthy'])
  })

  it('reports an unreadable first scan, then permits an explicit retry', async () => {
    const { owner, path, discovery } = await fixture()
    vi.mocked(fs.readdir).mockRejectedValueOnce(new Error('unavailable'))
    await expect(discovery.list(owner)).rejects.toThrow('Session discovery unavailable')
    await actual.writeFile(path, '{broken\n')
    await expect(discovery.list(owner)).rejects.toThrow('Session discovery unavailable')
    await actual.writeFile(path, jsonl([header(owner)]))
    vi.mocked(fs.open).mockRejectedValueOnce(new Error('unavailable'))
    await expect(discovery.list(owner)).rejects.toThrow('Session discovery unavailable')
    expect((await discovery.list(owner))[0].id).toBe('actual-header-id')
  })

  it('matches SDK count, name/clear, first Unicode user preview, activity clocks and stable ties', async () => {
    const { owner, path, directory, discovery } = await fixture()
    await actual.writeFile(path, jsonl([
      header(owner), { type: 'session_info', name: ' old name ' },
      message('system', 'system', at + 999_999), message('user', [{ type: 'image', data: 'ignored' }]),
      message('user', ''), message('user', [{ type: 'text', text: 'first' }, { type: 'text', text: '🙂'.repeat(130) }], at + 5000),
      message('assistant', [{ type: 'text', text: 'PRIVATE ASSISTANT CONTENT' }], at + 4000),
      message('toolResult', [], at + 999_999), { type: 'custom_message', content: 'ignored' },
      message('user', 'older branch', at + 2000), { type: 'session_info', name: '   ' }
    ]))
    const row = (await discovery.list(owner))[0]
    expect(row).toEqual({ projectCwd: resolve(owner), path, id: 'actual-header-id', name: undefined,
      timestamp, mtime: at + 5000, preview: 'first ' + '🙂'.repeat(114), messageCount: 7 })
    expect(JSON.stringify(row)).not.toContain('PRIVATE')
    expect(row).not.toHaveProperty('allMessagesText')
    await actual.writeFile(path, jsonl([header(owner), { type: 'session_info', name: ' latest name ' }]))
    expect((await discovery.list(owner))[0]).toMatchObject({ name: 'latest name', preview: '(no messages)', messageCount: 0, mtime: at })
    for (const name of ['a', 'y']) await actual.writeFile(join(directory, name + '.jsonl'), jsonl([
      { ...header(owner, name), version: undefined },
      { type: 'message', timestamp, message: { role: 'user', content: [{ type: 'text', text: '' }, { type: 'text', text: '' }] } }
    ]))
    const rows = await discovery.list(owner)
    expect(rows.map(row => row.id)).toEqual(['actual-header-id', 'y', 'a'])
    expect(rows[1]).toMatchObject({ preview: ' ', mtime: at, messageCount: 1 })
  })

  it('keeps private widget/redacted blocks out of previews and ignores unrelated schemas', async () => {
    const { owner, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([
      { ...header(owner), version: 42 },
      { type: 'message', message: { content: 'private message', role: 'user', widgetKey: 'private', timestamp: at + 1000 } },
      message('user', [{ text: 'private', type: 'text', redacted: true }, { type: 'text', widgetLines: [], text: 'private' }]),
      { type: 'message', message: { content: [{ data: 'image', type: 'image' }, { text: 'visible\\\"🙂', type: 'text' }], role: 'user' }, timestamp },
      { type: 'session_info', name: ' latest name ' }, { type: 'custom', arbitrary: { unrelated: true } }
    ]))
    expect((await discovery.list(owner))[0]).toMatchObject({ preview: 'visible\\\"🙂', name: 'latest name', messageCount: 3 })
  })

  it('uses exact header cwd/id across bucket collisions and preserves lexical aliases', async () => {
    const { root, discovery } = await fixture()
    const first = join(root, 'a-b'), second = join(root, 'a', 'b')
    const directory = sessionDiscoveryDirectory(first, root)
    expect(directory).toBe(sessionDiscoveryDirectory(second, root))
    await actual.mkdir(directory)
    await actual.writeFile(join(directory, 'a.jsonl'), jsonl([header(first, 'first')]))
    await actual.writeFile(join(directory, 'b.jsonl'), jsonl([header(second + '/nested/..', 'second')]))
    expect((await discovery.list(first)).map(row => [row.projectCwd, row.id])).toEqual([[first, 'first']])
    expect((await discovery.list(second)).map(row => [row.projectCwd, row.id])).toEqual([[second, 'second']])
  })

  it('uses one stat hint on cache hits and ordinary read-only open on changed files', async () => {
    const { owner, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner)]))
    const rows = await discovery.list(owner)
    rows[0].preview = 'caller mutation'
    expect(fs.open).toHaveBeenCalledWith(path, 'r')
    vi.mocked(fs.open).mockClear(); vi.mocked(fs.stat).mockClear()
    expect((await discovery.list(owner))[0].preview).toBe('(no messages)')
    expect(fs.open).not.toHaveBeenCalled()
    expect(fs.stat).toHaveBeenCalledTimes(1)
    await actual.appendFile(path, jsonl([message('user', 'new')]))
    expect((await discovery.list(owner))[0]).toMatchObject({ preview: 'new', messageCount: 1 })
    expect(fs.open).toHaveBeenCalledOnce()
  })

  it('accepts readable symlinks and final JSON without LF, with no parent-session reads or writes', async () => {
    const { root, owner, path, discovery } = await fixture()
    const target = join(root, 'target.jsonl')
    const content = jsonl([{ ...header(owner), parentSession: '/unused-parent' }]) + JSON.stringify(message('user', 'last line'))
    await actual.writeFile(target, content)
    await actual.symlink(target, path)
    expect((await discovery.list(owner))[0]).toMatchObject({ preview: 'last line', messageCount: 1 })
    expect(vi.mocked(fs.open).mock.calls.map(([opened]) => opened)).toEqual([path])
    expect(await actual.readFile(target, 'utf8')).toBe(content)
  })

  it('publishes ready files before a slow later file and replays them to late subscribers', async () => {
    const { root, owner, directory, path } = await fixture()
    await actual.writeFile(path, jsonl([header(owner, 'ready')]))
    const later = join(directory, 'a-slow.jsonl')
    await actual.writeFile(later, jsonl([header(owner, 'slow'), message('user', 'latest', at + 9000)]))
    const entered = deferred(), release = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      if (args[0] === later) { entered.resolve(); await release.promise }
      return actual.open(...args)
    })
    const discovery = new SessionDiscovery(() => root)
    const first = discovery.stream(owner)[Symbol.asyncIterator]()
    expect((await first.next()).value).toMatchObject({ id: 'ready' })
    await entered.promise
    const retired = discovery.stream(owner)[Symbol.asyncIterator]()
    expect((await retired.next()).value).toMatchObject({ id: 'ready' })
    await retired.return?.()
    let drained = false
    const draining = discovery.drain().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    const late = discovery.stream(owner)[Symbol.asyncIterator]()
    expect((await late.next()).value).toMatchObject({ id: 'ready' })
    const final = discovery.list(owner)
    release.resolve()
    expect((await first.next()).value).toMatchObject({ id: 'slow' })
    expect((await late.next()).value).toMatchObject({ id: 'slow' })
    expect((await first.next()).done).toBe(true)
    expect((await late.next()).done).toBe(true)
    expect((await final).map(row => row.id)).toEqual(['slow', 'ready'])
    await draining
    expect(drained).toBe(true)
    expect(fs.open).toHaveBeenCalledTimes(2)
    const hits = []
    for await (const row of discovery.stream(owner)) hits.push(row.id)
    expect(hits).toEqual(['ready', 'slow'])
    expect(fs.open).toHaveBeenCalledTimes(2)
  })

  it('keeps actual scans/close alive across retired consumers and permits other buckets at capacity', async () => {
    const { root, owner, path } = await fixture()
    await actual.writeFile(path, jsonl([header(owner)]))
    const entered = deferred(), release = deferred()
    const handle = await actual.open(path, 'r'), close = handle.close.bind(handle)
    vi.spyOn(handle, 'close').mockImplementation(async () => { entered.resolve(); await release.promise; await close() })
    vi.mocked(fs.open).mockResolvedValueOnce(handle)
    const discovery = new SessionDiscovery(() => root, undefined, 1)
    const controller = new AbortController()
    const first = discovery.list(owner, { signal: controller.signal })
    const rejected = expect(first).rejects.toThrow()
    const shared = discovery.list(owner + '/.')
    await entered.promise
    controller.abort()
    expect(await discovery.list(owner + '-other')).toEqual([])
    expect(fs.open).toHaveBeenCalledOnce()
    release.resolve()
    await rejected
    expect((await shared)[0].id).toBe('actual-header-id')
  })

  it('retains cached facts after ordinary close failure and explicitly retries the file', async () => {
    const { owner, path, discovery } = await fixture()
    await actual.writeFile(path, jsonl([header(owner)]))
    const previous = await discovery.list(owner)
    await actual.appendFile(path, jsonl([message('user', 'new')]))
    const handle = await actual.open(path, 'r'), close = handle.close.bind(handle)
    vi.spyOn(handle, 'close').mockImplementation(async () => { await close(); throw new Error('close failed') })
    vi.mocked(fs.open).mockResolvedValueOnce(handle)
    expect(await discovery.list(owner)).toEqual(previous)
    expect((await discovery.list(owner))[0]).toMatchObject({ preview: 'new', messageCount: 1 })
  })

  it('accepts healthy rows despite concurrent directory additions and never enumerates twice', async () => {
    const { root, owner, directory, path } = await fixture()
    await actual.writeFile(path, jsonl([header(owner)]))
    let changed = false
    const discovery = new SessionDiscovery(() => root, async () => {
      if (!changed) { changed = true; await actual.writeFile(join(directory, 'new.jsonl'), jsonl([header(owner, 'added')])) }
    })
    expect((await discovery.list(owner)).map(row => row.id)).toEqual(['actual-header-id'])
    expect(fs.readdir).toHaveBeenCalledTimes(1)
    expect((await discovery.list(owner)).map(row => row.id)).toEqual(['actual-header-id', 'added'])
  })

  it.skipIf(process.env.PION_DISCOVERY_BENCH !== '1')('benchmarks a synthetic 244 MiB tool/image session without decoding discarded payloads', async () => {
    const { owner, path, discovery } = await fixture()
    const handle = await actual.open(path, 'w')
    const megabyte = Buffer.alloc(1024 * 1024, 120)
    try {
      await handle.write(jsonl([header(owner)]))
      await handle.write('{"type":"message","message":{"role":"toolResult","content":[{"type":"text","text":"')
      for (let index = 0; index < 122; index++) await handle.write(megabyte)
      await handle.write('"}]}}\n{"type":"message","message":{"role":"user","content":[{"type":"image","data":"')
      for (let index = 0; index < 122; index++) await handle.write(megabyte)
      await handle.write('"}]}}\n' + jsonl([message('user', 'first'), { type: 'session_info', name: 'latest after giant lines' }, message('assistant', 'end', at + 9000)]))
    } finally { await handle.close() }
    let largestDecodedValue = 0
    const parse = JSON.parse
    const parsing = vi.spyOn(JSON, 'parse').mockImplementation((value, reviver) => {
      largestDecodedValue = Math.max(largestDecodedValue, value.length)
      return parse(value, reviver)
    })
    const start = performance.now()
    const row = (await discovery.list(owner))[0]
    const coldMs = performance.now() - start, warmStart = performance.now()
    expect((await discovery.list(owner))[0]).toEqual(row)
    const warmMs = performance.now() - warmStart
    parsing.mockRestore()
    console.log(JSON.stringify({ bytes: (await actual.stat(path)).size, coldMs, warmMs, largestDecodedValue }))
    expect(largestDecodedValue).toBeLessThan(1000)
    expect(row).toMatchObject({ id: 'actual-header-id', messageCount: 4, preview: 'first', mtime: at + 9000, name: 'latest after giant lines' })
  }, 30_000)
})
