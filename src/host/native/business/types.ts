import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'

/** Private composition ports, never an IPC channel name supplied by a caller. */
export type NativeBusinessDomainName = import('../../../shared/desktop-protocol/native-business').NativeBusinessDomainName
export interface NativeBusinessContext {
  readonly target: NativeConversationTarget | null
  readonly ownerId: number
  readonly intentRevision: number
  /** Recheck connection and, where present, exact selected target after every await. */
  assertCurrent(): void
}
/** A successful Store/SDK write may outlive its display owner or follow-up read.
 * Keep the write successful; the UI can explicitly refresh its current projection. */
export interface NativeBusinessWriteCompleted { operationCompleted: true }
/** Actual G1 response framing, shared by adapter pagination. */
export function nativeBusinessPageFits(context: NativeBusinessContext, domain: NativeBusinessDomainName, operation: string, payload: unknown): boolean {
  return Buffer.byteLength(JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true,
    value: { domain, operation, target: context.target, intentRevision: context.intentRevision, payload } }), 'utf8') <= 1024 * 1024
}
export async function publishNativeBusinessWrite<T>(publish: () => T | Promise<T>): Promise<T | NativeBusinessWriteCompleted> {
  try { return await publish() } catch { return { operationCompleted: true } }
}

export interface NativeBusinessDomain {
  readonly domain: NativeBusinessDomainName
  readonly operations: readonly string[]
  /** Args are plain data from the outer duplicate-key-preserving JSON parser. */
  parse(operation: string, args: unknown): unknown
  execute(operation: string, args: unknown, context: NativeBusinessContext): unknown | Promise<unknown>
  /** Synchronous lane derived from a privately verified existing resource, never a caller's route. */
  captureLane?(operation: string, args: unknown): string
  /** Only domain-owned pending work; injected services keep composition ownership. */
  retire?(): void
  shutdown?(): Promise<void>
}
