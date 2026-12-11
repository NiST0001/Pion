import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual } from 'node:util'
import { assertNativeTextUnicode, parseNativeTextParams, receiptPayload, textField,
  type NativeTextMethod, type NativeTextOperation, type NativeTextTarget } from '../../../shared/desktop-protocol/native-text-transport'

interface Entry { target: NativeTextTarget; guard(): void; operation?: NativeTextOperation; params?: Record<string, unknown>;
  chunks: string[]; text?: string; sequence: number; offset: number; busy: boolean }
/** Private connection-local storage. No raw text publication, files, leases or background work. */
export class NativeTextTransport {
  private entries = new Map<string, Entry>()
  constructor(private assertCurrent: () => void,
    private capture: (operation: NativeTextOperation | 'drafts.load' | 'queue.edit', params: Record<string, unknown>) => () => void) {}
  private get(id: string, target: unknown): Entry {
    this.assertCurrent()
    const e = this.entries.get(id)
    if (!e || !isDeepStrictEqual(e.target, target)) throw new Error('Text source unavailable')
    try { e.guard() } catch (error) { this.entries.delete(id); throw error }
    return e
  }
  request(method: NativeTextMethod, raw: string): unknown {
    this.assertCurrent()
    const p = parseNativeTextParams(method, raw)
    if (method === 'session.text.begin') {
      const operation = p.operation as NativeTextOperation, params = p.params as Record<string, unknown>
      const guard = this.capture(operation, params); guard()
      const id = `text-${randomUUID()}`
      this.entries.set(id, { target: params.target as NativeTextTarget, operation, params, guard,
        chunks: [], sequence: 0, offset: 0, busy: false })
      return { id }
    }
    const id = p.id as string, e = this.get(id, p.target)
    if (e.busy) throw new Error('Text operation pending')
    if (method === 'session.text.release') { this.entries.delete(id); return { released: true } }
    if (p.sequence !== e.sequence) throw new Error('Text sequence retired')
    if (method === 'session.text.append') {
      if (!e.operation || e.text !== undefined) throw new Error('Text upload complete')
      e.chunks.push(p.text as string); e.sequence++
      return { sequence: e.sequence }
    }
    if (method === 'session.text.finish') {
      if (!e.operation || e.text !== undefined) throw new Error('Text upload complete')
      e.text = e.chunks.join(''); e.chunks = []
      return { id }
    }
    if (e.operation || e.text === undefined) throw new Error('Text download unavailable')
    let end = e.offset, low = e.offset + 1, high = Math.min(e.text.length, e.offset + 1024 * 1024)
    while (low <= high) {
      const mid = Math.floor((low + high) / 2)
      const bytes = Buffer.byteLength(JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true,
        value: { id, sequence: e.sequence + 1, text: e.text.slice(e.offset, mid), done: mid === e.text.length } }))
      if (bytes <= 1024 * 1024) { end = mid; low = mid + 1 } else high = mid - 1
    }
    if (end < e.text.length && /[\uD800-\uDBFF]/u.test(e.text[end - 1]!)) end--
    const text = e.text.slice(e.offset, end); e.offset = end; e.sequence++
    return { id, sequence: e.sequence, text, done: end === e.text.length }
  }
  resolve(method: NativeTextOperation, params: unknown): { params: Record<string, unknown>; settle(accepted: boolean): void } | undefined {
    const ref = receiptPayload(method, params)
    if (!ref) return
    const e = this.get(ref.id, ref.original.target)
    if (e.busy || e.operation !== method || e.text === undefined || !isDeepStrictEqual(e.params, ref.original)) throw new Error('Text receipt retired')
    e.busy = true
    return { params: { ...ref.original, [textField(method)]: e.text }, settle: (_accepted) => {
      // Actual operation settlement retires this one-shot preparation. Its accepted
      // fact belongs to the existing operation; failures leave the caller's draft intact.
      this.entries.delete(ref.id)
    } }
  }
  download(params: Record<string, unknown>, text: string, operation: 'drafts.load' | 'queue.edit' = 'drafts.load'): { textReceipt: string } {
    this.assertCurrent()
    const guard = this.capture(operation, params); guard()
    // Check the complete source before issuing a receipt: serde_json rejects lone
    // surrogates. The current String-based consumer has no opaque-source roundtrip;
    // fail this read explicitly, preserving the stored source and creating no transfer.
    assertNativeTextUnicode(text)
    const id = `text-${randomUUID()}`
    this.entries.set(id, { target: params.target as NativeTextTarget, guard, chunks: [], text,
      sequence: 0, offset: 0, busy: false })
    return { textReceipt: id }
  }
  retireStale(): void {
    for (const [id, entry] of this.entries) {
      if (entry.busy) continue
      try { entry.guard() } catch { this.entries.delete(id) }
    }
  }
  retire(): void { this.entries.clear() }
}
