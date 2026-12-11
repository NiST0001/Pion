import { describe, expect, it } from 'vitest'
import { parseNativeP4GitArgs } from '../../../../src/shared/desktop-protocol/native-p4-git'

const source = { root: '/repo', stamp: 'stamp', revision: 'revision', snapshotId: 'snapshot' }
const confirmed = { ...source, confirmed: true, sideEffectsConfirmed: true }

describe('Git review shared schema without duplicate software gates', () => {
  it('accepts every nonnegative safe integer history offset and extension fields', () => {
    for (const offset of [0, 0x7fff_ffff, 0x1_0000_0000, Number.MAX_SAFE_INTEGER]) {
      const cursor = { revision: 'a'.repeat(64), offset }
      expect(parseNativeP4GitArgs('history', { cursor: { ...cursor, extra: true }, extra: true })).toEqual({ cursor })
    }
    for (const offset of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1, Infinity, NaN]) {
      expect(() => parseNativeP4GitArgs('history', { cursor: { revision: 'a'.repeat(64), offset } })).toThrow()
    }
  })

  it('preserves complete content, control characters and the actual receipt string', () => {
    const args = { ...confirmed, path: 'src/a', strategy: 'content', content: `${'界'.repeat(400_000)}\0\u0001\r\n`, reviewReceipt: `${'receipt'.repeat(100)}\0`, extra: true }
    expect(parseNativeP4GitArgs('resolveConflict', args)).toBe(args)
    expect(parseNativeP4GitArgs('resolveConflict', { ...args, content: '' })).toEqual({ ...args, content: '' })
    for (const patch of [{ content: null }, { reviewReceipt: null }, { confirmed: false }, { sideEffectsConfirmed: false }, { path: '../other' }]) {
      expect(() => parseNativeP4GitArgs('resolveConflict', { ...args, ...patch })).toThrow()
    }
    const missing = { ...args } as Partial<typeof args>
    delete missing.reviewReceipt
    expect(() => parseNativeP4GitArgs('resolveConflict', missing)).toThrow()
  })

  it('accepts extra metadata while keeping selection path, digest and receipt fields', () => {
    const args = { ...confirmed, path: 'src/a', action: 'stage', reviewReceipt: 'r'.repeat(200), patchDigest: 'b'.repeat(64), patchBytes: 10, hunkId: null, lineIds: ['added'], extra: true }
    expect(parseNativeP4GitArgs('applySelection', args)).toBe(args)
    for (const patch of [{ patchDigest: 'bad' }, { reviewReceipt: null }, { path: '../other' }, { confirmed: false }]) {
      expect(() => parseNativeP4GitArgs('applySelection', { ...args, ...patch })).toThrow()
    }
    expect(parseNativeP4GitArgs('status', { extra: true })).toEqual({})
    expect(parseNativeP4GitArgs('diff', { snapshotId: 's', stamp: 's', revision: 'r', path: 'src/a', scope: 'unstaged', extra: true })).toEqual({ snapshotId: 's', stamp: 's', revision: 'r', path: 'src/a', scope: 'unstaged' })
  })
})
