import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { SessionManager, type AgentSession } from '@earendil-works/pi-coding-agent'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { runDesktopCommand } from '../../../src/main/agent/desktop-commands'
import { promptPreview } from '../../../src/main/agent/utils'
import { IMAGE_GENERATION_TOOL_NAME as toolName } from '../../../src/shared/image-generation'

function fixture() {
  const manager = SessionManager.inMemory('/fixture')
  const first = manager.appendMessage({ role: 'user', content: 'first', timestamp: 1 })
  manager.appendMessage({ role: 'user', content: 'second', timestamp: 2 })
  const session = {
    sessionId: manager.getSessionId(), sessionFile: '/fixture/a.jsonl', sessionManager: manager,
    scopedModels: [], reload: vi.fn(async () => {}),
    navigateTree: vi.fn(async (id: string) => { manager.branch(id); return { cancelled: false } }),
    settingsManager: { setEnabledModels: vi.fn(), flush: vi.fn(), drainErrors: () => [] }, setScopedModels: vi.fn()
  }
  const run = (name: Parameters<typeof runDesktopCommand>[1]['name'], argument = '') =>
    runDesktopCommand(session as unknown as AgentSession, { name, argument, sessionId: session.sessionId,
      sessionPath: session.sessionFile, leafId: leaf })
  const leaf = manager.getLeafId()
  return { first, manager, session, run }
}

it('projects the current leaf and read-only tree directly from the session while streaming', async () => {
  const { session, manager, run, first } = fixture()
  Object.assign(session, { isStreaming: true })
  expect(await run('session-leaf')).toBe(manager.getLeafId())
  expect(await run('tree')).toContain(first)
  expect(await run('scoped-models')).toContain('当前轮换范围')
  await expect(run('tree', first)).rejects.toThrow()
  expect(session.navigateTree).not.toHaveBeenCalled()
})

it('keeps preview boundaries on complete Unicode characters', async () => {
  const { manager, run, first } = fixture()
  const entry = manager.getEntry(first)!
  if (entry.type !== 'message' || entry.message.role !== 'user') throw Error('expected user')
  entry.message.content = 'x'.repeat(99) + '🙂tail'
  expect(await run('tree')).toContain('x'.repeat(99) + '\n')
  expect(promptPreview('x'.repeat(158) + '🙂tail')).toBe('x'.repeat(158) + '…')
  expect(promptPreview('  one\n\t two  ')).toBe('one two')
})

it('checks generated image membership on the actual SDK branch without requesting the whole tree', async () => {
  const { manager, session, first } = fixture()
  const toolCallId = 'call'
  const assistantEntryId = manager.appendMessage({ role: 'assistant',
    content: [{ type: 'toolCall', name: toolName, id: toolCallId, arguments: {} }] } as never)
  const resultEntryId = manager.appendMessage({ role: 'toolResult', toolName, toolCallId, isError: false, content: [], timestamp: 4 })
  const all = vi.spyOn(manager, 'getEntries')
  const inspect = (sessionId = session.sessionId) => runDesktopCommand(session as unknown as AgentSession, {
    name: 'image-on-branch', argument: '', sessionPath: session.sessionFile, sessionId, leafId: null,
    binding: { assistantEntryId, resultEntryId, toolCallId }
  })
  expect(await inspect()).toBe('present')
  await expect(inspect('other')).rejects.toThrow('changed')
  manager.branch(first)
  expect(await inspect()).toBe('absent')
  expect(all).not.toHaveBeenCalled()
})

it('keeps rewind tied to the active branch, unique entry and requested leaf', async () => {
  const { manager, run, first, session } = fixture()
  const leaf = manager.getLeafId()!
  const entries = manager.getEntries()
  const all = vi.spyOn(manager, 'getEntries')
  expect(await run('rewind-mode', first)).toBe('build')
  expect(all).not.toHaveBeenCalled()
  all.mockReturnValueOnce([...entries, entries[0]])
  await expect(run('rewind-entry', first)).rejects.toThrow('Ambiguous')
  manager.branch(first)
  await expect(run('rewind-entry', first)).rejects.toThrow('changed')
  await expect(runDesktopCommand(session as unknown as AgentSession, {
    name: 'rewind-entry', argument: leaf, sessionId: session.sessionId, sessionPath: session.sessionFile, leafId: first
  })).rejects.toThrow('entry changed')
})

it('branches without summarization, anchors the new leaf and rejects stale runtime commands', async () => {
  const { manager, session, first, run } = fixture()
  await run('tree', first)
  expect(session.navigateTree).toHaveBeenCalledWith(first, { summarize: false })
  expect(manager.getBranch().at(-1)).toMatchObject({ type: 'custom', parentId: first })
  await expect(run('reload')).rejects.toThrow('changed')
  expect(session.reload).not.toHaveBeenCalled()
})

it('reads model scope locally and updates only on the explicit action', async () => {
  const { session, run } = fixture()
  expect(await run('scoped-models')).toContain('全部可用模型')
  expect(session.settingsManager.setEnabledModels).not.toHaveBeenCalled()
  await run('scoped-models', 'all')
  expect(session.settingsManager.setEnabledModels).toHaveBeenCalledWith(undefined)
  expect(session.setScopedModels).toHaveBeenCalledWith([])
  await run('reload')
  expect(session.reload).toHaveBeenCalledOnce()
})

it('imports a local Pi file into the selected project without overwriting a prior import', async () => {
  const cwd = await mkdtemp(join(tmpdir(), 'pion-slash-import-'))
  try {
    const path = join(cwd, 'test.jsonl'), dir = join(cwd, 'sessions')
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      sessionDirFor: () => dir, scheduleCapabilityApplications() {}
    }) as AgentBridge
    const header = JSON.stringify({ type: 'session', version: 3, id: 'example', cwd, timestamp: new Date(0).toISOString() })
    await writeFile(path, header)
    expect(await bridge.importDesktopSession(cwd, path, () => {})).toContain('已导入')
    await writeFile(path, header + '\n')
    expect(await bridge.importDesktopSession(cwd, path, () => {})).toContain('已存在')
    expect(await readFile(join(dir, 'test.jsonl'), 'utf8')).toBe(header)
  } finally { await rm(cwd, { recursive: true, force: true }) }
})
