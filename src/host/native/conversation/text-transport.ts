import { randomUUID } from 'node:crypto'
import { isDeepStrictEqual } from 'node:util'
import { AGENT_FRAME_BYTES, agentResponseBytes, jsonChunkEnd } from '../../frame-codec'
import type { ParsedAgentRequest } from '../../../shared/desktop-protocol/agent'
import { assertNativeTextUnicode, parseNativeTextParams, textField,
  type NativeTextMethod, type NativeTextOperation, type NativeTextTarget } from '../../../shared/desktop-protocol/native-text-transport'

/** A long draft can stay inline whenever the complete reply fits, including JSON escapes. */
export function needsTextDownload(value: unknown, text: string): boolean {
  return text.length > AGENT_FRAME_BYTES || agentResponseBytes(value) > AGENT_FRAME_BYTES
}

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
    return this.requestParsed(method, parseNativeTextParams(method, raw))
  }
  requestParsed(method: NativeTextMethod, p: Record<string, unknown>): unknown {
    this.assertCurrent()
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
    const overhead = agentResponseBytes({ id, sequence: e.sequence + 1, text: '', done: false })
    const end = jsonChunkEnd(e.text, e.offset, AGENT_FRAME_BYTES - overhead)
    const text = e.text.slice(e.offset, end); e.offset = end; e.sequence++
    return { id, sequence: e.sequence, text, done: end === e.text.length }
  }
  resolve(request: Extract<ParsedAgentRequest, { method: NativeTextOperation }>) {
    const ref = request.method === 'conversation.send' ? request.params.message : request.params.text
    if (typeof ref === 'string') return
    const id = ref.textReceipt
    const e = this.get(id, request.params.target)
    // G1 already projected the non-text fields. Compare those exact fields with the upload.
    if (e.busy || e.operation !== request.method || e.text === undefined
      || !isDeepStrictEqual(e.params, { ...request.params, [textField(request.method)]: '' })) {
      throw new Error('Text receipt retired')
    }
    e.busy = true
    const resolved = request.method === 'conversation.send'
      ? { ...request, params: { ...request.params, message: e.text } }
      : { ...request, params: { ...request.params, text: e.text } }
    return { request: resolved, settle: () => { this.entries.delete(id) } }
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
