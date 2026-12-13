import { describe, expect, it, vi } from 'vitest'
import { createNativeP4CapabilitiesDomain, type NativeP4CapabilitiesPorts } from '../../../../src/host/native/business/capabilities'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

function fixture() {
  const trustInfo = { cwd: '/project', requiresTrust: true, decision: 'ask' as const, source: 'default' as const }
  const trust = { get: vi.fn().mockReturnValue(trustInfo), set: vi.fn().mockResolvedValue(trustInfo) }
  const questions = { get: vi.fn().mockResolvedValue({ timeoutMinutes: 10 }), set: vi.fn().mockResolvedValue({ timeoutMinutes: null }) }
  const ports: NativeP4CapabilitiesPorts = {
    bridge: { getCapabilitySettings: vi.fn().mockResolvedValue({}), updateCapabilitySettings: vi.fn().mockResolvedValue({}), setNativeToolPermissionPolicy: vi.fn() },
    readPolicy: vi.fn(), trust, questions,
  }
  let current = true
  const ctx: NativeBusinessContext = { ownerId: 1, intentRevision: 1, target: null, assertCurrent() { if (!current) throw new Error('retired') } }
  return { domain: createNativeP4CapabilitiesDomain(ports), trust, questions, ctx, retire() { current = false } }
}

describe('capability settings page reads', () => {
  it('reads and saves global questions without a selected session', async () => {
    const f = fixture()
    await expect(f.domain.execute('question.get', {}, f.ctx)).resolves.toEqual({ timeoutMinutes: 10 })
    await expect(f.domain.execute('question.set', { timeoutMinutes: null }, f.ctx)).resolves.toEqual({ timeoutMinutes: null })
    expect(f.questions.set).toHaveBeenCalledOnce()
    expect(f.trust.get).not.toHaveBeenCalled()
    expect(() => f.domain.execute('policy.get', {}, f.ctx)).toThrow('exact-target-required')
  })
  it('uses exact cwd and three explicit trust actions under the original guard', async () => {
    const f = fixture()
    const ctx: NativeBusinessContext = { ...f.ctx, target: { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 } }
    await f.domain.execute('trust.get', {}, ctx)
    expect(f.trust.get).toHaveBeenCalledWith('/project')
    for (const trusted of [true, false, null]) {
      await f.domain.execute('trust.set', { trusted }, ctx)
      const call = f.trust.set.mock.lastCall!
      expect(call.slice(0, 2)).toEqual(['/project', trusted])
      expect(typeof call[2]).toBe('function')
    }
    const guard = f.trust.set.mock.lastCall![2] as () => void
    f.retire()
    expect(guard).toThrow('retired')
  })
  it('rejects trust accessors without evaluating them', () => {
    const f = fixture(), getter = vi.fn(() => true)
    expect(() => f.domain.execute('trust.set', Object.defineProperty({}, 'trusted', { get: getter, enumerable: true }), f.ctx)).toThrow()
    expect(getter).not.toHaveBeenCalled()
  })
})
