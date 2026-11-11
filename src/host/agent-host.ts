/** Transitional owner view matching only the identity/liveness facts used by
 * AgentBridge. The composition root owns this object and its frame identity;
 * it must never be constructed from an untrusted RPC payload.
 */
export interface AgentHostWindow {
  isDestroyed(): boolean
  readonly webContents: {
    readonly id: number
    readonly mainFrame: { readonly detached: boolean }
    isDestroyed(): boolean
    send(channel: string, ...args: unknown[]): void
  }
}

/** Explicit services supplied by the composition root, without a fallback profile.
 * Electron keeps its synchronous port; native composition retains the original
 * async operation until a genuine interface ACK or actual document closure.
 */
export interface AgentHostServices {
  /** Host-owned opt-in for scoped events from already-owned inactive backends. */
  readonly nativeScopedEvents?: boolean
  /** Native auth uses an independent global challenge owner; never auto-open URLs. */
  readonly nativeProviderAuth?: boolean
  userDataPath(): string
  /** Stable SDK root for this bridge; independent of the Pion userData directory. */
  sdkAgentDirPath(): string
  writeClipboardText(text: string, privateSource?: { lastReplySource: object; context: object; assertCurrent(): void }): void | Promise<void>
  openExternal(url: string): Promise<void>
}
