import { describe, expect, it } from 'vitest'
import {
  negotiateDesktopHello,
  parseDesktopHello, parseDesktopJson,
} from '../../../src/shared/desktop-protocol/handshake'

const offer = (major = 1, minor = 0, supported = ['control'], required = ['control']) => ({ major, minor, supported, required })
const hello = (versions = [offer()]) => JSON.stringify({ kind: 'desktop-hello', bootstrap: 1, versions })

describe('desktop candidate bootstrap handshake', () => {
  it('selects the highest exact common version and symmetric family intersection', () => {
    const a = hello([offer(1, 0), offer(2, 1, ['control', 'events', 'optional'], ['control', 'events'])])
    const b = hello([offer(2, 0), offer(2, 1, ['events', 'control', 'other'], ['events', 'control'])])
    const expected = { ok: true, version: { major: 2, minor: 1 }, families: ['control', 'events'] }
    expect(negotiateDesktopHello(a, b)).toEqual(expected)
    expect(negotiateDesktopHello(b, a)).toEqual(expected)
    expect(negotiateDesktopHello(hello([offer(1, 0)]), hello([offer(1, 1)]))).toEqual({ ok: false, error: 'no-common-version' })
  })

  it('fails missing requirements at the selected version without falling back', () => {
    const a = hello([offer(1, 0), offer(2, 0, ['control', 'events'], ['control', 'events'])])
    const b = hello([offer(1, 0), offer(2, 0)])
    expect(negotiateDesktopHello(a, b)).toEqual({ ok: false, error: 'missing-required-family' })
    expect(negotiateDesktopHello(b, a)).toEqual({ ok: false, error: 'missing-required-family' })
  })

  it('rejects unknown, missing, duplicate and escaped duplicate keys at every level', () => {
    const valid = hello()
    for (const text of [
      valid.replace('"kind":', '"extra":0,"kind":'),
      valid.replace('"major":1', '"major":1,"extra":0'),
      valid.replace('"bootstrap":1,', ''),
      valid.replace('"bootstrap":1', '"bootstrap":1,"bootstrap":1'),
      valid.replace('"major":1', '"major":1,"\\u006dajor":1'),
      valid.replace('"kind":', '"owner":"untrusted","kind":'),
      valid.replace('"kind":', '"token":"untrusted","kind":'),
      '{}', '[]', 'null', '{',
    ]) expect(parseDesktopHello(text)).toEqual({ ok: false, error: 'invalid-hello' })
  })

  it('walks deep arrays and objects without decoding string bodies twice', () => {
    const deep = '['.repeat(12_000) + '{"ok":true}' + ']'.repeat(12_000)
    const body = JSON.stringify('a"\\\n🌿'.repeat(10_000))
    const raw = `{"body":${body},"nested":[{},[],${deep}],"next":{"a":1}}`
    expect(parseDesktopJson(raw).ok).toBe(true)
    expect(parseDesktopJson(raw.replace('"a":1', '"a":1,"\\u0061":2')).ok).toBe(false)
    expect(parseDesktopJson(raw.replace('"a":1', '"a":1e0')).ok).toBe(false)
  })

  it('requires exact canonical safe integers and unique versions', () => {
    const valid = hello()
    for (const literal of ['-1', '-0', '1.0', '1e0', '9007199254740992', '1.0000000000000001']) {
      expect(parseDesktopHello(valid.replace('"major":1', `"major":${literal}`)).ok).toBe(false)
    }
    expect(parseDesktopHello(valid.replace('"major":1', '"major":0')).ok).toBe(false)
    expect(parseDesktopHello(valid.replace('"minor":0', '"minor":-1')).ok).toBe(false)
    expect(parseDesktopHello(valid.replace('"bootstrap":1', '"bootstrap":2')).ok).toBe(false)
    expect(parseDesktopHello(hello([offer(), offer()])).ok).toBe(false)
    expect(parseDesktopHello(hello([offer(Number.MAX_SAFE_INTEGER, Number.MAX_SAFE_INTEGER)])).ok).toBe(true)
  })

  it('accepts former product quotas and requires distinct valid declared requirements', () => {
    expect(parseDesktopHello(' '.repeat(1024 * 1024 + 1)).ok).toBe(false)
    expect(parseDesktopHello(hello([])).ok).toBe(false)
    expect(parseDesktopHello(hello(Array.from({ length: 65 }, (_, i) => offer(i + 1)))).ok).toBe(true)
    const many = ['control', ...Array.from({ length: 65 }, (_, i) => `f${i}`)]
    expect(parseDesktopHello(hello([offer(1, 0, many)])).ok).toBe(true)
    for (const invalid of [
      offer(1, 0, ['control', 'control']), offer(1, 0, ['control'], ['control', 'control']),
      offer(1, 0, ['control', 'Bad']), offer(1, 0, ['control', '']), offer(1, 0, ['control', '\ud800']),
      offer(1, 0, ['control'], []), offer(1, 0, ['control', 'events'], ['events']),
      offer(1, 0, ['control'], ['control', 'events']),
    ]) expect(parseDesktopHello(hello([invalid])).ok).toBe(false)
    expect(parseDesktopHello(hello([offer(1, 0, ['control', 'a'.repeat(129)])])).ok).toBe(true)
  })

  it('accepts only primitive JSON text and never accesses supplied objects', () => {
    let reads = 0
    const dangerous = new Proxy({}, { get() { reads++; throw new Error('getter') }, ownKeys() { reads++; throw new Error('proxy') } })
    expect(parseDesktopHello(dangerous)).toEqual({ ok: false, error: 'invalid-hello' })
    expect(negotiateDesktopHello(hello(), dangerous)).toEqual({ ok: false, error: 'invalid-hello' })
    expect(reads).toBe(0)
  })
})
