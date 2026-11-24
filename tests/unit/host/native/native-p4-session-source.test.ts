import { describe, expect, it, vi } from 'vitest'
import { createNativeP4SessionSource, type NativeP4SessionSelectionReceipt, type NativeP4SessionRetainedEffect } from '../../../../src/host/native/business/session-source'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { NativeP4SessionEffect } from '../../../../src/shared/desktop-protocol/native-p4-sessions'
const takeover = (effect: NativeP4SessionEffect, revision = effect.adoptedTarget.selectionRevision) => ({
  effectId: effect.effectId, target: { ...effect.adoptedTarget, selectionRevision: revision },
  selectionEpoch: 19, selectionIntent: 1, draftRevision: 0
})

const target: NativeConversationTarget = { cwd: '/project', sessionPath: '/sessions/source.jsonl', sessionId: 'header-id', selectionRevision: 1 }
const args = { selectionEpoch: 19, selectionIntent: 1, confirmed: true as const, name: 'renamed' }
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(r => { resolve = r })
  return { promise, resolve }
}
async function harness(validateDestination?: (cwd: string, guard: () => void) => Promise<() => void>) {
  const invoke = vi.fn(async () => { throw new Error('Unexpected SDK preparation') })
  const conversation = createNativeConversationService({ invoke, assertCurrent() {},
    prepare: async () => { throw new Error('Unexpected preparation') }, validateTarget: async () => {} })
  await conversation.request('conversation.select', JSON.stringify({ target }))
  const connection = {}
  let selection: NativeP4SessionSelectionReceipt | null = {
    connection, selection: {}, selectionEpoch: 19, ownerId: 7, target, assertCurrent() {}
  }
  const context: NativeBusinessContext = { target, ownerId: 7, intentRevision: 1, assertCurrent() {} }
  const beforeWrite = vi.fn(async () => {})
  const afterWrite = vi.fn(async () => {})
  const write = vi.fn()
  const captureNativeSessionIntent = vi.fn((_target: NativeConversationTarget, _owner: number, guard: () => void):
    ReturnType<import('../../../../src/main/agent/agent-bridge').AgentBridge['captureNativeSessionIntent']> => ({
    forkPoints: async () => { guard(); return { leafId: 'real-leaf', points: [{ entryId: 'real-user', preview: 'user' }] } },
    mutate: async (_operation, _args, hooks) => {
      guard()
      await beforeWrite()
      guard()
      hooks.beforeMutation()
      write()
      hooks.committed(_operation === 'revert' ? target.sessionPath! : undefined)
      if (_operation === 'delete') hooks.newDraft!(target.cwd)
      else hooks.realTarget(_operation === 'revert'
        ? { cwd: target.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId }
        : { cwd: _operation === 'migrate' ? _args.destinationCwd! : target.cwd, sessionPath: '/sessions/actual-child.jsonl', sessionId: 'actual-header-id' },
        'retained draft', [{ type: 'image', data: 'private-original-base64', mimeType: 'image/png' }])
      await afterWrite()
      hooks.completed()
    },
    rename: async (_name: string, hooks: { beforeMutation(): void; committed(): void }) => {
      guard()
      await beforeWrite()
      guard()
      hooks.beforeMutation()
      write()
      await afterWrite()
      hooks.committed()
    }
  }))
  const source = createNativeP4SessionSource({ connection, bridge: { captureNativeSessionIntent }, conversation,
    currentSelection: () => selection, validateDestination })
  return { source, conversation, context, invoke, write, beforeWrite, afterWrite, captureNativeSessionIntent,
    retireSelection() { selection = null },
    replaceReceipt() { selection = { ...selection!, connection: {}, selection: {} } },
    lease() { return source.capture('rename', args, context, () => {}) } }
}

describe('exact native session source leases', () => {
  it('deletion retains a typed local draft with null SDK identity for explicit Root adoption', async () => {
    const h = await harness()
    const result = await h.source.capture('delete', args, h.context, () => {}).invoke()
    expect(result).toMatchObject({ phase: 'accepted', effect: { kind: 'new-draft',
      adoptedTarget: { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 2 } } })
    h.source.takeEffect(takeover(result.effect!), () => {}, (sourceEffect, guard) => {
      expect(sourceEffect.kind).toBe('new-draft'); guard()
      // Wire null identity alone grants no adoption authority. Only the host's
      // retained new-draft effect supplies the private adoption option.
      expect(() => h.conversation.adopt(result.effect!.adoptedTarget, guard)).toThrow('stale-selection')
      expect(h.conversation.selectedTarget()).toEqual(target)
      h.conversation.adopt(result.effect!.adoptedTarget, guard, sourceEffect.kind === 'new-draft' ? { allowNewDraft: true } : undefined)
    })
    expect(h.conversation.selectedTarget()).toEqual(result.effect!.adoptedTarget)
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('migration requires a registered destination receipt and rechecks it at actual invocation', async () => {
    const missing = await harness()
    expect(missing.source.mutations).not.toContain('migrate')
    let registered = true
    const validator = vi.fn(async (cwd: string, guard: () => void) => {
      guard(); if (cwd !== '/registered') throw new Error('Unknown project')
      return () => { if (!registered) throw new Error('Destination retired') }
    })
    const h = await harness(validator), entered = deferred(), release = deferred()
    h.beforeWrite.mockImplementation(async () => { entered.resolve(); await release.promise })
    const work = h.source.capture('migrate', { ...args, destinationCwd: '/registered' }, h.context, () => {}).invoke()
    await entered.promise
    registered = false; release.resolve()
    expect(await work).toEqual({ phase: 'pre-mutation-rejected' })
    expect(h.write).not.toHaveBeenCalled()
    expect(validator).toHaveBeenCalledWith('/registered', expect.any(Function))
  })

  it('post-unlink metadata failure retains accepted partial and prevents another delete', async () => {
    const h = await harness()
    h.afterWrite.mockRejectedValueOnce(new Error('Preference publish failed'))
    const result = await h.source.capture('delete', args, h.context, () => {}).invoke()
    expect(result).toEqual({ phase: 'accepted', partial: true })
    expect(h.source.facts()).toMatchObject([{ completed: false, retainedEffect: { kind: 'new-draft' } }])
    expect(h.source.availableMutations!(h.context, () => {})).toEqual([])
    expect(h.write).toHaveBeenCalledTimes(1)
    await expect(h.source.shutdown()).rejects.toThrow('preserve profile isolation')
  })

  it('keeps an accepted copy and its effect when ledger collection reports a warning', async () => {
    const h = await harness()
    h.captureNativeSessionIntent.mockImplementation((_target, _owner, guard) => ({
      forkPoints: async () => ({ leafId: null, points: [] }),
      rename: async () => {},
      mutate: async (_operation, _args, hooks) => {
        guard(); hooks.beforeMutation(); hooks.committed()
        hooks.realTarget({ cwd: target.cwd, sessionPath: '/sessions/child.jsonl', sessionId: 'child' }, '', [])
        hooks.warning?.('会话副本已创建，用量归档未完成')
        hooks.completed()
      }
    }))
    const result = await h.source.capture('copy', args, h.context, () => {}).invoke()
    expect(result).toMatchObject({ phase: 'accepted', warning: '会话副本已创建，用量归档未完成',
      effect: { adoptedTarget: { sessionPath: '/sessions/child.jsonl' } } })
    expect(result.partial).toBeUndefined()
    expect(h.source.availableMutations!(h.context, () => {})).toContain('copy')
    await expect(h.source.shutdown()).resolves.toBeUndefined()
  })

  it('advertises actual leases, reads actual fork IDs and never prepares an SDK', async () => {
    const h = await harness()
    expect(h.source.mutations).toEqual(['rename', 'copy', 'fork', 'revert', 'delete'])
    expect(await h.source.forkPoints(h.context, () => {})).toEqual({ leafId: 'real-leaf', points: [{ entryId: 'real-user', preview: 'user' }] })
    for (const operation of ['fork', 'revert'] as const) expect(() => h.source.capture(operation, args, h.context, () => {})).toThrow()
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('requires real incarnation and exact epoch/target, rejecting ABA and one-shot reuse', async () => {
    const h = await harness()
    expect(() => h.source.capture('rename', { ...args, selectionEpoch: 20 }, h.context, () => {})).toThrow()
    expect(() => h.source.capture('rename', args, { ...h.context, target: { ...target, sessionId: 'other' } }, () => {})).toThrow()
    const lease = h.lease()
    h.replaceReceipt()
    expect(await lease.invoke()).toEqual({ phase: 'pre-mutation-rejected' })
    await expect(lease.invoke()).rejects.toThrow()
    expect(h.write).not.toHaveBeenCalled()
    h.retireSelection()
    expect(() => h.lease()).toThrow()
  })

  it('rechecks the captured source after asynchronous preparation before the actual writer', async () => {
    const h = await harness(), entered = deferred(), release = deferred()
    h.beforeWrite.mockImplementation(async () => { entered.resolve(); await release.promise })
    const work = h.lease().invoke()
    await entered.promise
    h.replaceReceipt()
    release.resolve()
    expect(await work).toEqual({ phase: 'pre-mutation-rejected' })
    expect(h.write).not.toHaveBeenCalled()
  })

  it('holds the shared lane across selection changes and retains an accepted fact after display retirement', async () => {
    const h = await harness(), entered = deferred(), release = deferred()
    h.afterWrite.mockImplementation(async () => { entered.resolve(); await release.promise })
    const work = h.lease().invoke()
    await entered.promise
    const next = { ...target, selectionRevision: 2 }
    await h.conversation.request('conversation.select', JSON.stringify({ target: next }))
    h.retireSelection()
    expect(await h.conversation.request('conversation.send', JSON.stringify({ target: next, message: 'next', mode: 'build', kind: 'send' })))
      .toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    expect(await h.conversation.request('conversation.abort', JSON.stringify({ target: next })))
      .toMatchObject({ errorCode: 'operation-pending' })
    let drained = false
    const shutdown = h.source.shutdown().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    release.resolve()
    expect(await work).toEqual({ phase: 'accepted' })
    await shutdown
    h.source.record({ ...args, operation: 'rename', phase: 'accepted', displayCurrent: false })
    expect(h.source.facts()).toMatchObject([{ phase: 'accepted', retainedEffect: null, receipt: { displayCurrent: false } }])
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('retains unknown writer failures and quarantines subsequent mutations without retry', async () => {
    const h = await harness()
    h.afterWrite.mockRejectedValueOnce(new Error('RPC completion unknown'))
    expect(await h.lease().invoke()).toEqual({ phase: 'unknown' })
    expect(h.source.facts()).toMatchObject([{ phase: 'unknown' }])
    expect(() => h.lease()).toThrow()
    expect(h.write).toHaveBeenCalledTimes(1)
  })

  it('conversation adoption requires a new explicit revision even for same-path revert and permanently retires the old guard', async () => {
    const h = await harness()
    const oldGuard = h.conversation.assertSelected(target)
    expect(() => h.conversation.adopt(target, oldGuard)).toThrow()
    expect(h.conversation.selectedTarget()).toEqual(target)
    const fresh = { ...target, selectionRevision: 2 }
    expect(h.conversation.adopt(fresh, oldGuard)).toEqual(fresh)
    expect(() => oldGuard()).toThrow()
    expect(() => h.conversation.adopt({ ...target, selectionRevision: 3 }, oldGuard)).toThrow()
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it.each(['copy', 'fork', 'revert'] as const)('%s retains private effect and adopts exactly once with a fresh revision', async operation => {
    const h = await harness()
    const result = await h.source.capture(operation, { ...args, entryId: 'real-user', expectedLeafId: 'real-leaf' }, h.context, () => {}).invoke()
    expect(result.phase).toBe('accepted')
    expect(result.effect?.adoptedTarget).toEqual(operation === 'revert' ? { ...target, selectionRevision: 2 }
      : { cwd: '/project', sessionPath: '/sessions/actual-child.jsonl', sessionId: 'actual-header-id', selectionRevision: 2 })
    expect(JSON.stringify(result)).not.toContain('private-original-base64')
    expect(JSON.stringify(result)).not.toContain('retained draft')
    const payload = vi.fn()
    let empty = false
    const check = () => { if (!empty) throw new Error('Composer changed') }
    const adopt = (effect: NativeP4SessionRetainedEffect, guard: () => void) => {
      guard()
      h.conversation.adopt(result.effect!.adoptedTarget, guard)
      payload(effect.text, effect.images)
    }
    expect(() => h.source.takeEffect(takeover(result.effect!), check, adopt)).toThrow('Composer changed')
    empty = true
    h.source.takeEffect(takeover(result.effect!), check, adopt)
    expect(payload).toHaveBeenCalledWith('retained draft', [{ type: 'image', data: 'private-original-base64', mimeType: 'image/png' }])
    expect(h.conversation.selectedTarget()).toEqual(result.effect!.adoptedTarget)
    expect(() => h.source.takeEffect(takeover(result.effect!), check, adopt)).toThrow()
    expect(payload).toHaveBeenCalledTimes(1)
    expect(h.source.facts()[0].retainedEffect).not.toBeNull()
    expect(() => h.source.ackEffect(result.effect!.effectId, { ...result.effect!.adoptedTarget, selectionRevision: 3 }, () => {})).toThrow()
    expect(() => h.source.ackEffect(result.effect!.effectId, result.effect!.adoptedTarget, () => { throw new Error('Root has not applied') })).toThrow()
    expect(h.source.facts()[0].retainedEffect).not.toBeNull()
    h.source.ackEffect(result.effect!.effectId, result.effect!.adoptedTarget, () => {})
    expect(h.source.facts()[0].retainedEffect).toBeNull()
    expect(() => h.source.ackEffect(result.effect!.effectId, result.effect!.adoptedTarget, () => {})).toThrow()
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('retains the revert lane until the captured writer stop admits the append', async () => {
    const h = await harness(), entered = deferred(), stopped = deferred()
    h.beforeWrite.mockImplementation(async () => { entered.resolve(); await stopped.promise })
    const intent = { ...args, entryId: 'real-user', expectedLeafId: 'real-leaf' }
    const work = h.source.capture('revert', intent, h.context, () => {}).invoke()
    await entered.promise
    expect(h.write).not.toHaveBeenCalled()
    expect(h.source.facts()).toEqual([])
    expect(() => h.source.capture('revert', intent, h.context, () => {})).toThrow('pending')
    stopped.resolve()
    expect(await work).toMatchObject({ phase: 'accepted', effect: { adoptedTarget: { ...target, selectionRevision: 2 } } })
    expect(h.write).toHaveBeenCalledTimes(1)
  })

  it('retains an accepted partial revert if core reports another target after the append', async () => {
    const h = await harness()
    h.captureNativeSessionIntent.mockImplementation((_target, _owner, guard) => ({
      forkPoints: async () => ({ leafId: 'real-leaf', points: [] }),
      rename: async () => {},
      mutate: async (operation, intent, hooks) => {
        expect(operation).toBe('revert')
        expect(intent).toMatchObject({ entryId: 'real-user', expectedLeafId: 'real-leaf' })
        guard(); hooks.beforeMutation(); hooks.committed(target.sessionPath!)
        hooks.realTarget({ ...target, sessionId: 'other' }, 'wrong target', [])
        hooks.completed()
      }
    }))
    const intent = { ...args, entryId: 'real-user', expectedLeafId: 'real-leaf' }
    expect(await h.source.capture('revert', intent, h.context, () => {}).invoke()).toEqual({ phase: 'accepted', partial: true })
    expect(h.source.facts()).toMatchObject([{ createdPath: target.sessionPath, retainedEffect: null }])
    expect(() => h.source.capture('revert', intent, h.context, () => {})).toThrow()
  })

  it('retains a late successful fork across owner retirement without an automatic selection', async () => {
    const h = await harness(), entered = deferred(), release = deferred()
    h.afterWrite.mockImplementation(async () => { entered.resolve(); await release.promise })
    const work = h.source.capture('fork', { ...args, entryId: 'real-user' }, h.context, () => {}).invoke()
    await entered.promise
    h.source.retire()
    h.retireSelection()
    release.resolve()
    const result = await work
    expect(result.phase).toBe('accepted')
    expect(h.source.facts()[0]).toMatchObject({ completed: true, retainedEffect: { text: 'retained draft' } })
    expect(h.conversation.selectedTarget()).toEqual(target)
    expect(() => h.source.takeEffect(takeover(result.effect!), () => {}, () => {})).toThrow()
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('keeps committed fork and private images when post-create ledger capture fails', async () => {
    const h = await harness()
    h.afterWrite.mockRejectedValueOnce(new Error('Ledger source capture failed'))
    const result = await h.source.capture('fork', { ...args, entryId: 'real-user' }, h.context, () => {}).invoke()
    expect(result).toEqual({ phase: 'accepted', partial: true })
    expect(h.source.facts()).toMatchObject([{ completed: false, retainedEffect: { text: 'retained draft', images: [{ data: 'private-original-base64' }] } }])
    expect(h.source.availableMutations!(h.context, () => {})).toEqual([])
    expect(h.conversation.selectedTarget()).toEqual(target)
    expect(h.write).toHaveBeenCalledTimes(1)
  })

  it('rejects a successful effect takeover after A->B->A even with an empty composer', async () => {
    const h = await harness()
    const result = await h.source.capture('copy', args, h.context, () => {}).invoke()
    await h.conversation.request('conversation.select', JSON.stringify({ target: { ...target, sessionId: 'B', selectionRevision: 2 } }))
    await h.conversation.request('conversation.select', JSON.stringify({ target: { ...target, selectionRevision: 3 } }))
    expect(() => h.source.takeEffect(takeover(result.effect!, 4), () => {}, () => {})).toThrow()
    expect(h.source.facts()[0].retainedEffect).not.toBeNull()
  })

  it('keeps accepted completion when post-write refresh fails', async () => {
    const h = await harness()
    h.captureNativeSessionIntent.mockImplementation((_target, _owner, guard) => ({
      forkPoints: async () => ({ leafId: null, points: [] }),
      mutate: async () => { throw new Error('Unexpected mutation') },
      rename: async (_name, hooks) => { guard(); hooks.beforeMutation(); h.write(); hooks.committed(); throw new Error('display refresh failed') }
    }))
    expect(await h.lease().invoke()).toEqual({ phase: 'accepted' })
    expect(h.source.facts()).toMatchObject([{ phase: 'accepted' }])
  })
})
