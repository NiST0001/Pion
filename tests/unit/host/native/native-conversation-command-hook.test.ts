import { describe, expect, it, vi } from 'vitest'
import { createNativeConversationService, type NativeConversationDependencies } from '../../../../src/host/native/conversation/conversation'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { NativeP4CommandResult } from '../../../../src/shared/desktop-protocol/native-p4-commands'

const target: NativeConversationTarget = { cwd: '/project', sessionPath: '/project/session.jsonl', sessionId: 'session', selectionRevision: 1 }
function harness(executeCommand: NonNullable<NativeConversationDependencies['executeCommand']>, trusted = false) {
  const invoke = vi.fn(async () => ({ decision: trusted ? 'trusted' : 'ask' }))
  const prepare = vi.fn<NativeConversationDependencies['prepare']>()
  const validateTarget = vi.fn<NonNullable<NativeConversationDependencies['validateTarget']>>()
  const resolveAttachments = vi.fn<NonNullable<NativeConversationDependencies['resolveAttachments']>>()
  const resolveReferences = vi.fn<NonNullable<NativeConversationDependencies['resolveReferences']>>()
  const service = createNativeConversationService({ assertCurrent() {}, invoke, prepare, validateTarget,
    executeCommand, resolveAttachments, resolveReferences })
  const select = (next = target) => service.request('conversation.select', JSON.stringify({ target: next }))
  const send = (message: string, kind = 'send', attachments = false) => service.request('conversation.send', JSON.stringify({ target, message, kind, mode: 'plan',
    ...(attachments ? { attachmentIds: ['attachment-00000000-0000-4000-8000-000000000001'], referenceIds: ['reference-00000000-0000-4000-8000-000000000001'] } : {}) }))
  return { service, select, send, invoke, prepare, validateTarget, resolveAttachments, resolveReferences }
}
const display: NativeP4CommandResult = { status: 'display', text: 'cached help' }
describe('native Composer command hook', () => {
  it('uses the original selected guard without trust/start or attachment/reference preparation', async () => {
    const hook = vi.fn<NonNullable<NativeConversationDependencies['executeCommand']>>(async (actual, raw, guard) => {
      expect(actual).toEqual(target); expect(raw).toBe('/help'); guard(); await Promise.resolve(); guard(); return display
    })
    const h = harness(hook); await h.select()
    expect(await h.send('/help', 'send', true)).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: display })
    expect(hook).toHaveBeenCalledOnce()
    for (const fn of [h.invoke, h.prepare, h.validateTarget, h.resolveAttachments, h.resolveReferences]) expect(fn).not.toHaveBeenCalled()
  })
  it('keeps the shared operation lane until the actual command promise settles', async () => {
    let release!: () => void
    const wait = new Promise<void>(resolve => { release = resolve })
    const h = harness(async (_target, _raw, guard) => { guard(); await wait; guard(); return display })
    await h.select(); const first = h.send('/help')
    expect(await h.send('ordinary')).toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    await expect(h.service.withExternalMutation(target, async () => {})).rejects.toThrow()
    release(); expect(await first).toMatchObject({ command: display })
  })
  it('queue consumes cores without executing or entering FIFO', async () => {
    const hook = vi.fn(async () => display), h = harness(hook); await h.select()
    expect(await h.send('/compact', 'queue')).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: { status: 'display' } })
    expect(hook).not.toHaveBeenCalled(); expect(h.invoke).not.toHaveBeenCalled()
  })
  it('compact independently checks project trust before invoking the command hook', async () => {
    const hook = vi.fn(async () => display), h = harness(hook); await h.select()
    expect(await h.send('/compact')).toMatchObject({ phase: 'not-sent', command: { status: 'unavailable' } })
    expect(h.invoke).toHaveBeenCalledExactlyOnceWith('project.trust.get', { cwd: target.cwd })
    expect(hook).not.toHaveBeenCalled(); expect(h.prepare).not.toHaveBeenCalled()
  })
  it('stale command completion keeps drafts and never becomes send acceptance', async () => {
    let release!: () => void
    const wait = new Promise<void>(resolve => { release = resolve })
    const h = harness(async (_target, _raw, guard) => { await wait; guard(); return display })
    await h.select(); const first = h.send('/status')
    await h.select({ ...target, selectionRevision: 2 }); release()
    expect(await first).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: { status: 'unavailable' } })
    expect(h.prepare).not.toHaveBeenCalled()
  })
  it('resource hook null resumes the existing guarded send path', async () => {
    const hook = vi.fn(async () => null), h = harness(hook); await h.select()
    expect(await h.send('/resource')).toMatchObject({ phase: 'not-sent', errorCode: 'project-untrusted' })
    expect(hook).toHaveBeenCalledOnce()
    expect(h.invoke).toHaveBeenCalledWith('project.trust.get', { cwd: target.cwd })
  })
})
