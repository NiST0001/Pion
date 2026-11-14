/** Global target:null domain. Pull pages carry real core update sequences only.
 * A cursor continues an immutable bounded delta/reset, including its final suffix.
 * Clients consume every cursor before using sequence as the next `after`.
 * Only the first packet carries reset/lostOutput from the core read result:
 * initialization resets without loss unless the tail was actually truncated;
 * contiguous updates preserve VT state, journal gaps explicitly reset with loss.
 */
export const NATIVE_P6_TERMINAL_OPERATIONS = ['snapshot', 'open', 'read', 'write', 'resize', 'close'] as const
export const NATIVE_TERMINAL_PAGE_BYTES = 16 * 1024
export const NATIVE_TERMINAL_INPUT_BYTES = 16 * 1024
export interface NativeTerminalSummary {
  terminalId: string; cwd: string; shell: string; sequence: number; exitCode: number | null
}
export interface NativeTerminalOperations {
  snapshot: Record<string, never>
  open: { cwd: string; cols: number; rows: number }
  read: { terminalId: string; after: number; cursor?: string }
  write: { terminalId: string; data: string }
  resize: { terminalId: string; cols: number; rows: number }
  close: { terminalId: string }
}
export type NativeTerminalOperation = keyof NativeTerminalOperations
export interface NativeTerminalOutput {
  kind: 'output'; terminalId: string; sequence: number; data: string
  reset: boolean; lostOutput: boolean; exitCode: number | null; cursor: string | null
}
export type NativeTerminalResponse =
  | { kind: 'snapshot'; terminals: NativeTerminalSummary[]; available: boolean }
  | { kind: 'opened'; terminal: NativeTerminalSummary }
  | NativeTerminalOutput
  | { kind: 'written' | 'resized' | 'closed'; terminalId: string }

const encoder = new TextEncoder()
const size = (v: unknown): v is number => Number.isSafeInteger(v) && Number(v) >= 2 && Number(v) <= 500
const id = (v: unknown): v is string => typeof v === 'string' && /^[a-zA-Z0-9-]{1,128}$/.test(v)
function validText(v: unknown, max: number): v is string {
  return typeof v === 'string' && v.length <= max && encoder.encode(v).length <= max
    && !/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(v)
}
/** Reject inherited/accessor/symbol/extra keys even at direct adapter entry. */
export function parseNativeTerminalInput<K extends NativeTerminalOperation>(operation: K, input: unknown): NativeTerminalOperations[K] {
  const fail = (): never => { throw new Error('terminal.invalid-input') }
  if (!input || typeof input !== 'object' || Array.isArray(input)) return fail()
  const proto = Object.getPrototypeOf(input)
  if (proto !== Object.prototype && proto !== null) return fail()
  const keys: Record<NativeTerminalOperation, readonly string[]> = {
    snapshot: [], open: ['cwd', 'cols', 'rows'], read: ['terminalId', 'after', 'cursor'],
    write: ['terminalId', 'data'], resize: ['terminalId', 'cols', 'rows'], close: ['terminalId']
  }
  if (!Object.hasOwn(keys, operation)) return fail()
  const allowed = keys[operation]
  const names = Reflect.ownKeys(input)
  if (names.some(k => typeof k !== 'string' || !allowed.includes(k)
    || !Object.hasOwn(Object.getOwnPropertyDescriptor(input, k)!, 'value'))) return fail()
  if (allowed.some(k => k !== 'cursor' && !Object.hasOwn(input, k))) return fail()
  const v = input as Record<string, unknown>
  const valid = operation === 'snapshot'
    || operation === 'open' && validText(v.cwd, 4096) && v.cwd.length > 0 && !/[\u0000-\u001f\u007f]/.test(v.cwd) && size(v.cols) && size(v.rows)
    || operation === 'read' && id(v.terminalId) && Number.isSafeInteger(v.after) && Number(v.after) >= 0
      && (!Object.hasOwn(v, 'cursor') || id(v.cursor))
    || operation === 'write' && id(v.terminalId) && validText(v.data, NATIVE_TERMINAL_INPUT_BYTES) && v.data.length > 0
    || operation === 'resize' && id(v.terminalId) && size(v.cols) && size(v.rows)
    || operation === 'close' && id(v.terminalId)
  if (!valid) return fail()
  // Copy data descriptors; later caller mutation cannot change a validated request.
  return { ...v } as unknown as NativeTerminalOperations[K]
}
