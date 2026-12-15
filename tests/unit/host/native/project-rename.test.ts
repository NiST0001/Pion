import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { expect, it } from 'vitest'
import { openAgentService } from '../../../../src/host/agent-service'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import type { NativeProjectCatalogItem, NativeProjectCatalogPage } from '../../../../src/shared/desktop-protocol/native-workspace'

async function fixture() {
  const base = await realpath(await mkdtemp(join(tmpdir(), 'oneiron-rename-')))
  const userData = join(base, 'profile'), sdkAgentDir = join(base, 'sdk')
  const root = join(base, 'before'), child = join(root, '.pion-worktrees', 'topic')
  const git = (cwd: string, ...args: string[]) => execFileSync('git', args, { encoding: 'utf8', cwd,
    env: { PATH: process.env.PATH, HOME: base, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null' } }).trim()
  git(base, 'init', '-q', '-b', 'main', root)
  git(root, '-c', 'user.name=test', '-c', 'user.email=test@example.test', 'commit', '--allow-empty', '-qm', 'test')
  git(root, 'worktree', 'add', '-q', '-b', 'topic', child)
  git(root, 'remote', 'add', 'origin', join(base, 'remote.git'))
  git(root, 'update-ref', 'refs/remotes/origin/main', 'HEAD')
  git(root, 'branch', '--set-upstream-to=origin/main', 'main')
  const file = (cwd: string) => join(sessionDiscoveryDirectory(cwd, sdkAgentDir), 'test.jsonl')
  const body = '\n{"type":"message","message":{"role":"user","content":"keep  unchanged"}}\r\n'
  for (const cwd of [root, child]) {
    await mkdir(dirname(file(cwd)), { recursive: true })
    await writeFile(file(cwd), JSON.stringify({ type: 'session', id: basename(cwd), version: 3, cwd,
      ...(cwd === child && { parentSession: file(root) }), timestamp: new Date(0).toISOString() }) + body)
  }
  await mkdir(join(userData, 'native-drafts'), { recursive: true })
  const save = (name: string, data: unknown) => writeFile(join(userData, name), JSON.stringify(data))
  const read = async (name: string) => JSON.parse(await readFile(join(userData, name), 'utf8'))
  const registration = (cwd: string) => ({ cwd, name: basename(cwd), addedAt: 1, lastUsedAt: 2 })
  const target = { cwd: child, sessionPath: file(child) }
  await save('projects.json', { projects: [registration(root)] })
  await save('pion-settings.json', { sessionModels: { [file(child)]: { provider: 'test', modelId: 'model' } } })
  await save('pion-runs.json', { version: 1, runs: [{ id: 'a', ...target, createdAt: 1, state: 'completed' }],
    usageReceipts: [{ key: JSON.stringify([file(child), 'message']), at: 1 }] })
  await save('native-drafts/journal.json', { version: 1, records: [{ key: { ...target, sessionId: 'topic', localDraftId: null }, revision: 1,
    snapshot: { text: '草稿', attachments: [], references: [] } }] })
  await save('pion-native-reading.json', { version: 1, records: [{ ...target, position: { follow: true, entryId: null, offset: 0 } }] })
  await save('pion-native-display.json', { ...projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display,
    nativeFavoritesV1: [{ ...target, favorite: true }] })
  await save('pion-session-organization.json', { version: 1, revision: 1, folders: [{ cwd: child, id: 'folder', name: '资料' }],
    sessions: [{ cwd: child, path: file(child), folderId: 'folder', archived: true }] })
  const open = async () => {
    const service = await openAgentService({ userData, sdkAgentDir, nodeExecutable: join(base, 'unused'), runtimeEntry: join(base, 'unused') }, () => {})
    let id = 0, generation = 0
    const ask = (method: string, params: unknown) => service.request(parseAgentRequest(JSON.stringify({ kind: 'request', id: ++id, method, params })))
    const catalog = async () => {
      let offset: number | null = 0
      generation++
      const rows: NativeProjectCatalogItem[] = []
      while (offset !== null) {
        const page = await ask('project.catalog', { generation, offset }) as NativeProjectCatalogPage
        rows.push(...page.items); offset = page.nextOffset
      }
      return rows
    }
    return { ask, catalog, shutdown: () => service.shutdown() }
  }
  return { base, root, child, file, git, registration, save, read, body, open }
}

it('repairs nested links, renames both kinds of checkout and retains exact session data after reopen', async () => {
  const { base, root, child, file, git, read, body, open, save, registration } = await fixture()
  const nested = join(root, 'nested'), nestedChild = join(nested, '.pion-worktrees', 'side')
  const external = join(base, 'external')
  git(root, 'worktree', 'add', '-q', '-b', 'external', external)
  git(root, 'init', '-q', '-b', 'trunk', nested)
  git(nested, '-c', 'user.name=test', '-c', 'user.email=test@example.test', 'commit', '--allow-empty', '-qm', 'test')
  git(nested, 'worktree', 'add', '-q', '-b', 'side', nestedChild)
  await save('projects.json', { projects: [registration(root), registration(nested)] })
  let service = await open()
  try {
    const next = join(base, '主线'), nextChild = join(next, '.pion-worktrees', 'topic')
    await service.ask('conversation.select', { target: { cwd: child, sessionPath: file(child), sessionId: 'topic', selectionRevision: 1 }, viewEpoch: 1 })
    expect(await service.ask('project.rename', { projectCwd: root, cwd: root, branch: 'main', name: '主线' })).toMatchObject({ saved: true, nextCwd: next })
    expect(git(next, 'branch', '--show-current')).toBe('主线')
    expect(git(nextChild, 'branch', '--show-current')).toBe('topic')
    expect(git(next, 'remote', 'get-url', 'origin')).toBe(join(base, 'remote.git'))
    expect(git(next, 'rev-parse', '--abbrev-ref', '@{upstream}')).toBe('origin/main')
    expect(git(next, 'for-each-ref', '--format=%(refname)', 'refs/remotes')).toBe('refs/remotes/origin/main')
    expect(git(external, 'branch', '--show-current')).toBe('external')
    expect(git(join(next, 'nested', '.pion-worktrees', 'side'), 'branch', '--show-current')).toBe('side')
    const topic = join(dirname(nextChild), 'feature-开发')
    await writeFile(join(nextChild, 'unsaved'), 'keep')
    expect(await service.ask('project.rename', { projectCwd: next, cwd: nextChild, branch: 'topic', name: 'feature/开发' })).toMatchObject({ saved: true, nextCwd: topic })
    expect(await readFile(join(topic, 'unsaved'), 'utf8')).toBe('keep')
    expect(git(topic, 'branch', '--show-current')).toBe('feature/开发')
    expect(git(next, 'worktree', 'list', '--porcelain')).not.toContain('prunable')
    const rows = await service.catalog()
    expect(rows).toContainEqual(expect.objectContaining({ kind: 'worktree', cwd: topic, gitBranch: 'feature/开发' }))
    expect(rows.some(row => row.cwd === root || row.cwd === child || row.cwd === nextChild)).toBe(false)
    for (const cwd of [next, topic]) {
      const text = await readFile(file(cwd), 'utf8')
      expect(text.endsWith(body)).toBe(true)
      expect(JSON.parse(text.split('\n')[0]).cwd).toBe(cwd)
    }
    await expect(readFile(file(child))).rejects.toMatchObject({ code: 'ENOENT' })
    const target = { cwd: topic, sessionPath: file(topic) }
    const session = { ...target, sessionId: 'topic', selectionRevision: 2 }
    expect(await service.ask('conversation.select', { target: session, viewEpoch: 1 })).toMatchObject({ phase: 'accepted' })
    expect(await service.ask('drafts.load', { target: session, key: { ...target, sessionId: 'topic', localDraftId: null } }))
      .toMatchObject({ text: '草稿', target: session, revision: 1 })
    expect(JSON.parse((await readFile(file(topic), 'utf8')).split('\n')[0]).parentSession).toBe(file(next))
    expect((await read('pion-settings.json')).sessionModels).toEqual({ [file(topic)]: { provider: 'test', modelId: 'model' } })
    expect(await read('pion-runs.json')).toMatchObject({ runs: [target], usageReceipts: [{ key: JSON.stringify([file(topic), 'message']) }] })
    expect((await read('native-drafts/journal.json')).records[0]).toMatchObject({ key: target, snapshot: { text: '草稿' } })
    expect((await read('pion-native-reading.json')).records[0]).toMatchObject(target)
    expect((await read('pion-native-display.json')).nativeFavoritesV1).toEqual([{ ...target, favorite: true }])
    expect(await read('pion-session-organization.json')).toMatchObject({ folders: [{ cwd: topic }], sessions: [{ cwd: topic, path: file(topic), archived: true }] })
    await service.shutdown(); service = await open()
    expect(await service.catalog()).toEqual(expect.arrayContaining([expect.objectContaining({ kind: 'session', id: 'topic', path: file(topic), cwd: topic })]))
    expect(await service.ask('project.rename', { projectCwd: next, cwd: next, branch: null, name: '新项目' })).toMatchObject({ saved: true })
    expect(git(join(base, '新项目'), 'branch', '--show-current')).toBe('主线')
    expect((await read('projects.json')).projects[0]).toMatchObject({ cwd: join(base, '新项目'), name: '新项目' })
  } finally { await service.shutdown(); await rm(base, { force: true, recursive: true }) }
})

it('restores both checkouts, session headers and already-written stores if a later store rejects publication', async () => {
  const { base, root, child, file, git, save, read, open } = await fixture()
  await save('pion-native-display.json', { version: -1 })
  const service = await open()
  try {
    const before = await readFile(file(child), 'utf8')
    expect(await service.ask('project.rename', { projectCwd: root, cwd: root, branch: 'main', name: 'rolled-back' }))
      .toMatchObject({ saved: false, reason: 'data' })
    expect(git(root, 'branch', '--show-current')).toBe('main')
    expect(git(child, 'branch', '--show-current')).toBe('topic')
    expect(await readFile(file(child), 'utf8')).toBe(before)
    expect((await read('projects.json')).projects[0].cwd).toBe(root)
    expect((await read('native-drafts/journal.json')).records[0].key.cwd).toBe(child)
    expect((await read('pion-session-organization.json')).sessions[0]).toMatchObject({ cwd: child, path: file(child), archived: true })
    expect(await read('pion-native-display.json')).toEqual({ version: -1 })
    await expect(realpath(join(base, 'rolled-back'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await service.shutdown(); await rm(base, { recursive: true, force: true }) }
})

it('moves a standalone folder and its local UUID draft without borrowing a Git branch', async () => {
  const { base, root, registration, save, read, open } = await fixture()
  const folder = join(base, 'notes'), next = join(base, '新 笔记')
  await mkdir(folder)
  await save('projects.json', { projects: [registration(root), registration(folder)] })
  const key = { cwd: folder, sessionPath: null, sessionId: null, localDraftId: 'd80d353f-08d4-44f4-9c17-06f376b33c45' }
  await save('native-drafts/journal.json', { version: 1, records: [{ key, revision: 2, snapshot: { text: '未发送', attachments: [], references: [] } }] })
  const service = await open()
  try {
    const params = { projectCwd: folder, cwd: folder, name: basename(next) }
    expect(await service.ask('project.rename', { ...params, branch: 'main' })).toMatchObject({ saved: false, reason: 'target' })
    expect(await service.ask('project.rename', { ...params, branch: null })).toMatchObject({ saved: true, nextCwd: next })
    const target = { cwd: next, sessionId: null, sessionPath: null, selectionRevision: 1 }
    await service.ask('conversation.select', { target, viewEpoch: 1 })
    expect(await service.ask('drafts.load', { target, key: { ...key, cwd: next } })).toMatchObject({ text: '未发送', revision: 2 })
    expect((await read('projects.json')).projects.map((p: { cwd: string }) => p.cwd)).toEqual([root, next])
  } finally { await service.shutdown(); await rm(base, { recursive: true, force: true }) }
})

it('keeps old sessions out of an externally moved project and leaves occupied names and stale refs intact', async () => {
  const { base, root, child, file, git, registration, save, open } = await fixture()
  let service = await open()
  try {
    const renameChild = (branch: string, name: string) => service.ask('project.rename', { projectCwd: root, cwd: child, branch, name })
    await mkdir(join(dirname(child), 'taken'))
    expect(await renameChild('topic', 'taken')).toMatchObject({ saved: false })
    expect(await renameChild('changed', 'unused')).toMatchObject({ saved: false, reason: 'target' })
    expect(await renameChild('topic', 'main')).toMatchObject({ saved: false, reason: 'git' })
    expect(git(child, 'branch', '--show-current')).toBe('topic')
    await service.shutdown()
    const after = join(base, 'outside')
    await rename(root, after)
    await save('projects.json', { projects: [registration(after)] })
    service = await open()
    const rows = await service.catalog()
    expect(rows.filter(row => row.kind === 'worktree').map(row => row.cwd)).toEqual([after])
    expect(rows.filter(row => row.kind === 'session')).toEqual([])
    expect(JSON.parse((await readFile(file(child), 'utf8')).split('\n')[0]).cwd).toBe(child)
    const repaired = join(after, '.pion-worktrees', 'topic')
    git(after, 'worktree', 'repair', repaired)
    const refreshed = await service.catalog()
    expect(refreshed).toContainEqual(expect.objectContaining({ kind: 'worktree', cwd: repaired, gitBranch: 'topic' }))
    expect(refreshed.filter(row => row.kind === 'session')).toEqual([])
  } finally { await service.shutdown(); await rm(base, { recursive: true, force: true }) }
})
