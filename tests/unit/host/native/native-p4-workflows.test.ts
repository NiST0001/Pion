import { describe, expect, it, vi } from 'vitest'
import { createNativeP4WorkflowsDomain, type NativeP4WorkflowsContext, type NativeP4WorkflowsPorts } from '../../../../src/host/native/business/workflows'
import { parseNativeP4WorkflowArgs } from '../../../../src/shared/desktop-protocol/native-p4-workflows'
import type { VerificationRun } from '../../../../src/shared/operations'
import type { WorkflowSnapshot } from '../../../../src/shared/workflows'

const cwd = '/isolated/project'
const run: VerificationRun = { id: 'v1', cwd, state: 'failed', createdAt: 1, revision: 7, steps: [], selectedKinds: ['test'], repairAttempt: 0, error: 'original failure' }
const workflow: WorkflowSnapshot = { version: 1, id: 'w1', cwd, state: 'awaiting_start', createdAt: 1, updatedAt: 1, revision: 4, goal: 'explicit goal', workers: [], worktrees: {}, repairAttempts: 0, maxRepairAttempts: 0 }
function setup() {
  const verification = {
    discover: vi.fn(async () => ({ cwd, discoveredAt: 1, steps: [], warnings: [] })),
    listRuns: vi.fn(() => [structuredClone(run)]),
    start: vi.fn(async () => structuredClone(run)), cancel: vi.fn(async () => structuredClone(run))
  }
  const workflows = {
    list: vi.fn(() => [structuredClone(workflow)]), get: vi.fn(() => structuredClone(workflow)),
    create: vi.fn(async () => structuredClone(workflow)), start: vi.fn(async () => structuredClone(workflow)), cancel: vi.fn(async () => structuredClone(workflow)),
    cleanup: vi.fn(async () => structuredClone(workflow))
  }
  const ports: NativeP4WorkflowsPorts = { verification, workflows, assertTrusted: vi.fn(), assertMutationReady: vi.fn() }
  const context: NativeP4WorkflowsContext = { target: { cwd }, intentRevision: 1, assertCurrent: vi.fn() }
  return { verification, workflows, ports, context, domain: createNativeP4WorkflowsDomain(ports) }
}
const start = { confirmedCwd: cwd, kinds: ['test'] }
const cancel = { id: 'v1', expectedRevision: 7, confirmedCwd: cwd, confirmedTargetId: 'v1' }

describe('native P4 original workflow transition wiring (source regression; execution pending)', () => {
  const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
  function transitions(source: WorkflowSnapshot) {
    const s = setup()
    s.workflows.get.mockReturnValue(source)
    const methods = {
      approvePlan: vi.fn(async (_id: string) => source), repair: vi.fn(async (_id: string) => source),
      waiveTests: vi.fn(async (_id: string) => source), resume: vi.fn(async (_id: string) => source), merge: vi.fn(async (_id: string) => source)
    }
    Object.assign(s.workflows, methods)
    return { ...s, methods }
  }
  it('approves only the exact current frozen plan and revision', async () => {
    const s = transitions({ ...workflow, state: 'awaiting_plan', plan: 'frozen original plan' })
    await expect(s.domain.request('workflow.approvePlan', { ...args, expectedPlan: 'old plan' }, s.context)).rejects.toThrow('frozen')
    await expect(s.domain.request('workflow.approvePlan', { ...args, expectedRevision: 3, expectedPlan: 'frozen original plan' }, s.context)).rejects.toThrow('revision')
    await s.domain.request('workflow.approvePlan', { ...args, expectedPlan: 'frozen original plan' }, s.context)
    expect(s.methods.approvePlan).toHaveBeenCalledExactlyOnceWith('w1')
    expect(s.ports.withCleanupMutation).toBeUndefined()
  })
  it('retains transition Promise while cancel joins independently and original lifecycle rejects later workers', async () => {
    const source = { ...workflow, state: 'interrupted' as const }
    const s = transitions(source)
    let finish!: (value: WorkflowSnapshot) => void
    s.methods.resume.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = s.domain.request('workflow.resume', args, s.context)
    await s.domain.request('workflow.cancel', args, s.context)
    await expect(s.domain.request('workflow.resume', args, s.context)).rejects.toThrow('pending')
    finish(source); await pending
    s.ports.assertMutationReady = () => { throw new Error('actual worker close unknown') }
    await expect(s.domain.request('workflow.resume', args, s.context)).rejects.toThrow('actual worker')
  })
  it('enforces repair caps and returns the original explicit waiver without synthesizing test success', async () => {
    const s = transitions({ ...workflow, state: 'blocked', blockedReason: 'no-verification', plan: 'plan', worktrees: { implementer: '/candidate' }, verification: { state: 'waived', summary: 'original human waiver' } })
    await expect(s.domain.request('workflow.repair', args, s.context)).rejects.toThrow('repair')
    const payload = await s.domain.request('workflow.waiveTests', args, s.context)
    expect(payload).toMatchObject({ workflow: { verification: { state: 'waived' } } })
    expect(s.methods.waiveTests).toHaveBeenCalledExactlyOnceWith('w1')
    s.workflows.get.mockReturnValue({ ...workflow, state: 'blocked', blockedReason: 'worker', plan: 'plan', worktrees: { implementer: '/candidate' }, maxRepairAttempts: 1 })
    await s.domain.request('workflow.repair', args, s.context)
    expect(s.methods.repair).toHaveBeenCalledExactlyOnceWith('w1')
  })
  it('rechecks exact merge source inside the host Git transaction and preserves original failure', async () => {
    const source: WorkflowSnapshot = { ...workflow, state: 'awaiting_merge', baseOid: 'base', candidateOid: 'candidate', targetBranch: 'main', candidateBranch: 'candidate-branch', review: { verdict: 'pass', summary: 'review', reviewedAt: 1 }, verification: { state: 'waived', summary: 'human waiver' } }
    const s = transitions(source)
    const merge = { ...args, expectedBaseOid: 'base', expectedCandidateOid: 'candidate', expectedTargetBranch: 'main', expectedCandidateBranch: 'candidate-branch' }
    await expect(s.domain.request('workflow.merge', merge, s.context)).rejects.toThrow('unsupported')
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); s.workflows.get.mockReturnValue({ ...source, candidateOid: 'changed' }); return execute() }
    await expect(s.domain.request('workflow.merge', merge, s.context)).rejects.toThrow('merge source')
    expect(s.methods.merge).not.toHaveBeenCalled()
    s.workflows.get.mockReturnValue(source)
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    s.methods.merge.mockResolvedValueOnce({ ...source, state: 'failed', error: 'original Git/stdio error' })
    expect(await s.domain.request('workflow.merge', merge, s.context)).toMatchObject({ workflow: { state: 'failed', error: 'original Git/stdio error' } })
    expect(s.methods.merge).toHaveBeenCalledExactlyOnceWith('w1')
  })
  it('strictly requires operation-specific confirmation and rejects hidden fields', () => {
    for (const op of ['approvePlan', 'repair', 'waiveTests', 'resume', 'merge']) {
      expect(() => parseNativeP4WorkflowArgs(`workflow.${op}`, { ...args, confirmedTargetId: 'other' })).toThrow()
      expect(() => parseNativeP4WorkflowArgs(`workflow.${op}`, { ...args, bypass: true })).toThrow()
    }
    expect(() => parseNativeP4WorkflowArgs('workflow.approvePlan', args)).toThrow('plan')
    expect(() => parseNativeP4WorkflowArgs('workflow.merge', args)).toThrow('merge source')
  })
})

describe('native P4 workflows domain (mock source regression)', () => {
  it('keeps metadata inert and returns original failed records', async () => {
    const s = setup()
    await s.domain.request('verification.discover', {}, s.context)
    expect(await s.domain.request('verification.list', {}, s.context)).toEqual({ runs: [run] })
    await s.domain.request('workflow.list', {}, s.context)
    await s.domain.request('workflow.detail', { id: 'w1', expectedRevision: 4 }, s.context)
    expect(s.verification.start).not.toHaveBeenCalled()
    expect(s.workflows.start).not.toHaveBeenCalled()
    expect(s.workflows.create).not.toHaveBeenCalled()
    expect(s.ports.assertTrusted).not.toHaveBeenCalled()
  })
  it('rejects absent wiring and trust before execution', async () => {
    const s = setup()
    await expect(createNativeP4WorkflowsDomain({}).request('verification.list', {}, s.context)).rejects.toThrow('unsupported')
    await expect(createNativeP4WorkflowsDomain({ verification: s.verification }).request('verification.start', start, s.context)).rejects.toThrow('unsupported')
    s.ports.assertTrusted = () => { throw new Error('untrusted') }
    await expect(s.domain.request('verification.start', start, s.context)).rejects.toThrow('untrusted')
    expect(s.verification.start).not.toHaveBeenCalled()
  })
  it('requires explicit cwd, target, source revision and selected kinds', async () => {
    const s = setup()
    for (const args of [{}, { ...start, confirmedCwd: '/other' }, { ...start, kinds: [] }]) {
      await expect(s.domain.request('verification.start', args, s.context)).rejects.toThrow()
    }
    for (const args of [{ ...cancel, expectedRevision: 6 }, { ...cancel, confirmedTargetId: 'other' }]) {
      await expect(s.domain.request('verification.cancel', args, s.context)).rejects.toThrow()
    }
    expect(s.verification.start).not.toHaveBeenCalled()
    expect(s.verification.cancel).not.toHaveBeenCalled()
  })
  it('uses original APIs only after confirmed intent', async () => {
    const s = setup()
    await s.domain.request('verification.start', start, s.context)
    expect(s.verification.start).toHaveBeenCalledWith(cwd, { kinds: ['test'], sessionPath: undefined })
    await s.domain.request('workflow.create', { confirmedCwd: cwd, goal: 'new goal' }, s.context)
    expect(s.workflows.create).toHaveBeenCalledWith({ cwd, goal: 'new goal' })
    expect(s.workflows.start).not.toHaveBeenCalled()
    await s.domain.request('workflow.start', { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }, s.context)
    expect(s.workflows.start).toHaveBeenCalledWith('w1')
  })
  it('retains the actual Promise slot during retirement and cancellation', async () => {
    const s = setup()
    let finish!: (value: VerificationRun) => void
    let current = true
    s.context.assertCurrent = () => { if (!current) throw new Error('retired') }
    s.verification.start.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = s.domain.request('verification.start', start, s.context)
    await expect(s.domain.request('verification.start', start, s.context)).rejects.toThrow('pending')
    await s.domain.request('verification.cancel', cancel, s.context)
    await expect(s.domain.request('verification.start', start, s.context)).rejects.toThrow('pending')
    current = false
    finish(run)
    await expect(pending).rejects.toThrow('retired')
  })
  it('defers process/stdio unknown isolation to the original lifecycle guard after RPC returns', async () => {
    const s = setup()
    await s.domain.request('verification.cancel', cancel, s.context)
    s.ports.assertMutationReady = () => { throw new Error('process close unknown') }
    await expect(s.domain.request('verification.start', start, s.context)).rejects.toThrow('process close unknown')
    expect(s.verification.start).not.toHaveBeenCalled()
    expect(await s.domain.request('verification.list', {}, s.context)).toEqual({ runs: [run] })
  })
  it('exposes cleanup only with the original service and a host-owned transaction', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
    expect(await s.domain.request('workflow.detail', { id: 'w1', expectedRevision: 4 }, s.context)).toMatchObject({ cleanupAvailable: false })
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('unsupported')
    expect(s.workflows.cleanup).not.toHaveBeenCalled()
    s.ports.withCleanupMutation = vi.fn(async (_cwd, guard, execute) => { guard(); return execute() })
    expect(await s.domain.request('workflow.cleanup', args, s.context)).toMatchObject({ workflow, cleanupAvailable: true })
    expect(s.workflows.cleanup).toHaveBeenCalledWith('w1')
    expect(s.workflows.start).not.toHaveBeenCalled()
    expect(() => parseNativeP4WorkflowArgs('workflow.rebuild', args)).toThrow('unsupported')
  })
  it('requires exact cleanup confirmation and rechecks source after transaction acquisition', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    for (const invalid of [{ ...args, expectedRevision: 3 }, { ...args, confirmedCwd: '/other' }, { ...args, confirmedTargetId: 'other' }]) {
      await expect(s.domain.request('workflow.cleanup', invalid, s.context)).rejects.toThrow()
    }
    s.ports.withCleanupMutation = async (_cwd, _guard, execute) => {
      s.workflows.get.mockReturnValue({ ...workflow, revision: 5 })
      return execute()
    }
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('Stale workflow')
    expect(s.workflows.cleanup).not.toHaveBeenCalled()
  })
  it('retains cleanup mutation while cancel joins its own slot, and publishes original partial failure', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    let finish!: (value: WorkflowSnapshot) => void
    s.workflows.cleanup.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = s.domain.request('workflow.cleanup', args, s.context)
    await expect(s.domain.request('workflow.start', args, s.context)).rejects.toThrow('pending')
    await s.domain.request('workflow.cancel', args, s.context)
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('pending')
    const partial = { ...workflow, revision: 5, worktrees: { reviewer: '/retained/reviewer' }, error: 'original cleanup failure: detached commit retained' }
    finish(partial)
    expect(await pending).toEqual({ workflow: partial, cleanupAvailable: true, recreateAvailable: false })
    expect(s.workflows.cleanup).toHaveBeenCalledTimes(1)
  })
  it('rejects retired cleanup publication without releasing an unresolved original transaction', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
    let finish!: (value: WorkflowSnapshot) => void
    let current = true
    s.context.assertCurrent = () => { if (!current) throw new Error('retired') }
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    s.workflows.cleanup.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const pending = s.domain.request('workflow.cleanup', args, s.context)
    current = false
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('retired')
    current = true
    await expect(s.domain.request('workflow.start', args, s.context)).rejects.toThrow('pending')
    s.domain.retire()
    finish(workflow)
    await expect(pending).rejects.toThrow('retired')
  })
  it('rejects cleanup without the original method and denies execution when original readiness is unknown', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    const { cleanup: _cleanup, ...withoutCleanup } = s.workflows
    s.ports.workflows = withoutCleanup
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('unsupported')
    s.ports.workflows = s.workflows
    s.ports.assertMutationReady = () => { throw new Error('worker stdio close unknown') }
    await expect(s.domain.request('workflow.cleanup', args, s.context)).rejects.toThrow('close unknown')
    expect(s.workflows.cleanup).not.toHaveBeenCalled()
  })
  it('requires confirmed receipt-only role recreation and keeps the original lifecycle Promise pending', async () => {
    const s = setup()
    const args = { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1', role: 'reviewer', confirmedRole: 'reviewer' }
    let finish!: (value: WorkflowSnapshot) => void
    const recreate = vi.fn((_id: string, _role: 'reviewer' | 'tester', _revision: number) => new Promise<WorkflowSnapshot>(resolve => { finish = resolve }))
    s.ports.workflows = { ...s.workflows, recreateRoleFromReceipt: recreate }
    await expect(s.domain.request('workflow.recreateRole', args, s.context)).rejects.toThrow('unsupported')
    s.ports.withCleanupMutation = async (_cwd, guard, execute) => { guard(); return execute() }
    for (const invalid of [{ ...args, role: 'implementer' }, { ...args, confirmedRole: 'tester' }, { ...args, expectedRevision: 3 }, { ...args, path: '/user/path' }, { ...args, oid: 'a'.repeat(40) }]) {
      await expect(s.domain.request('workflow.recreateRole', invalid, s.context)).rejects.toThrow()
    }
    expect(recreate).not.toHaveBeenCalled()
    const pending = s.domain.request('workflow.recreateRole', args, s.context)
    expect(recreate).toHaveBeenCalledWith('w1', 'reviewer', 4)
    await expect(s.domain.request('workflow.cleanup', { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1' }, s.context)).rejects.toThrow('pending')
    s.domain.retire()
    finish(workflow)
    await expect(pending).rejects.toThrow('retired')
    expect(s.workflows.start).not.toHaveBeenCalled()
  })
  it('rejects role source replacement during lifecycle lane acquisition', async () => {
    const s = setup()
    const recreate = vi.fn(async () => workflow)
    s.ports.workflows = { ...s.workflows, recreateRoleFromReceipt: recreate }
    s.ports.withCleanupMutation = async (_cwd, _guard, execute) => {
      s.workflows.get.mockReturnValue({ ...workflow, revision: 5 })
      return execute()
    }
    await expect(s.domain.request('workflow.recreateRole', { id: 'w1', expectedRevision: 4, confirmedCwd: cwd, confirmedTargetId: 'w1', role: 'tester', confirmedRole: 'tester' }, s.context)).rejects.toThrow('Stale workflow')
    expect(recreate).not.toHaveBeenCalled()
  })
  it('rejects accessors and unknown options without evaluating accessors', () => {
    const getter = vi.fn(() => cwd)
    expect(() => parseNativeP4WorkflowArgs('verification.start', { get confirmedCwd() { return getter() }, kinds: ['test'] })).toThrow()
    expect(getter).not.toHaveBeenCalled()
    expect(() => parseNativeP4WorkflowArgs('verification.start', { ...start, autoRepair: true })).toThrow()
  })
})
