import { appendFile, lstat, mkdir, mkdtemp, open as openFile, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { openAgentService } from '../../../../src/host/agent-service'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { createNativeProjectCatalog, type CatalogPublication } from '../../../../src/host/native/conversation/project-catalog'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import * as gitProcess from '../../../../src/main/git/process'
import { AGENT_HELLO, parseAgentRequest, type AgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { type NativeProjectCatalogItem, type NativeProjectCatalogPage } from '../../../../src/shared/desktop-protocol/native-workspace'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

vi.mock('node:fs/promises', async original => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual, open: vi.fn(actual.open), lstat: vi.fn(actual.lstat) }
})

const request = (generation: number, offset: number, id = 1) => ({
  kind: 'request' as const, method: 'project.catalog' as const, id, params: { generation, offset }
})
const pageParams = (generation: number, offset: number) => ({ generation, offset })
const record = (cwd: string, name = '项目') => ({ cwd, name, addedAt: 1, lastUsedAt: 2 })
const timestamp = '2025-01-01T00:00:00.000Z'
const open = () => {}

it('parses project.catalog cursors with safe integer values', () => {
  expect(parseAgentRequest(JSON.stringify(request(Number.MAX_SAFE_INTEGER, 0)))).toEqual(request(Number.MAX_SAFE_INTEGER, 0))
  for (const params of ['null', '{}', '{"generation":1}', '{"generation":0,"offset":0}',
    '{"generation":1,"offset":9007199254740992}']) {
    expect(() => parseAgentRequest(`{"kind":"request","id":1,"method":"project.catalog","params":${params}}`)).toThrow()
  }
})

it('accepts the exact catalog select extension and preserves ordinary select', () => {
  const target = { cwd: '/b', sessionPath: '/file.jsonl', sessionId: 'file', selectionRevision: 1 }
  const select = (params: unknown) => parseAgentRequest(JSON.stringify({ kind: 'request', method: 'conversation.select', id: 1, params }))
  const catalogSource = { cwd: '/a', selectionRevision: 0, target: null, generation: 1 }
  expect(select({ target }).params).toEqual({ target })
  expect(select({ target, viewEpoch: 1, catalogSource }).params).toEqual({ target, viewEpoch: 1, catalogSource })
  expect(() => select({ target, catalogSource })).toThrow()
  for (const generation of [undefined, null, 0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
    expect(() => select({ target, viewEpoch: 1, catalogSource: { ...catalogSource, generation } })).toThrow()
  }
})

it('pages exact identities in grouped order, isolating cursors and settled source failures', async () => {
  const main = resolve('/project'), linked = resolve('/external topic'), empty = resolve('/empty'), fallback = resolve('/fallback')
  const sessions = Array.from({ length: 1700 }, (_, index) => ({
    projectCwd: linked, path: join(linked, '宽'.repeat(175), `session-${index}.jsonl`), id: `s-${index}`,
    name: '标题🙂'.repeat(500), preview: 'BODY', mtime: index, timestamp, messageCount: 12, totalTokens: 23
  }))
  const listProjects = vi.fn(async () => [record(main), record(fallback), record(empty)])
  const readWorktrees = vi.fn(async (cwd: string) => {
    if (cwd === fallback) throw new Error('PRIVATE GIT ERROR')
    if (cwd !== main) return null
    return { cwd, projectCwd: cwd, selectionRevision: 1, worktrees: [
      { cwd, projectCwd: cwd, isMain: true, isCurrent: true, gitBranch: 'trunk' },
      { cwd: linked, projectCwd: cwd, isMain: false, isCurrent: false, gitBranch: 'topic' }
    ] }
  })
  let inputRows = sessions
  const listSessions = vi.fn(async (cwd: string) => {
    if (cwd === main) throw new Error('PRIVATE DISCOVERY ERROR')
    if (cwd === fallback) return [{ ...sessions[0], projectCwd: cwd, path: join(cwd, 'mine.jsonl'), name: undefined, preview: '(no messages)' }]
    return cwd === linked ? inputRows : []
  })
  const sources = { listProjects, readWorktrees, listSessions }
  const catalog = createNativeProjectCatalog(sources), other = createNativeProjectCatalog(sources)
  try {
    const heads = await catalog.request(pageParams(1, 0), open)
    expect(heads.items).toEqual([main, fallback, empty].map(cwd => ({ kind: 'project', cwd, name: '项目' })))
    expect(heads.nextOffset).toBe(3)
    expect(readWorktrees).not.toHaveBeenCalled()
    expect(listSessions).not.toHaveBeenCalled()
    await expect(other.request(pageParams(1, 3), open)).rejects.toThrow()
    await expect(catalog.request(pageParams(9, 2), open)).rejects.toThrow()
    await expect(catalog.request(pageParams(1, 0), open)).rejects.toThrow()
    const items: NativeProjectCatalogItem[] = [...heads.items]
    let offset = heads.nextOffset
    while (offset !== null) {
      const page = await catalog.request(pageParams(1, offset), open)
      const wire = { kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: page }
      expect(nativeDisplayPayload(wire)).toEqual(wire)
      expect(Buffer.byteLength(JSON.stringify(wire))).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      expect(page.items.length).toBeGreaterThan(0)
      expect(page).toMatchObject({ generation: 1, offset })
      if (page.nextOffset !== null) expect(page.nextOffset).toBe(offset + page.items.length)
      items.push(...page.items)
      offset = page.nextOffset
      if (listSessions.mock.calls.some(([cwd]) => cwd === linked)) inputRows = []
    }
    expect(items.filter(item => item.cwd === main).slice(1)).toEqual([
      { kind: 'worktree', projectCwd: main, cwd: main, name: 'trunk', gitBranch: 'trunk' }, { kind: 'unavailable', cwd: main }
    ])
    expect(items.find(item => item.kind === 'worktree' && item.cwd === linked)).toEqual(
      { kind: 'worktree', projectCwd: main, cwd: linked, name: 'topic', gitBranch: 'topic' }
    )
    expect(items.filter(item => item.kind === 'session' && item.cwd === linked)).toEqual(sessions.map(({ path, id, mtime }) => ({
      kind: 'session', path, id, mtime, cwd: linked, label: '标题🙂'.repeat(500), totalTokens: 23
    })))
    expect(items.filter(item => item.cwd === fallback).slice(1)).toEqual([
      { kind: 'topologyUnavailable', cwd: fallback }, { kind: 'worktree', projectCwd: fallback, cwd: fallback, name: '项目' },
      { kind: 'session', cwd: fallback, path: join(fallback, 'mine.jsonl'), id: 's-0', mtime: 0, totalTokens: 23, label: '未命名' }
    ])
    expect(items.filter(item => item.cwd === empty).slice(1)).toEqual([
      { kind: 'worktree', projectCwd: empty, cwd: empty, name: '项目' }
    ])
    expect(listProjects).toHaveBeenCalledTimes(1)
    expect(listSessions.mock.calls).toEqual(expect.arrayContaining([[main], [linked], [fallback], [empty]]))
    expect(listSessions).toHaveBeenCalledTimes(4)
    await expect(catalog.request(pageParams(1, 3), open)).rejects.toThrow()
    expect((await catalog.request(pageParams(2, 0), open)).items).toEqual(heads.items)
    await expect(catalog.request(pageParams(1, 3), open)).rejects.toThrow()
  } finally { catalog.retire(); other.retire() }
})

it('observes actual reads through retirement and releases returned source failures', async () => {
  let finish!: (rows: ReturnType<typeof record>[]) => void
  const read = new Promise<ReturnType<typeof record>[]>(resolve => { finish = resolve })
  const listProjects = vi.fn(() => read)
  const readWorktrees = vi.fn(async () => null), listSessions = vi.fn(async () => [])
  const source = createNativeProjectCatalog({ listProjects, readWorktrees, listSessions })
  const pending = source.request(pageParams(3, 0), open)
  void pending.catch(() => {})
  await expect(source.request(pageParams(4, 0), open)).rejects.toThrow('pending')
  source.retire()
  expect(() => source.assertClosed()).toThrow('pending')
  finish([record(resolve('/old'))])
  await expect(pending).rejects.toThrow()
  expect(() => source.assertClosed()).not.toThrow()
  expect(listProjects).toHaveBeenCalledTimes(1)
  expect(readWorktrees).not.toHaveBeenCalled()
  expect(listSessions).not.toHaveBeenCalled()
  const unknown = Object.assign(new Error('close unknown'), { closeUnknown: true })
  const failed = createNativeProjectCatalog({ listProjects: vi.fn().mockRejectedValueOnce(unknown).mockResolvedValue([]), readWorktrees, listSessions })
  await expect(failed.request(pageParams(1, 0), open)).rejects.toThrow('Project list unavailable')
  expect((await failed.request(pageParams(2, 0), open)).items).toEqual([])
  await failed.drain()
  expect(() => failed.assertClosed()).not.toThrow()
})

it('waits for page publication before continuing or refreshing and discards undelivered cursors', async () => {
  const cwd = resolve('/fixture')
  const readWorktrees = vi.fn(async () => null)
  const publish = vi.fn<CatalogPublication>()
  const catalog = createNativeProjectCatalog({ listProjects: async () => [record(cwd)], readWorktrees, listSessions: async () => [] })
  try {
    const head = await catalog.request(pageParams(1, 0), open, publish)
    const deliverHead = publish.mock.calls[0][0]
    await expect(catalog.request(pageParams(1, head.nextOffset!), open)).rejects.toThrow('pending')
    await expect(catalog.request(pageParams(2, 0), open)).rejects.toThrow('pending')
    expect(readWorktrees).not.toHaveBeenCalled()
    expect(() => catalog.assertClosed()).toThrow('pending')

    deliverHead(true)
    const last = await catalog.request(pageParams(1, head.nextOffset!), open, publish)
    deliverHead(false) // A repeated settlement leaves the current page's slot alone.
    await expect(catalog.request(pageParams(2, 0), open)).rejects.toThrow('pending')
    publish.mock.calls[1][0](true)
    let offset = last.nextOffset
    while (offset !== null) offset = (await catalog.request(pageParams(1, offset), open)).nextOffset
    await expect(catalog.request(pageParams(1, head.nextOffset!), open)).rejects.toThrow('cursor retired')

    const refresh = await catalog.request(pageParams(2, 0), open, publish)
    publish.mock.calls[2][0](false)
    await expect(catalog.request(pageParams(2, refresh.nextOffset!), open)).rejects.toThrow('cursor retired')
    expect(readWorktrees).toHaveBeenCalledExactlyOnceWith(cwd, expect.any(Function))
    expect(() => catalog.assertClosed()).not.toThrow()
  } finally { catalog.retire() }
})

async function handshake(peer: ProfilePipePeer) {
  await peer.text(AGENT_HELLO)
  expect((await peer.next()).kind).toBe('desktop-hello')
  expect((await peer.next()).kind).toBe('desktop-selected')
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  return peer.next()
}

it('lists persisted exact-cwd rows from real discovery on G1 without runtime, writes or whole-list pushes', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-project-catalog-')))
  const cwd = join(root, 'regular-project'), missing = join(root, 'missing-project')
  const userData = join(root, 'profile'), sdkAgentDir = join(root, 'sdk')
  const paths = { userData, sdkAgentDir, nodeExecutable: join(root, 'forbidden-node'), runtimeEntry: join(root, 'forbidden-entry') }
  const bucket = sessionDiscoveryDirectory(cwd, sdkAgentDir)
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let server: Promise<void> | undefined
  const fixture = (id: string, owner: string) => [
    { type: 'session', version: 3, id, cwd: owner, timestamp },
    { type: 'message', message: { role: 'user', content: '会话🙂', timestamp: Date.parse(timestamp) } },
    { type: 'message', message: { role: 'assistant', content: 'PRIVATE BODY' } },
    { type: 'session_info', name: '' }
  ].map(row => JSON.stringify(row)).join('\n') + '\n'
  const projects = JSON.stringify({ projects: [record(cwd), record(missing, '失联')] })
  try {
    await mkdir(bucket, { recursive: true }); await mkdir(cwd); await mkdir(userData)
    await writeFile(join(userData, 'projects.json'), projects)
    const saved = join(bucket, 'saved.jsonl')
    await writeFile(saved, fixture('saved', cwd))
    await writeFile(join(bucket, 'wrong.jsonl'), fixture('wrong', missing))
    // A bad bucket is unknown; a genuinely missing bucket would be known empty.
    await writeFile(sessionDiscoveryDirectory(missing, sdkAgentDir), 'invalid source')
    server = serveAgentPipe(input, output, paths)
    void server.catch(() => {})
    expect(await handshake(peer)).toEqual({ kind: 'ready', agentEnabled: true })
    let offset: number | null = 0, id = 0
    const rows: NativeProjectCatalogItem[] = []
    while (offset !== null) {
      await peer.send(request(1, offset, ++id))
      const response = await peer.next()
      expect(response).toMatchObject({ kind: 'response', ok: true, id }) // events would fail the read
      const page = response.value as NativeProjectCatalogPage
      rows.push(...page.items)
      offset = page.nextOffset
    }
    expect(rows.slice(0, 2)).toEqual([
      { kind: 'project', cwd, name: '项目' }, { kind: 'project', cwd: missing, name: '失联' }
    ])
    expect(rows.filter(row => row.cwd === cwd).slice(1)).toEqual([
      { kind: 'worktree', cwd, projectCwd: cwd, name: '项目' },
      { kind: 'session', cwd, path: saved, id: 'saved', label: '会话🙂', mtime: Date.parse(timestamp) }
    ])
    expect(rows.filter(row => row.cwd === missing).slice(1)).toEqual([
      { kind: 'topologyUnavailable', cwd: missing }, { kind: 'worktree', cwd: missing, projectCwd: missing, name: '失联' },
      { kind: 'unavailable', cwd: missing }
    ])
    await peer.send({ kind: 'request', id: ++id, method: 'control.status', params: { startupProject: true } })
    expect(await peer.next()).toMatchObject({ ok: true, value: { startupCwd: cwd } })
    const target = { cwd, sessionPath: saved, sessionId: 'saved', selectionRevision: 1 }
    await peer.send({ kind: 'request', id: ++id, method: 'conversation.select', params: { target, viewEpoch: 5,
      catalogSource: { cwd, selectionRevision: 0, target: null, generation: 1 } } })
    expect(await peer.next()).toEqual({ kind: 'response', id, ok: true, value: { phase: 'accepted', target } })
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
    expect(await readFile(saved, 'utf8')).toBe(fixture('saved', cwd))
    expect(await readFile(join(userData, 'projects.json'), 'utf8')).toBe(projects)
  } finally { input.destroy(); output.destroy(); await server?.catch(() => {}); await rm(root, { recursive: true, force: true }) }
})

it('selects a cross-project catalog row after append or refresh and keeps the original history path', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-catalog-select-')))
  const a = join(root, 'a'), b = join(root, 'b'), userData = join(root, 'profile'), sdkAgentDir = join(root, 'sdk')
  const paths = { userData, sdkAgentDir, nodeExecutable: join(root, 'forbidden-node'), runtimeEntry: join(root, 'forbidden-entry') }
  const session = (cwd: string, selectionRevision: number) => ({ cwd, sessionId: 'same-id', selectionRevision,
    sessionPath: join(sessionDiscoveryDirectory(cwd, sdkAgentDir), 'same.jsonl') })
  const start = session(a, 1), dest = session(b, 2)
  const entry = { type: 'message', id: 'entry-1', parentId: null, timestamp,
    message: { role: 'user', content: '内容只来自 B', timestamp: Date.parse(timestamp) } }
  const projects = JSON.stringify({ projects: [record(a), record(b)] })
  const projectFile = join(userData, 'projects.json')
  const appended = `${JSON.stringify({ type: 'session_info', name: '更新后的会话' })}\n`
  const fixture = (cwd: string) => `${JSON.stringify({ type: 'session', version: 3, id: dest.sessionId, cwd, timestamp })}\n${JSON.stringify(entry)}\n`
  const history = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockImplementation(async path => {
    const [header, message] = (await readFile(path, 'utf8')).trim().split('\n').map(line => JSON.parse(line))
    return { sessionId: header.id, sourceRevision: 'fixture', entries: [header, message], branch: [message], contextEntries: [message], leafId: message.id }
  })
  const trust = vi.spyOn(AgentBridge.prototype, 'getProjectTrust').mockImplementation(cwd => ({
    cwd, requiresTrust: true, decision: 'trusted', source: 'saved'
  }))
  const prepare = vi.spyOn(AgentBridge.prototype, 'prepareNativeConversation').mockRejectedValue(new Error('early binding failed; closed'))
  const legacySwitch = vi.spyOn(AgentBridge.prototype, 'switchSession').mockResolvedValue({ cancelled: false })
  let service: Awaited<ReturnType<typeof openAgentService>> | undefined
  try {
    await Promise.all([a, b, userData, sessionDiscoveryDirectory(a, sdkAgentDir), sessionDiscoveryDirectory(b, sdkAgentDir)]
      .map(dir => mkdir(dir, { recursive: true })))
    await writeFile(projectFile, projects)
    await writeFile(start.sessionPath, fixture(a)); await writeFile(dest.sessionPath, fixture(b))
    service = await openAgentService(paths, open)
    const viewEpoch = 11
    const ask = (method: string, params: unknown) => service!.request({ kind: 'request', method, params, id: 1 } as AgentRequest)
    const catalog = async (generation: number) => {
      let offset: number | null = 0
      while (offset !== null) offset = (await ask('project.catalog', { generation, offset }) as NativeProjectCatalogPage).nextOffset
    }
    const click = (target = dest, from = start) => ask('conversation.select', { target, viewEpoch,
      catalogSource: { target: from, cwd: from.cwd, selectionRevision: from.selectionRevision, generation: 1 } })
    const select = (target: typeof start) => ask('conversation.select', { target, viewEpoch })
    await catalog(1)
    await expect(click({ ...dest, cwd: 'relative' })).rejects.toThrow('absolute conversation path')
    // An initial rejection leaves legacy Bridge ownership alone.
    await expect(ask('session.switch', { sessionPath: start.sessionPath })).resolves.toEqual({ cancelled: false })
    await expect(select(start)).resolves.toEqual({ phase: 'accepted', target: start })
    await expect(ask('session.switch', { sessionPath: start.sessionPath })).rejects.toThrow('Native conversation owns session mutations')

    await appendFile(dest.sessionPath, appended)
    await expect(click()).resolves.toEqual({ phase: 'accepted', target: dest })
    expect(history).not.toHaveBeenCalled()
    expect(prepare).not.toHaveBeenCalled()
    const { cwd, sessionId, sessionPath } = dest
    const key = { cwd, sessionId, sessionPath, localDraftId: null }
    await expect(ask('drafts.bind', { target: dest, key })).resolves.toMatchObject({ target: dest, key, present: false })
    await expect(ask('business.request', { domain: 'commands', operation: 'diagnostics', target: dest,
      intentRevision: 1, args: {} })).resolves.toMatchObject({ target: dest, payload: { activity: 'idle' } })
    const page = await ask('session.history.page', { target: dest, before: null, limit: 20, sourceRevision: null })
    expect(JSON.stringify(page)).toContain('内容只来自 B')
    expect(history).toHaveBeenCalledExactlyOnceWith(dest.sessionPath, expect.any(Function))
    await expect(ask('conversation.resume', { target: dest })).resolves.toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(prepare).toHaveBeenCalledExactlyOnceWith(dest, expect.any(Function), { resume: true })

    const reopen = { ...start, selectionRevision: 3 }
    await expect(select(reopen)).resolves.toEqual({ phase: 'accepted', target: reopen })
    const stale = { phase: 'not-sent', errorCode: 'stale-selection' }
    await expect(select(start)).resolves.toMatchObject(stale)
    await expect(click()).resolves.toMatchObject(stale)
    await expect(ask('project.remove', { cwd: b })).resolves.toEqual({ cwd: b, saved: true })
    await catalog(2)
    const later = { ...dest, selectionRevision: 4 }
    await expect(ask('project.select', { target: { ...later, sessionPath: null, sessionId: null }, viewEpoch }))
      .rejects.toThrow('Project is not registered')
    await expect(click(later, reopen)).resolves.toEqual({ phase: 'accepted', target: later })
    service.retire()
    await expect(click({ ...dest, selectionRevision: 5 }, later)).rejects.toThrow('Desktop connection retired')
    expect(await readFile(dest.sessionPath, 'utf8')).toBe(fixture(b) + appended)
    expect(await readFile(start.sessionPath, 'utf8')).toBe(fixture(a))
  } finally {
    for (const spy of [history, prepare, trust, legacySwitch]) spy.mockRestore()
    await service?.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})

it('browses Git worktrees without extra registration or worktree probes, even after partial source loss', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-catalog-reopen-')))
  const main = join(root, 'repo'), linked = join(root, 'linked'), lost = join(root, 'lost')
  const nested = join(main, 'client'), plain = join(root, 'plain')
  const userData = join(root, 'profile'), sdkAgentDir = join(root, 'sdk')
  const paths = { userData, sdkAgentDir, nodeExecutable: join(root, 'forbidden-node'), runtimeEntry: join(root, 'forbidden-entry') }
  const registry = Buffer.from([[main, 'trunk'], [linked, 'linked'], [lost, 'lost']]
    .map(([cwd, branch]) => `worktree ${cwd}\0HEAD ${'1'.repeat(40)}\0branch refs/heads/${branch}\0\0`).join(''))
  let lostRemoved = false
  const runGit = vi.spyOn(gitProcess, 'runGitBuffer').mockImplementation(async (cwd, argv) => {
    expect(argv).toEqual(['worktree', 'list', '--porcelain', '-z'])
    if (cwd === plain) throw new Error('fatal: not a git repository (or any of the parent directories): .git')
    if (cwd === lost && lostRemoved) throw new Error(`fatal: cannot change to '${lost}': No such file or directory`)
    expect([main, linked, lost, nested]).toContain(cwd)
    return registry
  })
  const expectRegistryReads = (start: number) => {
    const reads = runGit.mock.calls.slice(start)
    expect(reads.map(([cwd]) => cwd).sort()).toEqual([plain, nested, lost, linked].sort())
    for (const [, argv] of reads) expect(argv).toEqual(['worktree', 'list', '--porcelain', '-z'])
    expect(reads.some(([cwd]) => cwd === main)).toBe(false)
  }
  const projectFile = join(userData, 'projects.json')
  const projects = JSON.stringify({ projects: [{ ...record(plain), lastUsedAt: 3 }, record(nested), record(lost), record(linked)] })
  const fixtures = new Map<string, string>()
  const save = async (cwd: string, filename: string, version?: number) => {
    const bucket = sessionDiscoveryDirectory(cwd, sdkAgentDir)
    await mkdir(bucket, { recursive: true })
    const path = join(bucket, `${filename}.jsonl`)
    const content = `${JSON.stringify({ type: 'session', id: 'same-id', version, cwd, timestamp })}\n`
      + `${JSON.stringify({ type: 'session_info', name: '同名会话' })}\n`
    await writeFile(path, content)
    fixtures.set(path, content)
    return path
  }
  type Ask = (method: string, params: unknown) => Promise<unknown>
  const withPipe = async (run: (ask: Ask) => Promise<void>) => {
    const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
    const server = serveAgentPipe(input, output, paths)
    void server.catch(() => {})
    let id = 0
    try {
      expect(await handshake(peer)).toEqual({ kind: 'ready', agentEnabled: true })
      await run(async (method, params) => {
        await peer.send({ kind: 'request', id: ++id, method, params })
        const response = await peer.next()
        expect(response).toMatchObject({ kind: 'response', id, ok: true })
        return response.value
      })
      await peer.send({ kind: 'shutdown' })
      expect(await peer.next()).toEqual({ kind: 'stopped' })
      await server
    } finally { input.destroy(); output.destroy(); await server.catch(() => {}) }
  }
  const pages = async (ask: Ask, generation: number) => {
    const rows: NativeProjectCatalogItem[] = []
    let offset: number | null = 0
    while (offset !== null) {
      const page = await ask('project.catalog', { generation, offset }) as NativeProjectCatalogPage
      rows.push(...page.items)
      offset = page.nextOffset
    }
    return rows
  }
  const target = (cwd: string, sessionPath: string, selectionRevision = 1) => ({ cwd, sessionPath, sessionId: 'same-id', selectionRevision })
  const click = (ask: Ask, destination: ReturnType<typeof target>, generation: number, from?: ReturnType<typeof target>) =>
    ask('conversation.select', { target: destination, viewEpoch: 1, catalogSource: { generation, cwd: from?.cwd ?? plain,
      selectionRevision: from?.selectionRevision ?? 0, target: from ?? null } })
  try {
    await Promise.all([main, plain, linked, lost, userData].map(dir => mkdir(dir)))
    await mkdir(nested)
    await writeFile(projectFile, projects)
    const old = await save(linked, 'legacy', 1), unversioned = await save(linked, 'unversioned')
    const nestedPath = await save(nested, 'nested', 3), mainPath = await save(main, 'main', 3)
    const broken = await save(lost, 'broken', 3)
    await save(plain, 'plain', 2)
    await withPipe(async ask => {
      expect(await ask('control.status', { startupProject: true })).toEqual({ startupCwd: plain })
      vi.mocked(openFile).mockClear()
      vi.mocked(lstat).mockClear()
      const firstReads = runGit.mock.calls.length
      await pages(ask, 1)
      expectRegistryReads(firstReads)
      expect(vi.mocked(openFile).mock.calls.map(([path]) => path)).toContain(old)
      expect(vi.mocked(openFile).mock.calls.map(([path]) => path)).not.toContain(projectFile)
      const inspected = vi.mocked(lstat).mock.calls.map(([path]) => path)
      expect(inspected).not.toContain(join(main, '.git'))
      expect(inspected).not.toContain(join(linked, '.git'))
      const refreshReads = runGit.mock.calls.length
      const rows = await pages(ask, 2) // metadata cache hits for both saved identities
      expectRegistryReads(refreshReads)
      expect(rows.filter(row => row.kind === 'session' && row.cwd === linked)).toEqual(expect.arrayContaining(
        [old, unversioned].map(path => expect.objectContaining({ path, id: 'same-id', label: '同名会话' }))))
      const first = target(linked, old)
      expect(await click(ask, first, 2)).toEqual({ phase: 'accepted', target: first })
      const second = target(linked, unversioned, 2)
      expect(await click(ask, second, 2, first)).toEqual({ phase: 'accepted', target: second })
    })
    // Leave a stale Git registry member and a partially unreadable session bucket.
    await rm(lost, { recursive: true })
    lostRemoved = true
    await writeFile(broken, 'invalid JSONL')
    fixtures.set(broken, 'invalid JSONL')
    await writeFile(join(sessionDiscoveryDirectory(linked, sdkAgentDir), 'bad.jsonl'), 'invalid JSONL')
    await withPipe(async ask => {
      expect(await ask('control.status', { startupProject: true })).toEqual({ startupCwd: plain })
      const exactNested = target(nested, nestedPath)
      expect(await click(ask, exactNested, 2)).toEqual({ phase: 'accepted', target: exactNested }) // old generation is advisory
      const reopenReads = runGit.mock.calls.length
      const rows = await pages(ask, 1)
      expectRegistryReads(reopenReads)
      expect(rows).toContainEqual({ kind: 'unavailable', cwd: lost })
      expect(rows).toContainEqual({ kind: 'worktree', projectCwd: main, cwd: linked, name: 'linked', gitBranch: 'linked' })
      expect(rows).not.toContainEqual({ kind: 'topologyUnavailable', cwd: nested })
      expect(await click(ask, exactNested, 1)).toEqual({ phase: 'accepted', target: exactNested })
      const next = target(main, mainPath, 2)
      expect(await click(ask, next, 1, exactNested)).toEqual({ phase: 'accepted', target: next })
      const healthy = target(linked, old, 3)
      expect(await click(ask, healthy, 1, next)).toEqual({ phase: 'accepted', target: healthy })
    })
    expect(await readFile(projectFile, 'utf8')).toBe(projects)
    for (const [path, content] of fixtures) expect(await readFile(path, 'utf8')).toBe(content)
  } finally {
    runGit.mockRestore()
    await rm(root, { recursive: true, force: true })
  }
})

it.each([true, false])('keeps bounded catalog errors on the pipe and preserves the mode gate (readOnly=%s)', async readOnly => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const settle = vi.fn()
  const service = { request: vi.fn(async (req: AgentRequest, publication?: CatalogPublication) => {
    if (req.method !== 'project.catalog') return 'still-open'
    publication?.(settle)
    return 'x'.repeat(AGENT_FRAME_BYTES)
  }), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const paths = { userData: '/fixture/profile', sdkAgentDir: '/fixture/sdk', nodeExecutable: '/fixture/node', runtimeEntry: '/fixture/entry', readOnly }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  try {
    await handshake(peer)
    await peer.send(request(1, 0))
    expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: readOnly ? 'operation-read-only' : 'operation-failed' })
    expect(service.request).toHaveBeenCalledTimes(readOnly ? 0 : 1)
    await peer.send({ kind: 'request', method: 'control.status', params: null, id: 2 })
    expect(await peer.next()).toEqual({ kind: 'response', id: 2, ok: true, value: 'still-open' })
    if (readOnly) expect(settle).not.toHaveBeenCalled()
    else expect(settle).toHaveBeenCalledExactlyOnceWith(false)
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally { input.destroy(); output.destroy(); await server.catch(() => {}) }
})
