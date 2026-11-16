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
