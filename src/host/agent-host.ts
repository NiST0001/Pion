/** Plain Node owner view used by AgentBridge. The composition root creates
 * this object and its frame identity independently of all RPC payloads.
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
 * The native clipboard composition retains the original async operation until
 * a genuine interface ACK or actual document closure.
 */
export interface AgentHostServices {
  /** Host-owned opt-in for scoped events from already-owned inactive backends. */
  readonly nativeScopedEvents?: boolean
  readonly bots?: Pick<import('../main/bots/collection').BotCollection, 'channel' | 'sessionDirectory' | 'botIdForSession'>
  /** Caller identity belongs to the backend owning FD3, independent of the foreground tab. */
  readonly creation?: {
    enabled(): boolean
    call(source: { cwd: string; sessionPath?: string; sessionId?: string }, command: import('../shared/creation').CreationCommand): Promise<unknown>
  }
  /** Native auth uses an independent global challenge owner; never auto-open URLs. */
  readonly nativeProviderAuth?: boolean
  userDataPath(): string
  /** Stable SDK root for this bridge; independent of the Oneiron userData directory. */
  sdkAgentDirPath(): string
  writeClipboardText(text: string, privateSource?: { lastReplySource: object; context: object; assertCurrent(): void }): void | Promise<void>
  openExternal(url: string): Promise<void>
}
