import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { VerificationService } from '../../../src/main/verification'
import { CommandRunner, type CommandResult } from '../../../src/main/command-runner'
import type { VerificationPlan } from '../../../src/shared/operations'

const roots: string[] = []
afterEach(async () => { vi.restoreAllMocks(); await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))) })
async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'pion-verification-close-'))
  roots.push(root)
  const runner = new CommandRunner()
  const run = vi.spyOn(runner, 'run')
  const cancel = vi.spyOn(runner, 'cancel').mockResolvedValue(true)
  const service = new VerificationService(join(root, 'verification.json'), runner)
  const plan: VerificationPlan = { cwd: root, discoveredAt: 1, warnings: [], steps: [{ id: 'test',
    kind: 'test', label: 'Fixture', executable: 'never-executed', args: [], cwd: root, source: 'fixture', timeoutMs: 1000 }] }
  const discover = vi.spyOn(service, 'discover').mockResolvedValue(plan)
  return { root, service, run, cancel, discover, plan }
}

it('keeps every retained run reachable by session, including older detail and cancel targets', async () => {
  const { root, service } = await fixture()
  const sessionPath = join(root, 'session.jsonl')
  const runs = Array.from({ length: 42 }, (_, i) => ({
    id: String(i), cwd: root, sessionPath: i ? sessionPath : join(root, 'other.jsonl'),
    state: 'passed', createdAt: i, steps: []
  }))
  await writeFile(service.filePath, JSON.stringify({ version: 1, policies: {}, runs }))
  await service.load()
  expect(service.listRuns(root, sessionPath).map(run => run.id)).toEqual(runs.slice(1).reverse().map(run => run.id))
  await service.shutdown()
})

it('holds a preparing start, closes admission, and rejects late dispatch after discovery', async () => {
  const h = await fixture()
  let enter!: () => void, finish!: (plan: VerificationPlan) => void
  const entered = new Promise<void>(resolve => { enter = resolve })
  const discovery = new Promise<VerificationPlan>(resolve => { finish = resolve })
  h.discover.mockImplementationOnce(() => { enter(); return discovery })
  const started = h.service.start(h.root).catch(error => error)
  await entered
  const shutdown = h.service.shutdown()
  expect(h.service.shutdown()).toBe(shutdown)
  let closed = false
  void shutdown.then(() => { closed = true })
  await Promise.resolve()
  expect(closed).toBe(false)
  await expect(h.service.start(h.root)).rejects.toThrow('关闭')
  finish(h.plan)
  expect(await started).toBeInstanceOf(Error)
  await shutdown
  expect(h.run).not.toHaveBeenCalled()
})

it('waits for the original command after cancellation and suppresses automatic repair', async () => {
  const h = await fixture()
  await h.service.setPolicy(h.root, { autoRepair: true })
  const repair = vi.fn(async () => null)
  h.service.setAutoRepairHandler(repair)
  let enter!: () => void, finish!: (result: CommandResult) => void
  const entered = new Promise<void>(resolve => { enter = resolve })
  const command = new Promise<CommandResult>(resolve => { finish = resolve })
  h.run.mockImplementationOnce(() => { enter(); return command })
  const started = await h.service.start(h.root)
  await entered
  const shutdown = h.service.shutdown()
  const joinedCancellation = h.service.cancel(started.id)
  let closed = false
  void shutdown.then(() => { closed = true })
  await Promise.resolve()
  expect(closed).toBe(false)
  finish({ cancelled: true, timedOut: false, durationMs: 1, closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } })
  await shutdown
  await expect(joinedCancellation).resolves.toMatchObject({ state: 'cancelled' })
  expect(h.cancel).toHaveBeenCalledOnce()
  expect(repair).not.toHaveBeenCalled()
})

it.each([true, false])('requires a local close receipt for an error result (receipt: %s)', async receipt => {
  const h = await fixture()
  h.run.mockResolvedValue({ cancelled: false, timedOut: false, durationMs: 1, spawnError: 'fixture error',
    ...(receipt ? { closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } } : {}) })
  const run = await h.service.start(h.root)
  if (receipt) {
    await h.service.waitForRun(run.id)
    await h.service.shutdown()
  } else {
    await expect(h.service.waitForRun(run.id)).rejects.toThrow('尚未确认')
    await expect(h.service.shutdown()).rejects.toThrow('尚未确认')
  }
})
