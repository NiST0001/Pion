import { describe, expect, it, vi } from 'vitest'
import { createNativeBusinessService, nativeBusinessLane, NativeBusinessPublicationRetiredError } from '../../../../src/host/native/business/registry'
import type { NativeBusinessDomain } from '../../../../src/host/native/business/types'
import { parseNativeBusinessRequest } from '../../../../src/shared/desktop-protocol/native-business'

const target = { cwd: '/project', sessionPath: '/project/session.jsonl', sessionId: 'session', selectionRevision: 1 }
const raw = (intentRevision = 1, domain = 'git', args: unknown = {}) => JSON.stringify({ domain,
  operation: 'read', target, args, intentRevision })
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function domain(name: NativeBusinessDomain['domain'] = 'git'): NativeBusinessDomain {
  return { domain: name, operations: ['read'],
    execute: vi.fn(() => ({ value: 'existing adapter' })), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
}
const compose = (domains: NativeBusinessDomain[], assertTarget = (_target: typeof target): void => {}) =>
  createNativeBusinessService({ domains, ownerId: 1, assertCurrent() {}, assertTarget })

describe('native business strict composition router', () => {
  it('separates actual read services from writes while keeping conflicting writes together', async () => {
    expect(nativeBusinessLane('git', 'diff', target)).not.toBe(nativeBusinessLane('git', 'stage', target))
    expect(nativeBusinessLane('git', 'stage', target)).toBe(nativeBusinessLane('git', 'commit', target))
    expect(nativeBusinessLane('capabilities', 'policy.get', target)).not.toBe(nativeBusinessLane('capabilities', 'policy.set', target))
    const lane = (rawSlash: string) => nativeBusinessLane('commands', 'execute', target, { rawSlash })
    expect(lane('/tree')).not.toBe(lane('/tree entry'))
    expect(lane('/scoped-models')).not.toBe(lane('/scoped-models next'))
    expect(lane('/scoped-models next')).toBe(lane('/tree entry'))
    const held = deferred<unknown>()
    const adapter: NativeBusinessDomain = { domain: 'git', operations: ['diff', 'stage', 'commit'],
      execute: op => op === 'stage' ? held.promise : { op } }
    const service = compose([adapter])
    const request = (operation: string, intentRevision: number) => JSON.stringify({ domain: 'git', operation, target, args: {}, intentRevision })
    const write = service.request(request('stage', 1))
    expect(() => service.request(request('commit', 2))).toThrow('pending')
    await expect(service.request(request('diff', 3))).resolves.toMatchObject({ payload: { op: 'diff' } })
    held.resolve({ done: true }); await write; await service.shutdown()
  })
  it('rejects unknown fields, decoded duplicates, route injection and bounded grammar violations', () => {
    expect(parseNativeBusinessRequest(raw()).target).toEqual(target)
    const invalid = [JSON.parse(raw()), raw().replace('"intentRevision":1', '"intentRevision":1,"intentRevis\\u0069on":2'),
      raw().replace('"intentRevision":1', '"intentRevision":1.0'),
      raw().replace('"selectionRevision":1', '"selectionRevision":0'),
      raw().replace('"args":{}', '"args":{},"channel":"agent.send"'),
      raw(1, 'git', { nested: { callback: 'invoke' } }), raw(1, 'git', '界'.repeat(350000))]
    for (const args of [Array(4096).fill(null), { a: { b: { c: { d: { e: { f: { g: {} } } } } } } }, '界'.repeat(33000)]) {
      expect(parseNativeBusinessRequest(raw(1, 'git', args)).args).toEqual(args)
    }
    for (const input of invalid) expect(() => parseNativeBusinessRequest(input)).toThrow()
  })

  it('checks routing at arbitrary JSON depth without recursive descent', () => {
    const deep = (item: string) => raw().replace('"args":{}', '"args":' + '['.repeat(12000) + item + ']'.repeat(12000))
    expect(parseNativeBusinessRequest(deep('{}')).domain).toBe('git')
    expect(() => parseNativeBusinessRequest(deep('{"callback":"invoke"}'))).toThrow('Invalid native business')
  })

  it('uses only registered operations and preserves original target and owner context', async () => {
    const git = domain()
    const service = compose([git])
    expect(git.execute).not.toHaveBeenCalled()
    expect(() => service.request(raw().replace('"read"', '"invoke"'))).toThrow()
    expect(() => service.request(raw(1, 'models'))).toThrow()
    expect(await service.request(raw())).toMatchObject({ domain: 'git', target, intentRevision: 1,
      payload: { value: 'existing adapter' } })
    expect(git.execute).toHaveBeenCalledWith('read', {}, expect.objectContaining({ target, ownerId: 1, intentRevision: 1 }))
    expect(() => service.request(raw())).toThrow('Stale')
    expect(() => compose([git, git])).toThrow()
  })

  it('holds each actual Promise without queueing, while independent domains proceed', async () => {
    const work = deferred<unknown>()
    const git = domain(), usage = domain('usage')
    git.execute = vi.fn(() => work.promise)
    const service = compose([git, usage])
    const first = service.request(raw())
    expect(() => service.request(raw(2))).toThrow('pending')
    await expect(service.request(raw(1, 'usage'))).resolves.toMatchObject({ domain: 'usage' })
    expect(service.operationPending).toBe(true)
    work.resolve('done')
    await first
    expect(service.operationPending).toBe(false)
    expect(git.execute).toHaveBeenCalledTimes(1)
  })

  it('splits terminal work only through captured owned resources', async () => {
    const held = deferred<unknown>()
    const known = new Set(['owned-a', 'owned-b'])
    const adapter: NativeBusinessDomain = { domain: 'terminal', operations: ['close', 'write'],
      captureLane(operation, args) {
        const id = (args as { terminalId: string }).terminalId
        if (!known.has(id)) throw new Error('not owned')
        return `terminal:${operation}:${id}`
      },
      execute: operation => operation === 'close' ? held.promise : { kind: 'written' }
    }
    const service = compose([adapter])
    const request = (operation: string, terminalId: string, intentRevision: number) => JSON.stringify({
      domain: 'terminal', operation, target: null, args: { terminalId }, intentRevision
    })
    const close = service.request(request('close', 'owned-a', 1))
    await expect(service.request(request('write', 'owned-b', 2))).resolves.toMatchObject({ payload: { kind: 'written' } })
    expect(() => service.request(request('write', 'foreign', 3))).toThrow('not owned')
    held.resolve({ kind: 'closed' }); await close; await service.shutdown()
  })

  it('keeps global plugin reads independent while serializing prepare and apply', async () => {
    const catalog = deferred<unknown>(), mutation = deferred<unknown>()
    const adapter: NativeBusinessDomain = { domain: 'plugins',
      operations: ['snapshot', 'catalog', 'installed', 'prepare', 'apply', 'operation', 'open'],
      execute: vi.fn(operation => operation === 'catalog' ? catalog.promise
        : operation === 'apply' ? mutation.promise : Promise.resolve({ operation })) }
    const assertTarget = vi.fn(() => { throw new Error('global operation must not capture a session') })
    const service = compose([adapter], assertTarget)
    const request = (operation: string, intentRevision: number) => JSON.stringify({
      domain: 'plugins', operation, target: null, args: {}, intentRevision
    })
    const fetching = service.request(request('catalog', 1))
    await expect(service.request(request('installed', 2))).resolves.toMatchObject({ target: null })
    await expect(service.request(request('snapshot', 3))).resolves.toMatchObject({ payload: { operation: 'snapshot' } })
    const applying = service.request(request('apply', 4))
    expect(() => service.request(request('prepare', 5))).toThrow('pending')
    await expect(service.request(request('operation', 6))).resolves.toMatchObject({ payload: { operation: 'operation' } })
    expect(assertTarget).not.toHaveBeenCalled()
    catalog.resolve({ loaded: true }); mutation.resolve({ accepted: true })
    await Promise.all([fetching, applying])
    expect(service.operationPending).toBe(false)
    await service.shutdown()
  })

  it('returns completed mutation facts under the original envelope and drains before shutdown', async () => {
    const work = deferred<unknown>()
    const git = domain()
    git.execute = vi.fn(() => work.promise)
    let selection = 1
    const service = createNativeBusinessService({ domains: [git], ownerId: 1, assertCurrent() {},
      assertTarget(t) {
        if (t.selectionRevision !== selection) throw new Error('selection retired')
        const original = selection
        return () => { if (selection !== original) throw new Error('selection retired') }
      } })
    const request = service.request(raw())
    const completed = expect(request).resolves.toMatchObject({ target, intentRevision: 1, payload: { mutated: true } })
    await Promise.resolve()
    selection = 3 // A→B→A retains a new selection incarnation.
    const close = service.shutdown()
    expect(service.operationPending).toBe(true)
    expect(git.shutdown).not.toHaveBeenCalled()
    expect(() => service.request(raw(2))).toThrow('retired')
    work.resolve({ mutated: true })
    await completed
    await close
    expect(git.execute).toHaveBeenCalledTimes(1)
    expect(git.retire).toHaveBeenCalledTimes(1)
    expect(git.shutdown).toHaveBeenCalledTimes(1)
    expect(service.shutdown()).toBe(close)
  })

  it('still rejects stale read publication using the original captured target', async () => {
    const work = deferred<unknown>()
    let current = true
    const service = createNativeBusinessService({ ownerId: 1, assertCurrent() {},
      assertTarget() { return () => { if (!current) throw new Error('selection changed') } },
      domains: [{ domain: 'git', operations: ['diff'], execute: () => work.promise }] })
    const read = service.request(JSON.stringify({ domain: 'git', operation: 'diff', target, args: {}, intentRevision: 1 }))
    await Promise.resolve(); current = false; work.resolve({ old: true })
    await expect(read).rejects.toBeInstanceOf(NativeBusinessPublicationRetiredError)
    await service.shutdown()
  })

  it('retains failed intent high water and never retries failed metadata reads', async () => {
    const git = domain()
    git.execute = vi.fn(() => { throw new Error('read failed') })
    const service = compose([git])
    await expect(service.request(raw())).rejects.toThrow('read failed')
    expect(service.operationPending).toBe(false)
    expect(() => service.request(raw())).toThrow('Stale')
    expect(git.execute).toHaveBeenCalledTimes(1)
    await service.shutdown()
  })
})
