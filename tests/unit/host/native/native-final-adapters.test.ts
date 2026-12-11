import { describe, expect, it, vi } from 'vitest'
import { createNativeP4ModelsDomain, type NativeP4ModelsPorts } from '../../../../src/host/native/business/models'
import { createNativeP4CapabilitiesDomain } from '../../../../src/host/native/business/capabilities'
import { createNativePreferencesDomain } from '../../../../src/host/native/business/preferences'
import { nativeBusinessLane } from '../../../../src/host/native/business/registry'
import { publishNativeBusinessWrite, type NativeBusinessContext } from '../../../../src/host/native/business/types'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../../../src/shared/subagents'
import { parseQuestionWaitMetadata, QUESTION_TIMEOUT_MAX_MS, validateQuestionSettings } from '../../../../src/shared/question-settings'

const context = (): NativeBusinessContext => ({ target: null, ownerId: 1, intentRevision: 1, assertCurrent() {} })
function models() {
  const ports: NativeP4ModelsPorts = {
    captureExisting: vi.fn(() => null), readProviders: vi.fn(async () => []),
    readSubagentModels: vi.fn(async () => []), setProviderVisible: vi.fn(async () => {}),
    subagents: { get: vi.fn(async () => ({ ...DEFAULT_SUBAGENT_SETTINGS })) },
    setSubagentSettings: vi.fn(async patch => ({ ...DEFAULT_SUBAGENT_SETTINGS, ...patch }))
  }
  return { ports, domain: createNativeP4ModelsDomain(ports) }
}

describe('final business adapter outcomes (mock ports only)', () => {
  it('retains successful writes when only the follow-up projection fails', async () => {
    await expect(publishNativeBusinessWrite(() => { throw new Error('display retired') }))
      .resolves.toEqual({ operationCompleted: true })
    await expect(publishNativeBusinessWrite(() => ({ saved: true }))).resolves.toEqual({ saved: true })
  })
  it('separates read selections and conflicting settings stores', () => {
    const a = { cwd: '/a', sessionPath: null, sessionId: null, selectionRevision: 1 }
    const b = { ...a, cwd: '/b', selectionRevision: 2 }
    expect(nativeBusinessLane('models', 'snapshot', a)).not.toBe(nativeBusinessLane('models', 'snapshot', b))
    expect(nativeBusinessLane('capabilities', 'question.set', null)).not.toBe(nativeBusinessLane('capabilities', 'policy.set', a))
    expect(nativeBusinessLane('capabilities', 'policy.reset', a)).toBe(nativeBusinessLane('capabilities', 'trust.set', a))
  })
  it('preserves successful provider writes after retirement without a second directory preflight', async () => {
    const h = models(), ctx = context()
    vi.mocked(h.ports.setProviderVisible).mockImplementation(async () => { ctx.assertCurrent = () => { throw new Error('retired') } })
    await expect(h.domain.execute('setProviderVisible', { provider: 'custom/provider', visible: false }, ctx))
      .resolves.toEqual({ operationCompleted: true })
    expect(h.ports.setProviderVisible).toHaveBeenCalledTimes(1)
    expect(h.ports.readProviders).not.toHaveBeenCalled()
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
  })
  it('uses SDK results after a thinking write and keeps an actual setter rejection', async () => {
    const h = models(), ctx = { ...context(), target: { cwd: '/a', sessionPath: null, sessionId: null, selectionRevision: 1 } }
    const lease = { backendId: 'b', assertCurrent() {}, setModel: vi.fn(async () => {}),
      setThinking: vi.fn(async () => {}), read: vi.fn(async () => { throw new Error('post-set metadata unavailable') }) }
    vi.mocked(h.ports.captureExisting).mockReturnValue(lease)
    await expect(h.domain.execute('setThinking', { backendId: 'b', level: 'high' }, ctx)).resolves.toEqual({ operationCompleted: true })
    expect(lease.read).toHaveBeenCalledTimes(1)
    lease.setThinking.mockRejectedValueOnce(new Error('SDK rejected'))
    await expect(h.domain.execute('setThinking', { backendId: 'b', level: 'high' }, ctx)).rejects.toThrow('SDK rejected')
  })
  it('preserves a committed theme when its display reread fails', async () => {
    const setTheme = vi.fn(async () => {})
    const domain = createNativePreferencesDomain({ setTheme, display: { read: vi.fn(async () => { throw new Error('display read') }),
      patchPreferences: vi.fn(async () => { throw new Error('unused') }) }, captureExisting: () => null,
      about: { version: 'v', sdkVersion: 's', nodeVersion: 'n', profileDir: '/p', agentDir: '/a', releaseNotes: [] }, diagnostics: () => ({}) })
    await expect(domain.execute('theme.set', { themeId: 'plain-dark' }, context())).resolves.toEqual({ operationCompleted: true })
    expect(setTheme).toHaveBeenCalledTimes(1)
  })
  it('returns the Store receipt after question save even when publication retires', async () => {
    const ctx = context()
    const set = vi.fn(async () => { ctx.assertCurrent = () => { throw new Error('retired') }; return { timeoutMinutes: 300 } })
    const domain = createNativeP4CapabilitiesDomain({ bridge: {} as never, readPolicy: vi.fn(), questions: { get: vi.fn(), set } })
    await expect(domain.execute('question.set', { timeoutMinutes: 300 }, ctx)).resolves.toEqual({ timeoutMinutes: 300 })
    expect(set).toHaveBeenCalledTimes(1)
  })
  it('accepts question values beyond 300 and retains the actual timer range', () => {
    expect(validateQuestionSettings({ timeoutMinutes: 301 })).toEqual({ timeoutMinutes: 301 })
    const max = Math.floor(QUESTION_TIMEOUT_MAX_MS / 60_000)
    expect(validateQuestionSettings({ timeoutMinutes: max })).toEqual({ timeoutMinutes: max })
    expect(() => validateQuestionSettings({ timeoutMinutes: max + 1 })).toThrow('计时器')
    const metadata = { version: 1, nonce: 'n'.repeat(300), toolCallId: 't'.repeat(3000), phase: 'begin', timeoutMs: QUESTION_TIMEOUT_MAX_MS }
    expect(parseQuestionWaitMetadata([JSON.stringify(metadata)])).toEqual(metadata)
    expect(parseQuestionWaitMetadata([JSON.stringify({ ...metadata, timeoutMs: QUESTION_TIMEOUT_MAX_MS + 1 })])).toBeUndefined()
  })
})
