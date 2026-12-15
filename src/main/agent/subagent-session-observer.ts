import { randomUUID } from 'node:crypto'
import {
  SUBAGENT_SESSION_RETENTION_MS, SUBAGENT_SESSION_SOURCE,
  SUBAGENT_SESSION_WIDGET_KEY, type SubagentSessionNotice, type SubagentSessionRow, type SubagentSessionStatus
} from '../../shared/subagent-sessions'

export interface SubagentSessionObserver {
  event(event: unknown): void
  running(): void
  cancelling(): void
  finish(status: 'completed' | 'failed' | 'aborted'): void
}
export interface SubagentSessionPublisher {
  begin(task: { name: string }, parentToolCallId: string): SubagentSessionObserver | undefined
  halt(): void
}
interface DisplayContext {
  mode?: string
  cwd: string
  sessionManager: { getSessionId(): string; getSessionFile(): string | undefined }
  ui: { setWidget(key: string, lines: string[]): void }
}
const identity = (value: unknown): value is string => typeof value === 'string' && value.length > 0 && !value.includes('\0')
const object = (value: unknown): Record<string, unknown> | undefined => value !== null && typeof value === 'object' ? value as Record<string, unknown> : undefined

/** Best-effort display side channel; main admits snapshots by real parent receipt.
 * It does not add tools, model calls, authorization or history.
 * Widget key/nonce are routing fences, not authentication against same-process plugins.
 * Local slots retain true terminal tracking for the same TTL as main. */
export function createSubagentSessionPublisher(options: {
  nonce: string | undefined
  createContext(): DisplayContext | undefined
  now?: () => number
}): SubagentSessionPublisher {
  const runtimeId = randomUUID()
  const live = new Set<{ cancel(): void; halt(): void }>()
  const slots = new Map<object, number | undefined>()
  let clock = 0
  const time = () => {
    const value = (options.now ?? (() => performance.now()))()
    if (Number.isFinite(value)) clock = Math.max(clock, value)
    return clock
  }
  let halted = false
  type CapturedContext = { ui: DisplayContext['ui']; manager: DisplayContext['sessionManager']; cwd: string; sessionId: string; path?: string }
  const capture = (parentToolCallId: string): CapturedContext | undefined => {
    if (halted || !identity(options.nonce) || !identity(runtimeId) || !identity(parentToolCallId)) return
    const ctx = options.createContext()
    if (!ctx || ctx.mode !== 'rpc') return
    // Real command contexts expose live getters: capture the actual UI/manager,
    // not getters that could silently resolve a replacement client at begin.
    const ui = ctx.ui, manager = ctx.sessionManager, cwd = ctx.cwd
    const sessionId = manager.getSessionId(), path = manager.getSessionFile()
    if (!identity(cwd) || !identity(sessionId) || (path !== undefined && !identity(path))) return
    return { ui, manager, cwd, sessionId, path }
  }
  // The same real manager/session may learn its file after first publication.
  // Keep the original absent producer path; main binds only the display path.
  const sameContext = (a: CapturedContext, b: CapturedContext) => a.cwd === b.cwd && a.sessionId === b.sessionId && (a.path === undefined || a.path === b.path)
    && a.manager === b.manager && a.ui === b.ui
  const prune = () => {
    const now = time()
    for (const [slot, deadline] of slots) if (deadline !== undefined && now >= deadline) slots.delete(slot)
  }
  return {
    begin(task, parentToolCallId) {
      try {
        prune()
        const captured = capture(parentToolCallId)
        if (!captured) return undefined
        const parentSessionId = captured.sessionId
        const parentSessionPath = captured.path
        const notice: SubagentSessionNotice = {
          version: 1, nonce: options.nonce!, source: SUBAGENT_SESSION_SOURCE, runtimeId, id: randomUUID(),
          parentToolCallId, parentSessionId, ...(parentSessionPath !== undefined ? { parentSessionPath } : {}),
          cwd: captured.cwd, name: typeof task.name === 'string' && task.name.length ? task.name : '子代理',
          revision: 0, status: 'starting', truncated: false, rows: []
        }
        let timer: ReturnType<typeof setTimeout> | undefined
        let closed = false
        let finished = false
        let sequence = 0
        let assistantId = ''
        // Keep only the projected text and real tool identities.
        const toolIds = new Map<string, string>()
        const safe = (fn: () => void) => { try { fn() } catch { /* UI must never affect execution or usage. */ } }
        const close = () => { if (timer) clearTimeout(timer); timer = undefined; closed = true; notice.rows = []; toolIds.clear() }
        const flush = (): boolean => {
          try {
            if (timer) clearTimeout(timer)
            timer = undefined
            if (closed || halted) return false
            const current = capture(parentToolCallId)
            if (!current || !sameContext(captured, current)) { close(); return false }
            notice.revision++
            const packet = JSON.stringify(notice)
            captured.ui.setWidget(SUBAGENT_SESSION_WIDGET_KEY, [packet])
            return true
          } catch { close(); return false }
        }
        const schedule = () => { if (!closed && !halted && !timer) timer = setTimeout(flush, 100) }
        const row = (id: string, kind: SubagentSessionRow['kind'], text: string, extra: Partial<SubagentSessionRow> = {}) => {
          const existing = notice.rows.find((item) => item.id === id)
          if (existing) { existing.text = text; Object.assign(existing, extra) }
          else notice.rows.push({ id, kind, text, ...extra })
        }
        const textContent = (content: unknown, kind: 'text' | 'thinking') => {
          if (!Array.isArray(content)) return ''
          let text = ''
          for (let n = 0; n < content.length; n++) {
            const part = object(content[n])
            if (part?.type !== kind || typeof part[kind] !== 'string') continue
            const value = part[kind] as string
            text += value
          }
          return text
        }
        const status = (value: SubagentSessionStatus, immediate = false) => {
          if (closed) return
          // Once cancellation starts, late stream activity cannot revive it.
          if (notice.status === 'cancelling' && (value === 'running' || value === 'starting')) return
          notice.status = value
          if (immediate) flush(); else schedule()
        }
        const owner = {
          cancel: () => safe(() => status('cancelling', true)),
          halt: close
        }
        // An unavailable starting snapshot disables only this display observer;
        // the caller can still execute once and return the ordinary batch summary.
        if (!flush()) { owner.halt(); return undefined }
        live.add(owner)
        slots.set(owner, undefined)
        return {
          running: () => safe(() => status('running')),
          cancelling: owner.cancel,
          finish: (value) => safe(() => {
            if (finished || halted) return
            finished = true
            status(value, true)
            // A failed display can close before actual execution settles. Only
            // this real finish starts local retention; late finishes never add slots.
            if (slots.has(owner)) slots.set(owner, time() + SUBAGENT_SESSION_RETENTION_MS)
            owner.halt(); live.delete(owner)
          }),
          event: (input) => safe(() => {
            if (closed || halted) return
            const event = object(input)
            if (!event) return
            if (event.type === 'message_start') {
              if (object(event.message)?.role === 'assistant') assistantId = `message-${++sequence}`
              return
            }
            if (event.type === 'message_update' || event.type === 'message_end') {
              const message = object(event.message)
              if (message?.role !== 'assistant') return
              if (!assistantId) assistantId = `message-${++sequence}`
              // SDK update.message is the complete current draft; no raw event,
              // signatures, images, system prompt or usage crosses this boundary.
              const state = event.type === 'message_end' ? 'completed' : 'running'
              row(`${assistantId}-text`, 'assistant', textContent(message.content, 'text'), { state })
              row(`${assistantId}-thinking`, 'thinking', textContent(message.content, 'thinking'), { state })
              // Empty final fields are authoritative, not a request to keep drafts.
              if (event.type === 'message_end') assistantId = ''
              schedule()
              return
            }
            if (event.type !== 'tool_execution_start' && event.type !== 'tool_execution_update' && event.type !== 'tool_execution_end') return
            if (!identity(event.toolCallId) || !identity(event.toolName)) return
            let id = toolIds.get(event.toolCallId)
            if (!id) { id = `tool-${++sequence}`; toolIds.set(event.toolCallId, id) }
            const toolName = event.toolName
            const isEnd = event.type === 'tool_execution_end'
            // Args deliberately omitted: arbitrary object serialization would
            // expose structured payloads unrelated to the display projection.
            const result = object(isEnd ? event.result : event.partialResult)
            row(id, 'tool', textContent(result?.content, 'text'), { toolName, state: isEnd ? event.isError === true ? 'failed' : 'completed' : 'running' })
            schedule()
          })
        }
      } catch { return undefined }
    },
    halt() {
      if (halted) return
      // Publish uncertainty before fencing all late callbacks. Main may retain
      // these records after parent exit; shutdown is NOT child settlement.
      for (const child of live) child.cancel()
      halted = true
      for (const child of live) child.halt()
      live.clear()
      slots.clear()
    }
  }
}
