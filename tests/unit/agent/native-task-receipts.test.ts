import { describe, expect, it, vi } from 'vitest'
import { createNativeTaskReceipts } from '../../../src/main/agent/native-task-receipts'
import { parseNativeTaskRuntimeSnapshot } from '../../../src/shared/desktop-protocol/policy-runtime'

async function fixture(initial: any[] = []) {
  const handlers = new Map<string, (...args: any[]) => any>()
  let entries: any[] = initial
  const manager = {
    getBranch: () => entries.slice(), getLeafId: () => entries.at(-1)?.id ?? null,
    getEntry: (id: string) => entries.find(entry => entry.id === id),
    getSessionId: () => 'session', getSessionFile: () => '/project/session.jsonl', getCwd: () => '/project'
  }
  let tool: any, current = true
  let cache: any = null
  const publishNativeTasks = vi.fn(async (snapshot: any) => { cache = snapshot })
  const receipts = createNativeTaskReceipts({ runtimeId: 'runtime', isCurrent: () => current,
    channel: { publishNativeTasks, beginExecution: vi.fn(), endExecution: vi.fn(), getQuestionSettings: vi.fn(), retire() {}, async shutdown() {} } })
  const appendEntry = vi.fn((customType: string, data: any) => { entries.push({ id: String(entries.length + 1), parentId: manager.getLeafId(), type: 'custom', customType, data }) })
  await receipts.extension({
    on: (name: string, handler: any) => { handlers.set(name, handler) },
    registerTool: (definition: any) => { tool = definition },
    getActiveTools: () => ['oneiron_task'], setActiveTools: () => {},
    appendEntry
  } as any)
  const session = { sessionManager: manager }
  receipts.attach(session as any)
  return { handlers, manager, session, tool, receipts, appendEntry, publishNativeTasks,
    cache: () => cache,
    entries: () => entries, selectBranch: (branch: any[]) => { entries = branch },
    retire: () => { current = false } }
}

describe('owned native task producer', () => {
  it('shares UI edits, branch IDs, steer text and completed cleanup with the actual task factory', async () => {
    const h = await fixture()
    const edit = h.receipts.edit
    await edit({ action: 'create', subject: 'first', description: '' }, h.manager)
    await edit({ action: 'update', id: 1, subject: 'changed', description: 'details' }, h.manager)
    expect(await edit({ action: 'start', id: 1 }, h.manager)).toContain('changed\ndetails')
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
    await edit({ action: 'create', subject: 'keep', description: '' }, h.manager)
    await edit({ action: 'complete', id: 1 }, h.manager)
    await edit({ action: 'clearCompleted' }, h.manager)
    expect(h.entries().at(-1).data.tasks.map((t: any) => t.status)).toEqual(['deleted', 'pending'])
    await edit({ action: 'delete', id: 2 }, h.manager)
    expect(h.entries().at(-1).data.tasks[1].status).toBe('deleted')
    h.retire()
    await expect(edit({ action: 'start', id: 2 }, h.manager)).rejects.toThrow()
  })
  it('keeps startup unknown then publishes the actual registered mutation and authoritative clear' , async () => {
    const h = await fixture()
    await h.handlers.get('session_start')!({}, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
    await h.tool.execute('call', { action: 'create', subject: 'Keep goal', status: 'in_progress' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toMatchObject({ leafId: '1', tasks: [{ id: 1, title: 'Keep goal', status: 'in_progress' }] })
    await h.tool.execute('clear', { action: 'clear' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toMatchObject({ leafId: '2', tasks: [] })
  })

  it.each(['session_start', 'session_tree', 'session_compact'])('keeps legacy tool history readable but unknown through %s and list/get', async event => {
    const tasks = [{ id: 1, subject: 'Historical task', status: 'pending', blockedBy: [2] }]
    const details = { native: 'pion', action: 'create', tasks, nextId: 2,
      planId: 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa' }
    const h = await fixture([
      { id: 'old-custom', type: 'custom', customType: 'pion-task-state', data: details },
      { id: 'old-tool', type: 'message', message: { role: 'toolResult', toolName: 'pion_task', details } }
    ])
    await h.handlers.get(event)!({}, { sessionManager: h.manager })
    for (const params of [{ action: 'list' }, { action: 'get', id: 1 }]) {
      const result = await h.tool.execute('read', params, undefined, undefined, { sessionManager: h.manager })
      expect(result.details.tasks).toEqual(tasks)
    }
    expect(h.publishNativeTasks.mock.calls.every(([value]) => value === null)).toBe(true)
    await h.tool.execute('update', { action: 'update', id: 1, subject: 'Owned update' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toMatchObject({ tasks: [{ id: 1, title: 'Owned update' }] })
  })

  it.each(['session_start', 'session_tree', 'session_compact'])('invalidates previous owned authority on %s even for the same actual history objects', async event => {
    const h = await fixture()
    await h.tool.execute('create', { action: 'create', subject: 'Owned' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toMatchObject({ tasks: [{ title: 'Owned' }] })
    await h.handlers.get(event)!({}, { sessionManager: h.manager })
    const restored = await h.tool.execute('list', { action: 'list' }, undefined, undefined, { sessionManager: h.manager })
    expect(restored.details.tasks[0].subject).toBe('Owned')
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
  })

  it('rejects branch replacement and missing actual entry objects before list can retain authority', async () => {
    const h = await fixture()
    await h.tool.execute('create', { action: 'create', subject: 'Owned' }, undefined, undefined, { sessionManager: h.manager })
    const original = h.entries()
    h.selectBranch(structuredClone(original))
    await h.tool.execute('list', { action: 'list' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
    h.selectBranch(original)
    await h.tool.execute('get', { action: 'get', id: 1 }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
  })

  it('rejects a transferable lookalike manager and fences retired runtime callbacks', async () => {
    const h = await fixture()
    await h.handlers.get('session_tree')!({}, { sessionManager: { ...h.manager } })
    expect(h.publishNativeTasks.mock.calls.every(([value]) => value === null)).toBe(true)
    h.retire()
    await h.handlers.get('session_start')!({}, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.every(([value]) => value === null)).toBe(true)
  })

  it('publishes complete long titles after a previous projection failure', async () => {
    const h = await fixture()
    await h.handlers.get('session_start')!({}, { sessionManager: h.manager })
    const publish = h.publishNativeTasks.getMockImplementation()!
    let unavailable = true
    h.publishNativeTasks.mockImplementation(async snapshot => {
      if (snapshot && unavailable) throw new Error('temporary observation failure')
      await publish(snapshot)
    })
    const ctx = { sessionManager: h.manager }
    await h.tool.execute('call', { action: 'create', subject: 'first' }, undefined, undefined, ctx)
    expect(h.cache()).toBeNull()
    unavailable = false
    const subject = 'x'.repeat(4097)
    await h.tool.execute('next', { action: 'update', id: 1, subject }, undefined, undefined, ctx)
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
    expect(h.cache().tasks[0].title).toBe(subject)
  })

  it('does not revoke a newer append when a prior publication settles late', async () => {
    const h = await fixture()
    const ctx = { sessionManager: h.manager }
    let reject!: (error: Error) => void, start!: () => void
    const started = new Promise<void>(resolve => { start = resolve })
    const old = new Promise<void>((_, fail) => { reject = fail })
    const publish = h.publishNativeTasks.getMockImplementation()!
    h.publishNativeTasks.mockImplementation(async snapshot => {
      if (snapshot?.leafId === '1') { start(); return old }
      await publish(snapshot)
    })
    const first = h.tool.execute('first', { action: 'create', subject: 'first' }, undefined, undefined, ctx)
    await started
    await h.tool.execute('second', { action: 'update', id: 1, subject: 'second' }, undefined, undefined, ctx)
    reject(new Error('late failure'))
    await first
    expect(h.cache()).toMatchObject({ leafId: '2', tasks: [{ title: 'second' }] })
  })

  it('requires the actual successful append object rather than matching snapshot fields', async () => {
    const h = await fixture()
    h.appendEntry.mockImplementationOnce((customType, data) => {
      h.entries().push({ id: 'clone', type: 'custom', customType, data: structuredClone(data) })
    })
    const result = await h.tool.execute('create', { action: 'create', subject: 'Unproven' }, undefined, undefined, { sessionManager: h.manager })
    expect(result.details.tasks[0].subject).toBe('Unproven')
    const restored = await h.tool.execute('list', { action: 'list' }, undefined, undefined, { sessionManager: h.manager })
    expect(restored.details.tasks).toEqual(result.details.tasks)
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.cache()).toBeNull()
    expect(h.publishNativeTasks.mock.calls.every(([value]) => value === null)).toBe(true)
  })

  it('invalidates authority when the session manager instance changes', async () => {
    const h = await fixture()
    await h.tool.execute('create', { action: 'create', subject: 'Owned' }, undefined, undefined, { sessionManager: h.manager })
    h.session.sessionManager = { ...h.manager }
    await h.handlers.get('session_tree')!({}, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
  })

  it('preserves committed SDK result when FD3 publication rejects and keeps cache unknown', async () => {
    const h = await fixture()
    h.publishNativeTasks.mockImplementation(async snapshot => {
      if (snapshot !== null) throw new Error('FD3 acknowledgement failed')
    })
    const result = await h.tool.execute('create', { action: 'create', subject: 'Committed' }, undefined, undefined, { sessionManager: h.manager })
    expect(result.isError).toBeUndefined()
    expect(result.details.tasks).toMatchObject([{ id: 1, subject: 'Committed' }])
    expect(h.entries()[0].data).toBe(result.details)
    const restored = await h.tool.execute('list', { action: 'list' }, undefined, undefined, { sessionManager: h.manager })
    expect(restored.details.tasks).toEqual(result.details.tasks)
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.cache()).toBeNull()
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
  })

  it('keeps historical continuity when even unknown-cache publication fails', async () => {
    const details = { native: 'pion', tasks: [{ id: 1, subject: 'Historical', status: 'pending' }], nextId: 2 }
    const h = await fixture([{ id: 'history', type: 'custom', customType: 'pion-task-state', data: details }])
    h.publishNativeTasks.mockRejectedValue(new Error('pipe closed'))
    await h.handlers.get('session_start')!({}, { sessionManager: h.manager })
    const list = await h.tool.execute('list', { action: 'list' }, undefined, undefined, { sessionManager: h.manager })
    expect(list.details.tasks).toMatchObject([{ id: 1, subject: 'Historical' }])
    const update = await h.tool.execute('update', { action: 'update', id: 1, subject: 'Committed update' }, undefined, undefined, { sessionManager: h.manager })
    expect(update.details.tasks[0].subject).toBe('Committed update')
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.publishNativeTasks.mock.calls.filter(([value]) => value !== null)).toMatchObject([
      [{ leafId: '2', tasks: [{ title: 'Committed update' }] }]
    ])
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
    expect(h.cache()).toBeNull()
    h.publishNativeTasks.mockResolvedValue(undefined)
    await h.tool.execute('update', { action: 'update', id: 1, subject: 'Next' }, undefined, undefined, { sessionManager: h.manager })
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toMatchObject({ leafId: '3', tasks: [{ title: 'Next' }] })
  })

  it('preserves actual append errors and preexisting data even if revocation fails', async () => {
    const h = await fixture()
    const execute = (params: any) => h.tool.execute('call', params, undefined, undefined, { sessionManager: h.manager })
    const first = await execute({ action: 'create', subject: 'Original' })
    const originalEntry = h.entries()[0]
    const failure = new Error('actual append failed')
    h.appendEntry.mockImplementationOnce(() => { throw failure })
    h.publishNativeTasks.mockRejectedValue(new Error('revocation failed'))
    await expect(execute({ action: 'update', id: 1, subject: 'Lost write' })).rejects.toBe(failure)
    expect(h.entries()).toEqual([originalEntry])
    expect(originalEntry.data).toBe(first.details)
    const list = await execute({ action: 'list' })
    expect(list.details.tasks).toEqual(first.details.tasks)
    await expect(execute({ action: 'create', subject: 'Do not repeat an unknown append' })).rejects.toThrow('append outcome unknown')
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
    expect(h.publishNativeTasks.mock.calls.at(-1)?.[0]).toBeNull()
  })

  it('treats branch observation errors after append as unknown projection, preserving SDK facts', async () => {
    const h = await fixture()
    const append = h.appendEntry.getMockImplementation()!
    h.appendEntry.mockImplementationOnce((customType, data) => {
      append(customType, data)
      vi.spyOn(h.manager, 'getEntry').mockImplementationOnce(() => { throw new Error('branch witness failed') })
    })
    const result = await h.tool.execute('create', { action: 'create', subject: 'Written' }, undefined, undefined, { sessionManager: h.manager })
    expect(result.details.tasks[0].subject).toBe('Written')
    expect(h.entries()[0].data).toBe(result.details)
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.cache()).toBeNull()
    expect(h.publishNativeTasks.mock.calls.every(([snapshot]) => snapshot === null)).toBe(true)
  })

  it('awaits actual publication and failed-publication revocation settlement before completing the tool', async () => {
    const h = await fixture()
    let rejectPublication!: (error: Error) => void
    let releaseRevocation!: () => void
    let positiveStarted!: () => void
    let revocationStarted!: () => void
    const positive = new Promise<void>(resolve => { positiveStarted = resolve })
    const revoking = new Promise<void>(resolve => { revocationStarted = resolve })
    const publication = new Promise<void>((_resolve, reject) => { rejectPublication = reject })
    const revocation = new Promise<void>(resolve => { releaseRevocation = resolve })
    let failed = false
    h.publishNativeTasks.mockImplementation(async snapshot => {
      if (snapshot !== null) { positiveStarted(); await publication }
      else if (failed) { revocationStarted(); await revocation }
    })
    let settled = false
    const execution = h.tool.execute('create', { action: 'create', subject: 'Committed pending' }, undefined, undefined, { sessionManager: h.manager })
      .finally(() => { settled = true })
    await positive
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(settled).toBe(false)
    failed = true
    rejectPublication(new Error('ack failed'))
    await revoking
    expect(settled).toBe(false)
    releaseRevocation()
    const result = await execution
    expect(result.details.tasks[0].subject).toBe('Committed pending')
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.cache()).toBeNull()
  })

  it('publishes one complete receipt per batch and none for a failed handoff', async () => {
    const h = await fixture()
    const call = (params: unknown) => h.tool.execute('batch', params, undefined, undefined, h.session)
    await call({ action: 'create_many', tasks: [
      { subject: 'Prepare', status: 'in_progress' },
      { subject: 'Ship', blockedBy: [1] },
      { subject: 'Activate', status: 'waiting', reason: 'Approval', blockedBy: [2] }
    ] })
    expect(parseNativeTaskRuntimeSnapshot(h.cache()).tasks[2]).toMatchObject({
      title: 'Activate', status: 'waiting', reason: 'Approval', blockedBy: [2]
    })
    h.publishNativeTasks.mockClear()
    await expect(call({ action: 'advance', complete: 1, start: 3 })).rejects.toThrow()
    expect(h.publishNativeTasks).not.toHaveBeenCalled()
    await call({ action: 'advance', complete: 1, start: 2 })
    expect(h.publishNativeTasks).toHaveBeenCalledTimes(1)
    expect(h.cache().tasks.map((row: { status: string }) => row.status)).toEqual(['completed', 'in_progress', 'waiting'])
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
  })

  it('rejects incremental/name-only payloads and duplicate task identities', () => {
    expect(() => parseNativeTaskRuntimeSnapshot({ toolName: 'oneiron_task', tasks: [] })).toThrow()
    const task = { id: 1, title: 'task', status: 'pending' }
    expect(() => parseNativeTaskRuntimeSnapshot({ runtimeId: 'runtime', revision: 1, cwd: '/project', sessionPath: '/session', sessionId: 'id', leafId: null, tasks: [task, task] })).toThrow()
  })
})
