import { describe, expect, it, vi } from 'vitest'
import { createNativeBusinessService, NativeBusinessPublicationRetiredError } from '../../src/host/native-business'
import type { NativeBusinessDomain } from '../../src/host/native-business-types'
import { parseNativeBusinessRequest } from '../../src/shared/desktop-protocol/native-business'

const target = { cwd: '/project', sessionPath: '/project/session.jsonl', sessionId: 'session', selectionRevision: 1 }
const raw = (intentRevision = 1, domain = 'git', args: unknown = {}) => JSON.stringify({ domain,
  operation: 'read', target, args, intentRevision })
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function domain(name: NativeBusinessDomain['domain'] = 'git'): NativeBusinessDomain {
  return { domain: name, operations: ['read'], parse: vi.fn((_operation, args) => args),
    execute: vi.fn(() => ({ value: 'existing adapter' })), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
}
const compose = (domains: NativeBusinessDomain[], assertTarget = (_target: typeof target): void => {}) =>
  createNativeBusinessService({ domains, ownerId: 1, assertCurrent() {}, assertTarget })

describe('native business strict composition router', () => {
  it('rejects unknown fields, decoded duplicates, route injection and bounded grammar violations', () => {
    expect(parseNativeBusinessRequest(raw()).target).toEqual(target)
    const invalid = [JSON.parse(raw()), raw().replace('"intentRevision":1', '"intentRevision":1,"intentRevis\\u0069on":2'),
      raw().replace('"intentRevision":1', '"intentRevision":1.0'),
      raw().replace('"selectionRevision":1', '"selectionRevision":0'),
      raw().replace('"args":{}', '"args":{},"channel":"agent.send"'),
      raw(1, 'git', { nested: { callback: 'invoke' } }), raw(1, 'git', Array(4096).fill(null)),
      raw(1, 'git', { a: { b: { c: { d: { e: { f: { g: {} } } } } } } }),
      raw(1, 'git', '界'.repeat(33000))]
    for (const input of invalid) expect(() => parseNativeBusinessRequest(input)).toThrow()
  })

  it('uses only registered operations and preserves original target and owner context', async () => {
    const git = domain()
    const service = compose([git])
    expect(git.parse).not.toHaveBeenCalled()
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

  it('rejects stale publication without changing completed mutation facts and drains before shutdown', async () => {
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
    const rejected = expect(request).rejects.toBeInstanceOf(NativeBusinessPublicationRetiredError)
    await Promise.resolve()
    selection = 3 // A→B→A retains a new selection incarnation.
    const close = service.shutdown()
    expect(service.operationPending).toBe(true)
    expect(git.shutdown).not.toHaveBeenCalled()
    expect(() => service.request(raw(2))).toThrow('retired')
    work.resolve({ mutated: true })
    await rejected
    await close
    expect(git.execute).toHaveBeenCalledTimes(1)
    expect(git.retire).toHaveBeenCalledTimes(1)
    expect(git.shutdown).toHaveBeenCalledTimes(1)
    expect(service.shutdown()).toBe(close)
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
