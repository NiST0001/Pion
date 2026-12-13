import { AGENT_FRAME_BYTES, agentResponseBytes } from '../../frame-codec'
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
export function nativeBusinessHeadroom(context: NativeBusinessContext, domain: NativeBusinessDomainName, operation: string, payload: unknown) {
  return AGENT_FRAME_BYTES - agentResponseBytes({ domain, operation, target: context.target, intentRevision: context.intentRevision, payload })
}
/** Charge the page shell once, then one element per participating array.
 * A single oversized row is still delivered via G1 response chunks. */
export function nativeBusinessPageBudget(context: NativeBusinessContext, domain: NativeBusinessDomainName, operation: string, payload: unknown) {
  let remaining = nativeBusinessHeadroom(context, domain, operation, payload)
  return (index: number, ...rows: unknown[]): boolean => {
    for (const row of rows) {
      if (row !== undefined) remaining -= Buffer.byteLength(JSON.stringify(row)) + Number(index !== 0)
    }
    return index === 0 || remaining >= 0
  }
}
export async function publishNativeBusinessWrite<T>(publish: () => T | Promise<T>): Promise<T | NativeBusinessWriteCompleted> {
  try { return await publish() } catch { return { operationCompleted: true } }
}

export interface NativeBusinessDomain {
  readonly domain: NativeBusinessDomainName
  readonly operations: readonly string[]
  /** Parse operation fields here, once for both direct and registered callers. */
  execute(operation: string, args: unknown, context: NativeBusinessContext): unknown | Promise<unknown>
  /** Synchronous lane derived from a privately verified existing resource, never a caller's route. */
  captureLane?(operation: string, args: unknown): string
  /** Only domain-owned pending work; injected services keep composition ownership. */
  retire?(): void
  shutdown?(): Promise<void>
}
