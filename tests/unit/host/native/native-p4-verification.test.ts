import { describe, expect, it, vi } from 'vitest'
import { createNativeP4VerificationDomain, type NativeP4VerificationContext, type NativeP4VerificationPorts } from '../../../../src/host/native/business/verification'
import { parseNativeP4VerificationArgs } from '../../../../src/shared/desktop-protocol/native-p4-verification'
import type { VerificationRun } from '../../../../src/shared/operations'

const cwd = '/isolated/project'
const run: VerificationRun = { id: 'v1', cwd, state: 'failed', createdAt: 1, revision: 7, steps: [], selectedKinds: ['test'], repairAttempt: 0, error: 'original failure' }
function setup() {
  const verification = {
    discover: vi.fn(async () => ({ cwd, discoveredAt: 1, steps: [], warnings: [] })),
    listRuns: vi.fn(() => [structuredClone(run)]),
    start: vi.fn(async () => structuredClone(run)), cancel: vi.fn(async () => structuredClone(run))
  }
  const ports: NativeP4VerificationPorts = { verification, assertTrusted: vi.fn(), assertMutationReady: vi.fn() }
  const context: NativeP4VerificationContext = { target: { cwd }, intentRevision: 1, assertCurrent: vi.fn() }
  return { verification, ports, context, domain: createNativeP4VerificationDomain(ports) }
}
const start = { confirmedCwd: cwd, kinds: ['test'] }
const cancel = { id: 'v1', expectedRevision: 7, confirmedCwd: cwd, confirmedTargetId: 'v1' }
describe('native P4 verification domain (mock source regression)', () => {
  it('keeps metadata inert and returns original failed records', async () => {
    const s = setup()
    await s.domain.request('verification.discover', {}, s.context)
    expect(await s.domain.request('verification.list', {}, s.context)).toEqual({ runs: [run] })
    expect(s.verification.start).not.toHaveBeenCalled()
    expect(s.ports.assertTrusted).not.toHaveBeenCalled()
  })
  it('rejects absent wiring and trust before execution', async () => {
    const s = setup()
    await expect(createNativeP4VerificationDomain({}).request('verification.list', {}, s.context)).rejects.toThrow('unsupported')
    await expect(createNativeP4VerificationDomain({ verification: s.verification }).request('verification.start', start, s.context)).rejects.toThrow('unsupported')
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
    expect(s.verification.start).toHaveBeenCalledWith(cwd, { kinds: ['test'], sessionPath: undefined }, undefined, expect.any(Function))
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
    await expect(pending).resolves.toEqual({ operationCompleted: true })
  })
  it('defers process/stdio unknown isolation to the original lifecycle guard after RPC returns', async () => {
    const s = setup()
    await s.domain.request('verification.cancel', cancel, s.context)
    s.ports.assertMutationReady = () => { throw new Error('process close unknown') }
    await expect(s.domain.request('verification.start', start, s.context)).rejects.toThrow('process close unknown')
    expect(s.verification.start).not.toHaveBeenCalled()
    expect(await s.domain.request('verification.list', {}, s.context)).toEqual({ runs: [run] })
  })
  it('rejects accessors and unknown options without evaluating accessors', () => {
    const getter = vi.fn(() => cwd)
    expect(() => parseNativeP4VerificationArgs('verification.start', { get confirmedCwd() { return getter() }, kinds: ['test'] })).toThrow()
    expect(getter).not.toHaveBeenCalled()
    expect(() => parseNativeP4VerificationArgs('verification.start', { ...start, autoRepair: true })).toThrow()
  })
})
