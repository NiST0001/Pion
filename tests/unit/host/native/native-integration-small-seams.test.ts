import { afterEach, expect, it, vi } from 'vitest'
const io = vi.hoisted(() => ({ readFile: vi.fn(), write: vi.fn() }))
vi.mock('node:fs/promises', () => ({ readFile: io.readFile }))
vi.mock('../../../../src/main/atomic-json-file', () => ({ writeAtomicJson: io.write }))
import { readRuntimeQuestionSettings } from '../../../../src/main/agent/ask-user'
import { NativeReadingStore } from '../../../../src/host/native/conversation/reading-store'
import { createNativeP4GitDomain } from '../../../../src/host/native/business/git'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const target = { cwd: '/fixture/repo', sessionPath: '/fixture/session', selectionRevision: 1 }
const get = JSON.stringify({ target })
const position = { entryId: 'entry', offset: 1, follow: false }
const set = JSON.stringify({ target, position })
afterEach(() => { vi.useRealTimers(); vi.unstubAllEnvs(); vi.clearAllMocks() })

it('runtime settings read complete JSON and preserve explicit timeout beyond 300 minutes', async () => {
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '0')
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/fixture/questions')
  io.readFile.mockResolvedValueOnce(JSON.stringify({ timeoutMinutes: 301, extra: 'x'.repeat(5000) }))
  await expect(readRuntimeQuestionSettings()).resolves.toMatchObject({ timeoutMinutes: 301 })
  expect(io.readFile).toHaveBeenCalledWith('/fixture/questions', 'utf8')
})

it('runtime settings hold actual pending beyond the old five-second timer', async () => {
  vi.useFakeTimers()
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '0')
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/fixture/questions')
  let release!: (value: string) => void
  io.readFile.mockReturnValueOnce(new Promise<string>(resolve => { release = resolve }))
  const pending = readRuntimeQuestionSettings()
  await vi.advanceTimersByTimeAsync(6000)
  const shared = readRuntimeQuestionSettings()
  let settled = false
  void shared.then(() => { settled = true })
  await Promise.resolve()
  expect(settled).toBe(false)
  expect(io.readFile).toHaveBeenCalledTimes(1)
  release(JSON.stringify({ timeoutMinutes: null }))
  await expect(Promise.all([pending, shared])).resolves.toEqual([{ timeoutMinutes: null }, { timeoutMinutes: null }])
  vi.useRealTimers()
})

it('reading loads full metadata over 1 MiB, preserves bad JSON and recovers on explicit get', async () => {
  const store = new NativeReadingStore('/fixture/reading')
  const large = JSON.stringify({ version: 1, records: [{ cwd: '/fixture/repo', sessionPath: '/fixture/session',
    position: { ...position, entryId: 'x'.repeat(1024 * 1024 + 1) } }] })
  io.readFile.mockResolvedValueOnce(large)
  expect((await store.get(get, () => {})).position?.entryId?.length).toBeGreaterThan(1024 * 1024)
  io.readFile.mockResolvedValueOnce('{broken')
  await expect(store.get(get, () => {})).rejects.toThrow()
  await expect(store.set(set, () => {})).rejects.toThrow()
  expect(io.write).not.toHaveBeenCalled()
  io.readFile.mockResolvedValueOnce(JSON.stringify({ version: 1, records: [] }))
  await expect(store.get(get, () => {})).resolves.toMatchObject({ position: null })
  io.write.mockResolvedValueOnce(undefined)
  await expect(store.set(set, () => {})).resolves.toMatchObject({ position })
  await store.shutdown()
})

it('reading shutdown retains actual I/O pending and settled write failure permits explicit retry', async () => {
  const store = new NativeReadingStore('/fixture/reading')
  let release!: (value: string) => void
  io.readFile.mockReturnValueOnce(new Promise<string>(resolve => { release = resolve }))
  const pending = store.get(get, () => {})
  await Promise.resolve()
  let closed = false
  const close = store.shutdown().then(() => { closed = true })
  await Promise.resolve()
  expect(closed).toBe(false)
  release(JSON.stringify({ version: 1, records: [] }))
  await pending; await close
  const writable = new NativeReadingStore('/fixture/reading')
  io.readFile.mockResolvedValue(JSON.stringify({ version: 1, records: [] }))
  io.write.mockRejectedValueOnce(new Error('closed write failure')).mockResolvedValueOnce(undefined)
  await expect(writable.set(set, () => {})).rejects.toThrow('closed write failure')
  await expect(writable.set(set, () => {})).resolves.toMatchObject({ position })
  await writable.shutdown()
})

it('selection writes recheck the real patch through the service without full status', async () => {
  const status = { root: target.cwd, snapshotId: 'snapshot', head: 'head', branch: 'main', ahead: 0, behind: 0,
    operation: 'none' as const, files: [{ path: 'a', kind: 'modified' as const, indexCode: '.', worktreeCode: 'M',
      staged: false, unstaged: true, conflicted: false, binary: false }],
    stagedCount: 0, unstagedCount: 1, conflictCount: 0, capturedAt: 1 }
  const getStatus = vi.fn(async () => status)
  const getDiff = vi.fn(async () => ({ snapshotId: 'snapshot', path: 'a', scope: 'unstaged' as const, binary: false,
    additions: 1, deletions: 0, selectable: true, rawPatch: 'real patch',
    hunks: [{ id: 'h', header: '@@ -0,0 +1 @@', oldStart: 0, oldLines: 0, newStart: 1, newLines: 1,
      lines: [{ id: 'l', kind: 'add' as const, newLine: 1, text: 'x'.repeat(70000) }] }] }))
  const applySelection = vi.fn(async () => ({ outcome: 'completed' }))
  const domain = createNativeP4GitDomain({ assertOfflineReads() {}, git: { getStatus, getDiff, getCommitTree: vi.fn() },
    captureSource: async () => ({ root: target.cwd, stamp: 'stamp', revision: 'revision' }),
    listWorktrees: vi.fn(), mutationsAvailable: () => true, applySelection })
  const ctx: NativeBusinessContext = { target: { ...target, sessionId: null, sessionPath: null }, ownerId: 1, intentRevision: 1, assertCurrent() {} }
  await domain.execute('status', {}, ctx)
  const preview = await domain.execute('diff', { snapshotId: 'snapshot', stamp: 'stamp', revision: 'revision', path: 'a', scope: 'unstaged' }, ctx) as Record<string, unknown>
  expect(preview).toMatchObject({ selectable: true, truncated: false })
  getStatus.mockRejectedValue(new Error('full status should be skipped'))
  await expect(domain.execute('applySelection', { root: target.cwd, snapshotId: 'snapshot', stamp: 'stamp', revision: 'revision',
    path: 'a', action: 'stage', hunkId: 'h', lineIds: [], patchDigest: preview.patchDigest, patchBytes: preview.patchBytes,
    reviewReceipt: preview.reviewReceipt, confirmed: true, sideEffectsConfirmed: true }, ctx)).resolves.toMatchObject({ outcome: 'completed' })
  expect(getStatus).toHaveBeenCalledTimes(4)
  expect(applySelection).toHaveBeenCalledTimes(1)
})

it.each(['stage', 'unstage', 'discard', 'commit'])('%s uses the published review without another full status read', async operation => {
  const status = { root: target.cwd, snapshotId: 'snapshot', head: 'head', branch: 'main', ahead: 0, behind: 0,
    operation: 'none' as const, files: [{ path: 'a', kind: 'modified' as const, indexCode: 'M', worktreeCode: 'M',
      staged: true, unstaged: true, conflicted: false, binary: false }],
    stagedCount: 1, unstagedCount: 1, conflictCount: 0, capturedAt: 1 }
  const getStatus = vi.fn(async () => status)
  const captureSource = vi.fn(async () => ({ root: target.cwd, stamp: 'stamp', revision: 'revision' }))
  const mutate = vi.fn(async () => ({ outcome: 'completed' }))
  const domain = createNativeP4GitDomain({ assertOfflineReads() {}, git: { getStatus, getDiff: vi.fn(), getCommitTree: vi.fn() },
    captureSource, listWorktrees: vi.fn(), mutationsAvailable: () => true, mutate })
  const ctx: NativeBusinessContext = { target: { ...target, sessionId: null, sessionPath: null }, ownerId: 1, intentRevision: 1, assertCurrent() {} }
  await domain.execute('status', {}, ctx)
  getStatus.mockRejectedValue(new Error('unrelated full status should be skipped'))
  captureSource.mockRejectedValue(new Error('unrelated fingerprint should be skipped'))
  await expect(domain.execute(operation, { root: target.cwd, snapshotId: 'snapshot', stamp: 'stamp', revision: 'revision',
    confirmed: true, sideEffectsConfirmed: true, paths: operation === 'commit' ? [] : ['a'], message: operation === 'commit' ? 'message' : null }, ctx))
    .resolves.toMatchObject({ outcome: 'completed' })
  expect(getStatus).toHaveBeenCalledTimes(2)
  expect(mutate).toHaveBeenCalledTimes(1)
})
