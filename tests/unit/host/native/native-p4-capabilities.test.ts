import { describe, expect, it, vi } from 'vitest'
import { createNativeP4CapabilitiesDomain, type NativeP4CapabilitiesPorts } from '../../../../src/host/native/business/capabilities'
import { parseNativeP4CapabilityArgs as parse } from '../../../../src/shared/desktop-protocol/native-p4-capabilities'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
const catalogue = 'a'.repeat(64)
const target = { cwd: '/worktree', sessionPath: '/session.jsonl', sessionId: 'sdk-id', selectionRevision: 3 }
const policy = { cwd: '/worktree', policyRoot: '/policy-owner', source: 'inherited' as const, sourceCwd: '/policy-owner', revision: catalogue,
  rules: { read: 'deny', write: 'ask', shell: 'deny', network: 'ask', external: 'deny' } as const }
function harness() {
  const readPolicy = vi.fn().mockResolvedValue(policy)
  const bridge: NativeP4CapabilitiesPorts['bridge'] = {
    getCapabilitySettings: vi.fn().mockResolvedValue({ revision: 8, catalogueRevision: catalogue, items: [], application: { state: 'pending', requestedRevision: 8, appliedRevision: 7 } }),
    updateCapabilitySettings: vi.fn().mockResolvedValue({ revision: 9 }),
    setNativeToolPermissionPolicy: vi.fn().mockResolvedValue(policy)
  }
  const questions = { get: vi.fn().mockResolvedValue({ timeoutMinutes: 10 }), set: vi.fn().mockResolvedValue({ timeoutMinutes: null }) }
  let current = true
  const ctx: NativeBusinessContext = { target, ownerId: 17, intentRevision: 5, assertCurrent() { if (!current) throw new Error('stale-owner') } }
  return { bridge, readPolicy, questions, ctx, domain: createNativeP4CapabilitiesDomain({ bridge, readPolicy, questions }), retireSelection() { current = false } }
}
describe('native P4 capabilities domain (source-first)', () => {
  it('strictly rejects unknown fields, accessors, aliases, malformed changes and approval payloads', () => {
    for (const [op, args] of [
      ['snapshot', { cwd: '/override' }], ['policy.get', { target }], ['unknown', {}],
      ['policy.set', { rules: { read: 'allow-once' } }], ['policy.set', { rules: {} }],
      ['policy.set', { rules: { read: 'allow' }, canRemember: false }],
      ['question.set', { timeoutMinutes: 35_792 }], ['question.set', { timeoutMinutes: 0 }],
      ['yolo.set', { enabled: 1 }], ['plan.set', { mode: 'plan' }],
      ['plan.set', { enabled: true }], ['yolo.set', { enabled: true, confirmed: true }],
      ['plan.set', { expectedBackendId: '', enabled: true }],
      ['subagents.set', { expectedBackendId: 'backend-A', enabled: true, confirmed: true }],
      ['plan.set', { expectedBackendId: 'backend\nA', enabled: true }],
      ['update', { expectedRevision: 1, catalogueRevision: 'x', change: { type: 'toggle', id: 'subagent:oneiron_subagents', enabled: true } }],
      ['update', { expectedRevision: 1, catalogueRevision: 'x', change: { type: 'preset', preset: 'minimal', enabled: true } }]
    ] as [string, unknown][]) expect(() => parse(op, args)).toThrow()
    expect(parse('question.set', { timeoutMinutes: 301 })).toEqual({ timeoutMinutes: 301 })
    expect(parse('plan.set', { expectedBackendId: 'x'.repeat(257), enabled: true })).toHaveProperty('enabled', true)
    const getter = vi.fn(() => true)
    expect(() => parse('yolo.set', Object.defineProperty({}, 'enabled', { get: getter, enumerable: true }))).toThrow()
    expect(getter).not.toHaveBeenCalled()
  })
  it('reads only existing bridge catalogue and returns real desired/application fields unchanged', async () => {
    const h = harness()
    expect(await h.domain.execute('snapshot', {}, h.ctx)).toMatchObject({ revision: 8, catalogueRevision: catalogue, application: { state: 'pending', appliedRevision: 7 } })
    expect(h.bridge.getCapabilitySettings).toHaveBeenCalledWith('/worktree', expect.any(Function))
    expect(h.bridge.updateCapabilitySettings).not.toHaveBeenCalled()
  })
  it('forwards one-shot presets and exact revision/catalogue without retaining a mode', async () => {
    const h = harness()
    const args = { expectedRevision: 8, catalogueRevision: catalogue, change: { type: 'preset', preset: 'no-skills' } }
    await h.domain.execute('update', args, h.ctx)
    expect(h.bridge.updateCapabilitySettings).toHaveBeenCalledExactlyOnceWith({ ...args, cwd: '/worktree' }, expect.any(Function))
  })
  it('keeps policy ownership and inherited categories in the real Store, reset uses null', async () => {
    const h = harness()
    expect(await h.domain.execute('policy.get', {}, h.ctx)).toEqual(policy)
    expect(h.readPolicy).toHaveBeenCalledWith('/worktree', expect.any(Function))
    await h.domain.execute('policy.set', { expectedRevision: catalogue, rules: { write: 'ask' } }, h.ctx)
    expect(h.bridge.setNativeToolPermissionPolicy).toHaveBeenLastCalledWith('/worktree', { write: 'ask' }, catalogue, expect.any(Function))
    expect(() => parse('policy.reset', {})).toThrow()
    await h.domain.execute('policy.reset', { expectedRevision: catalogue }, h.ctx)
    expect(h.bridge.setNativeToolPermissionPolicy).toHaveBeenLastCalledWith('/worktree', null, catalogue, expect.any(Function))
  })
  it.each(['policy.set', 'policy.reset'])('forwards captured selection and owner guards to %s publication', async operation => {
    const h = harness()
    let incarnation = 1
    const captured = incarnation
    const ctx = { ...h.ctx, assertCurrent() { if (incarnation !== captured) throw new Error('stale-incarnation') } }
    await h.domain.execute(operation, { expectedRevision: catalogue, ...(operation === 'policy.set' ? { rules: { write: 'deny' } } : {}) }, ctx)
    const check = vi.mocked(h.bridge.setNativeToolPermissionPolicy).mock.calls[0][3]
    expect(() => check()).not.toThrow()
    incarnation++ // A -> B -> A retains the target value, with a retired incarnation.
    expect(() => check()).toThrow('stale-incarnation')
    h.domain.retire?.()
    expect(() => check()).toThrow('owner-retired')
  })
  it('explicitly reports unsupported mode setters without invoking generic active SDK setters', async () => {
    const h = harness()
    for (const op of ['yolo.set', 'plan.set']) expect(await h.domain.execute(op, { expectedBackendId: 'backend-A', enabled: true, ...(op === 'yolo.set' ? { confirmed: true } : {}) }, h.ctx)).toMatchObject({ supported: false, reason: 'existing-backend-unavailable' })
    expect(h.bridge.getCapabilitySettings).not.toHaveBeenCalled()
  })
  it('uses the exact injected mode lease and retains its real pending on selection retirement', async () => {
    const h = harness(), wait = deferred<void>()
    const mode = { backendId: 'backend-A', mode: 'build' as const, yolo: false, active: true }
    const lease = { assertCurrent: vi.fn(), read: vi.fn(() => mode), setPlan: vi.fn(() => wait.promise), setYolo: vi.fn(async () => {}) }
    const captureModeControl = vi.fn(() => lease)
    const domain = createNativeP4CapabilitiesDomain({ bridge: h.bridge, readPolicy: h.readPolicy, captureModeControl })
    expect(await domain.execute('mode.get', {}, h.ctx)).toEqual(mode)
    const pending = domain.execute('plan.set', { expectedBackendId: 'backend-A', enabled: true }, h.ctx)
    expect(captureModeControl).toHaveBeenCalledWith(h.ctx)
    expect(lease.setPlan).toHaveBeenCalledExactlyOnceWith(true)
    expect(() => domain.execute('yolo.set', { expectedBackendId: 'backend-A', enabled: true, confirmed: true }, h.ctx)).toThrow('pending')
    h.retireSelection()
    wait.resolve()
    await expect(pending).resolves.toEqual({ operationCompleted: true })
    expect(lease.setYolo).not.toHaveBeenCalled()
  })
  it.each(['plan.set', 'yolo.set', 'subagents.set'])('requires the real current backend for %s, including same-target restarts and fake IDs', async operation => {
    const h = harness()
    let backendId = 'backend-A'
    const lease = { assertCurrent: vi.fn(), read: vi.fn(() => ({ backendId, mode: 'build' as const, yolo: false, active: true })),
      setPlan: vi.fn(async () => {}), setYolo: vi.fn(async () => {}), setSubagents: vi.fn(async () => {}) }
    const captureModeControl = vi.fn(() => lease)
    const domain = createNativeP4CapabilitiesDomain({ bridge: h.bridge, readPolicy: h.readPolicy, captureModeControl })
    const snapshot = await domain.execute('mode.get', {}, h.ctx) as { backendId: string }
    const args = { expectedBackendId: snapshot.backendId, enabled: false }
    backendId = 'backend-restarted'
    await expect(domain.execute(operation, args, h.ctx)).rejects.toThrow('backend-mismatch')
    for (const expectedBackendId of ['fake', target.sessionId, target.sessionPath, target.cwd]) {
      await expect(domain.execute(operation, { ...args, expectedBackendId }, h.ctx)).rejects.toThrow('backend-mismatch')
    }
    expect(lease.setPlan).not.toHaveBeenCalled(); expect(lease.setYolo).not.toHaveBeenCalled()
    await expect(domain.execute(operation, { ...args, expectedBackendId: backendId }, h.ctx)).resolves.toMatchObject({ backendId })
    expect(operation === 'plan.set' ? lease.setPlan : operation === 'subagents.set' ? lease.setSubagents : lease.setYolo).toHaveBeenCalledExactlyOnceWith(false)
  })
  it('rejects selection ABA and inactive metadata without invoking mutation', async () => {
    const h = harness()
    let incarnation = 1
    const captured = incarnation
    const ctx = { ...h.ctx, assertCurrent() { if (incarnation !== captured) throw new Error('stale-incarnation') } }
    const lease = { assertCurrent: vi.fn(), read: vi.fn(() => ({ backendId: 'backend-A', mode: null, yolo: false, active: false })),
      setPlan: vi.fn(async () => {}), setYolo: vi.fn(async () => {}) }
    const domain = createNativeP4CapabilitiesDomain({ bridge: h.bridge, readPolicy: h.readPolicy, captureModeControl: () => lease })
    const args = { expectedBackendId: 'backend-A', enabled: true }
    await expect(domain.execute('plan.set', args, ctx)).rejects.toThrow('inactive')
    incarnation += 2
    expect(() => domain.execute('plan.set', args, ctx)).toThrow('stale-incarnation')
    expect(lease.setPlan).not.toHaveBeenCalled(); expect(lease.setYolo).not.toHaveBeenCalled()
  })
  it('rechecks actual backend identity after real mutation settlement', async () => {
    const h = harness(), wait = deferred<void>()
    let backendId = 'backend-A'
    const lease = { assertCurrent: vi.fn(), read: () => ({ backendId, mode: null, yolo: false, active: true }),
      setPlan: vi.fn(() => wait.promise), setYolo: vi.fn(async () => {}) }
    const domain = createNativeP4CapabilitiesDomain({ bridge: h.bridge, readPolicy: h.readPolicy, captureModeControl: () => lease })
    const pending = domain.execute('plan.set', { expectedBackendId: backendId, enabled: true }, h.ctx)
    backendId = 'backend-restarted'; wait.resolve()
    await expect(pending).resolves.toEqual({ operationCompleted: true })
  })
  it('fences every completed await and retains real mutation pending across scope retirement', async () => {
    const h = harness(); const wait = deferred<typeof policy>()
    vi.mocked(h.bridge.setNativeToolPermissionPolicy).mockReturnValue(wait.promise)
    const first = h.domain.execute('policy.set', { expectedRevision: catalogue, rules: { read: 'deny' } }, h.ctx)
    expect(() => h.domain.execute('policy.reset', { expectedRevision: catalogue }, h.ctx)).toThrow('operation-pending')
    h.retireSelection()
    wait.resolve(policy)
    await expect(first).resolves.toEqual(policy)
  })
  it('passes question write guard to existing Store and keeps project policies scoped', async () => {
    const h = harness()
    await h.domain.execute('question.set', { timeoutMinutes: null }, h.ctx)
    expect(h.questions.set).toHaveBeenCalledWith({ timeoutMinutes: null }, expect.any(Function))
    expect(() => h.domain.execute('policy.get', {}, { ...h.ctx, target: null })).toThrow('exact-target-required')
  })
  it('shutdown waits original operations while retire closes admission', async () => {
    const h = harness(); const wait = deferred<Awaited<ReturnType<typeof h.bridge.getCapabilitySettings>>>()
    vi.mocked(h.bridge.getCapabilitySettings).mockReturnValue(wait.promise)
    const reading = h.domain.execute('snapshot', {}, h.ctx)
    const settled = Promise.resolve(reading).catch(error => error.message)
    h.domain.retire?.()
    let drained = false
    const closing = h.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    expect(() => h.domain.execute('snapshot', {}, h.ctx)).toThrow('owner-retired')
    wait.resolve({ revision: 0, catalogueRevision: 'a', items: [], notices: [], application: { state: 'no-backend', requestedRevision: 0, pendingBackends: 0 } })
    expect(await settled).toBe('owner-retired')
    await closing
  })
})
