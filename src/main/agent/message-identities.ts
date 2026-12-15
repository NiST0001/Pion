import type { AgentSession, AgentSessionEvent, ExtensionContext, ExtensionFactory, SessionEntry } from '@earendil-works/pi-coding-agent'
import { PION_MESSAGE_IDENTITY_TYPE, parseMessageIdentity } from '../../shared/message-identities'
import { getDisplaySource, rememberDisplaySource } from './message-display-source'
import type { WireContentPart } from '../../shared/types'
import { NATIVE_USER_APPEND_ENV, nativeUserAppendEvent } from '../../host/native/conversation/history-live-evidence'

const supported = (message: { role: string }) => message.role === 'user' || message.role === 'assistant' || message.role === 'toolResult'
type MessageEntry = Extract<SessionEntry, { type: 'message' }>
type ProjectScopedAgentSessionEvent = Extract<AgentSessionEvent, { type: 'entry_appended' }> & {
  _pionSdkToolEntry: { id: string; message: Record<string, unknown> }
}
function uniqueEntry(branch: SessionEntry[], id: string, message: object, entry: MessageEntry): boolean {
  let ids = 0, objects = 0
  for (const item of branch) {
    if (item.id === id) { ids++; if (item !== entry) return false }
    if (item.type === 'message' && item.message === message) { objects++; if (item !== entry) return false }
  }
  return ids === 1 && objects === 1
}

/** Per actual SDK runtime. Metadata stays outside model context and never alters SDK messages. */
export function createMessageIdentities(runtimeId: string): {
  extension: ExtensionFactory
  attach(session: AgentSession): void
  getCurrentAppend(message: object): MessageEntry | undefined
  /** Qualify the next real append of this exact object at the persistence boundary. */
  expectAppend(message: object, validate: () => boolean): () => MessageEntry | undefined
} {
  const nativeDisplay = process.env[NATIVE_USER_APPEND_ENV] === '1'
  let sequence = 0, generation = 0
  let active = true, disposed = false
  let owner: AgentSession | undefined
  let tokens = new WeakMap<object, string>()
  let attempted = new WeakSet<object>()
  let retired = new WeakSet<object>()
  type Source = { manager: ExtensionContext['sessionManager']; sessionId: string; sessionPath: string | undefined; cwd: string; generation: number }
  type Receipt = Source & { inputId: string; entryId: string; entry: MessageEntry; witness?: () => boolean }
  const pending = new Map<object, Receipt>()
  const identity = ({ inputId, entryId, entry, cwd, sessionId, sessionPath }: Receipt) =>
    parseMessageIdentity({ version: 1, runtimeId, inputId, entryId, role: entry.message.role, cwd, sessionId, sessionPath })
  let expected = new WeakMap<object, () => boolean>()
  // SDK appendEntry emits synchronously. Keep only notices being delivered, including nested appends.
  const confirmed = new Map<string, Receipt>()
  const reset = () => { generation++; pending.clear(); confirmed.clear(); tokens = new WeakMap(); attempted = new WeakSet(); retired = new WeakSet(); expected = new WeakMap() }
  const token = (message: { role: string }) => {
    if (!active || !supported(message) || retired.has(message)) return
    let id = tokens.get(message)
    if (!id) {
      id = `${runtimeId}:message:${++sequence}`
      tokens.set(message, id)
    }
    return id
  }
  const retire = (message: object) => { retired.add(message); pending.delete(message) }
  const extension: ExtensionFactory = pi => {
    pi.on('session_start', () => { reset(); active = !disposed })
    pi.on('session_shutdown', () => { reset(); active = false })
    pi.on('message_start', event => { token(event.message) })
    pi.on('message_end', event => { token(event.message) })
    pi.on('agent_settled', (_event, ctx) => {
      const inputs = [...pending]
      pending.clear() // Consume before reentrant listeners, including failed custom appends.
      const capturedGeneration = generation
      if (!active) return
      for (const [message, receipt] of inputs) {
        try {
          const manager = ctx.sessionManager
          if (!active || capturedGeneration !== generation || receipt.generation !== generation || retired.has(message)
            || owner?.sessionManager !== manager || manager !== receipt.manager || receipt.sessionId !== manager.getSessionId()
            || receipt.sessionPath !== manager.getSessionFile() || receipt.cwd !== manager.getCwd()) continue
          const { entry, entryId } = receipt
          // Re-read the full branch after each append: listeners may navigate or duplicate objects without changing the leaf.
          if (entry.id !== entryId || entry.message !== message || manager.getEntry(entryId) !== entry
            || !uniqueEntry(manager.getBranch(), entryId, message, entry)) { retire(message); continue }
          const data = identity(receipt)
          if (data) {
            confirmed.set(receipt.inputId, receipt)
            try { pi.appendEntry(PION_MESSAGE_IDENTITY_TYPE, data) }
            finally { confirmed.delete(receipt.inputId) }
          }
        } catch { /* Unknown evidence/custom append failure is consumed, never retried. */ }
      }
    })
  }
  const getCurrentAppend = (message: object) => {
    const receipt = pending.get(message)
    if (!receipt || !active || retired.has(message) || receipt.generation !== generation) return
    const { manager, entryId, entry } = receipt
    if (owner?.sessionManager !== manager || receipt.sessionId !== manager.getSessionId()
      || receipt.sessionPath !== manager.getSessionFile() || receipt.cwd !== manager.getCwd()
      || entry.id !== entryId || entry.message !== message || manager.getEntry(entryId) !== entry) return
    return entry
  }
  return { extension, getCurrentAppend, expectAppend(message, validate) {
    if (active && !attempted.has(message)) expected.set(message, validate)
    return () => {
      const entry = pending.get(message)?.witness === validate ? getCurrentAppend(message) : undefined
      return entry && validate() ? entry : undefined
    }
  }, attach(session) {
    if (owner || disposed) return
    owner = session
    const manager = session.sessionManager
    const originalAppend = manager.appendMessage
    const originalSubscribe = session.subscribe
    const originalDispose = session.dispose
    let observing = true
    const subscriptions = new Map<() => void, Parameters<AgentSession['subscribe']>[0]>()
    const current = (source: Source, message: object) => observing && active && !retired.has(message)
      && source.generation === generation && session.sessionManager === manager && source.sessionId === manager.getSessionId()
      && source.sessionPath === manager.getSessionFile() && source.cwd === manager.getCwd()
    const publishUserAppend = (receipt: Receipt, message: object) => {
      const { entry, inputId, entryId, cwd, sessionId, sessionPath } = receipt
      if (!nativeDisplay || entry.message.role !== 'user' || !sessionPath) return
      // The SDK emits message_end before appending and starts the model stream
      // after it returns. Send straight to the live subscribers, not through SDK
      // lifecycle hooks or a later turn/settlement event.
      for (const stop of [...subscriptions.keys()]) {
        const listener = subscriptions.get(stop)
        if (!listener) continue
        try {
          if (!current(receipt, message) || manager.getEntry(entryId) !== entry || entry.id !== entryId
            || entry.message !== message || !uniqueEntry(manager.getBranch(), entryId, message, entry)) return
          const display = nativeUserAppendEvent(entry, message, inputId, { cwd, sessionId, sessionPath, runtimeId })
          if (display && subscriptions.has(stop)) listener(display)
        } catch { /* One failed display subscriber cannot affect persistence or the other subscribers. */ }
      }
    }
    const append: typeof manager.appendMessage = function (this: typeof manager, message) {
      let source: Source | undefined
      let inputId: string | undefined
      let witness: (() => boolean) | undefined
      if (this === manager && observing && active && supported(message)) {
        if (attempted.has(message)) retire(message)
        attempted.add(message)
        inputId = token(message)
        try { source = { manager, sessionId: manager.getSessionId(), sessionPath: manager.getSessionFile(), cwd: manager.getCwd(), generation } }
        catch { /* Preserve the actual SDK call even when metadata is unavailable. */ }
        const validate = expected.get(message)
        expected.delete(message)
        try { if (source && validate?.()) witness = validate }
        catch { /* Invalid private evidence does not affect the SDK append. */ }
      }
      let id: string
      try { id = originalAppend.call(this, message) }
      catch (error) { retire(message); throw error }
      try {
        if (source && inputId && current(source, message)) {
          const entry = manager.getEntry(id)
          if (entry?.type === 'message' && entry.id === id && entry.message === message
            && uniqueEntry(manager.getBranch(), id, message, entry)) {
            const receipt = { ...source, inputId, entryId: id, entry, witness }
            pending.set(message, receipt)
            publishUserAppend(receipt, message)
          }
          else retire(message)
        }
      } catch { retire(message) }
      return id
    }
    const subscribe: AgentSession['subscribe'] = function (this: AgentSession, listener) {
      let listening = observing
      let flushAssistant: (() => void) | undefined
      const unsubscribe = originalSubscribe.call(this, event => {
        if (!observing || !listening) return
        flushAssistant?.()
        // Strip caller-supplied annotations; only this exact append owner mints one.
        if ('_pionSdkToolEntry' in event || '_pionSdkUserAppend' in event || '_pionSdkUserAppendSource' in event
          || '_pionSdkAssistantAppend' in event) {
          const clean = { ...event } as unknown as Record<string, unknown>
          delete clean._pionSdkToolEntry
          delete clean._pionSdkAssistantAppend
          delete clean._pionSdkUserAppend
          delete clean._pionSdkUserAppendSource
          event = clean as unknown as AgentSessionEvent
        }
        let toolEntry: { id: string; message: Record<string, unknown> } | undefined
        // The settled identity notice follows the actual append. Revalidate the
        // exact manager/entry/message now; custom data alone supplies no source.
        try {
          if (event.type === 'entry_appended' && event.entry.type === 'custom'
            && event.entry.customType === PION_MESSAGE_IDENTITY_TYPE) {
            const data = parseMessageIdentity(event.entry.data)
            const receipt = data && confirmed.get(data.inputId)
            if (receipt && active && receipt.generation === generation && data?.runtimeId === runtimeId
              && data.entryId === receipt.entryId && !retired.has(receipt.entry.message)
              && owner?.sessionManager === receipt.manager && manager === receipt.manager
              && receipt.sessionId === manager.getSessionId() && receipt.sessionPath === manager.getSessionFile()
              && receipt.cwd === manager.getCwd() && manager.getEntry(receipt.entryId) === receipt.entry
              && uniqueEntry(manager.getBranch(), receipt.entryId, receipt.entry.message, receipt.entry)) {
              const message = receipt.entry.message
              if ((message.role === 'assistant' || message.role === 'toolResult')
                && !('widgetKey' in message) && !('widgetLines' in message)
                && !(Array.isArray(message.content) && message.content.some(part => 'widgetKey' in part || 'widgetLines' in part))) {
                const content: WireContentPart[] = typeof message.content === 'string'
                  ? (message.role === 'toolResult' ? [{ type: 'text', text: message.content }] : [])
                  : message.content.flatMap<WireContentPart>(part => part.type === 'text' && message.role === 'toolResult'
                    ? [{ type: 'text', text: part.text }]
                    : part.type === 'toolCall' && message.role === 'assistant'
                      ? [{ type: 'toolCall', id: part.id, name: part.name }] : [])
                toolEntry = { id: receipt.entryId, message: { role: message.role, content,
                  ...(message.role === 'toolResult' ? { toolCallId: message.toolCallId, isError: message.isError } : {}) } }
              }
            }
          }
        } catch { /* Unknown display evidence preserves the original event. */ }
        if (toolEntry && event.type === 'entry_appended') {
          const projected: ProjectScopedAgentSessionEvent = { ...event, _pionSdkToolEntry: toolEntry }
          listener(projected)
          return
        }
        if (event.type === 'message_start' || event.type === 'message_end') {
          const source = event.message
          const inputId = token(getDisplaySource(source))
          const packet = event as typeof event & { parentToolCallId?: unknown }
          const appendSource = nativeDisplay && event.message.role === 'user' && packet.parentToolCallId == null
            ? { _pionSdkUserAppendSource: true } : undefined
          if (inputId) {
            const message = { ...event.message, _pionEntryInputId: inputId }
            rememberDisplaySource(message, event.message)
            const display = { ...event, ...appendSource, message }
            if (nativeDisplay && event.type === 'message_end' && source.role === 'assistant' && packet.parentToolCallId == null) {
              // Pi emits the final first, then synchronously appends that exact object.
              // Send the same final once, after append or before the next SDK event.
              const flush = () => {
                if (flushAssistant !== flush || !observing || !listening) return
                flushAssistant = undefined
                const receipt = pending.get(source)
                let data
                try {
                  if (receipt?.inputId === inputId && getCurrentAppend(source) === receipt.entry) data = identity(receipt)
                } catch { /* The final still belongs to the live row when append evidence is unavailable. */ }
                const final = data ? { ...display, _pionSdkAssistantAppend: data } : display
                listener(final)
              }
              flushAssistant = flush
              queueMicrotask(flush)
            } else listener(display)
            return
          }
          if (appendSource) {
            listener({ ...event, ...appendSource })
            return
          }
        }
        listener(event)
      })
      const stop = function (this: unknown) {
        if (!listening) return
        listening = false
        subscriptions.delete(stop)
        unsubscribe.call(this)
      }
      if (listening && observing) subscriptions.set(stop, listener)
      else { listening = false; unsubscribe.call(this) }
      return stop
    }
    const dispose: AgentSession['dispose'] = function (this: AgentSession) {
      if (!observing) return
      observing = false; disposed = true; active = false; reset()
      for (const unsubscribe of subscriptions.keys()) {
        try { unsubscribe.call(this) } catch { console.warn('[message-identities] subscription cleanup failed') }
      }
      if (manager.appendMessage === append) manager.appendMessage = originalAppend
      if (session.subscribe === subscribe) session.subscribe = originalSubscribe
      if (session.dispose === dispose) session.dispose = originalDispose
      originalDispose.call(this)
    }
    manager.appendMessage = append
    session.subscribe = subscribe
    session.dispose = dispose
  } }
}
