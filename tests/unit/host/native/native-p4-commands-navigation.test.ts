import { describe, expect, it, vi } from 'vitest'
import { createNativeP4CommandsDomain, executeNativeP4ComposerCommand } from '../../../../src/host/native/business/commands'
import { nativeP4CommandCatalog } from '../../../../src/shared/desktop-protocol/native-p4-commands'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

function setup() {
  let current = true
  const context: NativeBusinessContext = { ownerId: 7, intentRevision: 23,
    target: { cwd: '/project', sessionPath: '/sessions/A', sessionId: 'A', selectionRevision: 5 },
    assertCurrent() { if (!current) throw new Error('retired original selection') } }
  const ports = { captureExisting: vi.fn(() => null), prepareExisting: vi.fn(async () => null),
    executeDesktopCommand: vi.fn(async () => { throw new Error('unexpected runtime command') }) }
  return { context, ports, domain: createNativeP4CommandsDomain(ports), retire() { current = false } }
}
const routes = { settings: 'settings', model: 'models', thinking: 'thinking', login: 'auth', logout: 'auth',
  new: 'new-session', resume: 'sessions', clone: 'clone-session', fork: 'fork-session', trust: 'trust', quit: 'quit', debug: 'debug',
  plan: 'plan', yolo: 'yolo', verify: 'verify', stats: 'usage' }
describe('native core navigation receipts', () => {
  it.each(Object.entries(routes))('consumes /%s as exact original-owner metadata without touching SDK/auth/runtime', async (name, kind) => {
    const h = setup()
    const value = await executeNativeP4ComposerCommand(h.ports, h.domain, `/${name}`, h.context)
    expect(value).toMatchObject({ status: 'display', navigation: { kind, target: h.context.target, ownerId: 7, intentRevision: 23 } })
    expect(value).not.toHaveProperty('acceptedRunId')
    expect(value).not.toHaveProperty('usage')
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.prepareExisting).not.toHaveBeenCalled()
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('lists local transcript search without routing keywords to a runtime', async () => {
    const h = setup()
    const entry = nativeP4CommandCatalog().find(c => c.name === 'keyword')
    expect(entry?.availability).toBe('available')
    expect(await executeNativeP4ComposerCommand(h.ports, h.domain, '/keyword private search', h.context))
      .toEqual({ status: 'display', text: entry?.description })
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.prepareExisting).not.toHaveBeenCalled()
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('consumes /agents without advertising it, navigating or capturing a backend', async () => {
    const h = setup()
    expect(nativeP4CommandCatalog().some(c => c.name === 'agents')).toBe(false)
    for (const value of [await executeNativeP4ComposerCommand(h.ports, h.domain, '/AGENTS\nextra', h.context),
      await h.domain.execute('execute', { rawSlash: '/agents' }, h.context)]) {
      expect(value).toMatchObject({ status: 'unsupported' })
      expect(value).not.toHaveProperty('navigation')
    }
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.prepareExisting).not.toHaveBeenCalled()
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('preserves exact provider/model IDs and distinct auth intent without authenticating', async () => {
    const h = setup()
    expect(await h.domain.execute('execute', { rawSlash: '/model ExactProvider/CaseSensitive/Model-ID' }, h.context))
      .toMatchObject({ navigation: { kind: 'models', argument: 'ExactProvider/CaseSensitive/Model-ID' } })
    expect(await h.domain.execute('execute', { rawSlash: '/login ExactProvider' }, h.context))
      .toMatchObject({ navigation: { kind: 'auth', authIntent: 'login', argument: 'ExactProvider' } })
    expect(await h.domain.execute('execute', { rawSlash: '/logout ExactProvider' }, h.context))
      .toMatchObject({ navigation: { kind: 'auth', authIntent: 'logout', argument: 'ExactProvider' } })
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it.each(['/model a\nb', '/thinking high\u2028low', '/plan invalid', '/yolo invalid', '/new extra', '/clone other'])('rejects invalid navigation arguments %s while consuming the core', async rawSlash => {
    const h = setup()
    const value = await executeNativeP4ComposerCommand(h.ports, h.domain, rawSlash, h.context)
    expect(value).not.toBeNull()
    expect(value).not.toHaveProperty('navigation')
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('projects repeated same-parameter intents distinctly, preserving exact arguments', async () => {
    const h = setup()
    const first = await h.domain.execute('execute', { rawSlash: '/thinking high' }, h.context)
    const second = await h.domain.execute('execute', { rawSlash: '/thinking high' }, { ...h.context, intentRevision: 24 })
    expect(first).toMatchObject({ navigation: { argument: 'high', intentRevision: 23 } })
    expect(second).toMatchObject({ navigation: { argument: 'high', intentRevision: 24 } })
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('lists all native entries and requires confirmation before touching the runtime', async () => {
    const h = setup()
    for (const name of ['tree', 'fork', 'import', 'reload', 'share', 'bug', 'llama', 'scoped-models']) {
      expect(nativeP4CommandCatalog().find(c => c.name === name)?.availability).toBe('available')
    }
    for (const rawSlash of ['/tree leaf', '/import x.jsonl', '/reload', '/share', '/bug text', '/llama list', '/scoped-models next']) {
      expect(await h.domain.execute('execute', { rawSlash }, h.context)).toMatchObject({ status: 'unavailable' })
      expect(await executeNativeP4ComposerCommand(h.ports, h.domain, rawSlash, h.context)).toMatchObject({ status: 'unavailable' })
    }
    expect(h.ports.prepareExisting).not.toHaveBeenCalled()
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
    h.retire()
    await expect(h.domain.execute('execute', { rawSlash: '/settings' }, h.context)).rejects.toThrow('retired')
  })
  it('keeps clipboard unsupported before any existing-client execution when composition has no port', async () => {
    const h = setup()
    const domain = createNativeP4CommandsDomain({ ...h.ports, clipboardAvailable: false })
    expect(await domain.execute('list', {}, h.context)).toMatchObject({ commands: expect.arrayContaining([{ name: 'copy', description: expect.any(String), availability: 'unsupported' }]) })
    expect(await domain.execute('execute', { rawSlash: '/copy' }, h.context)).toMatchObject({ status: 'unsupported', text: '当前宿主未提供系统剪贴板端口。' })
    expect(h.ports.executeDesktopCommand).not.toHaveBeenCalled()
  })
})
