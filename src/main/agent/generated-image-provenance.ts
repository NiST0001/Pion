import type { AgentSession, AgentToolResult } from '@earendil-works/pi-coding-agent'
import { IMAGE_GENERATION_TOOL_NAME as TOOL } from '../../shared/image-generation'
import type { createMessageIdentities } from './message-identities'

/** FD3 only; the original PNG transfer is identified on the same owner pipe. */
export interface GeneratedImageAppendProof {
  transferId: number
  runtimeId: string
  toolCallId: string
  sessionPath: string
  sessionId: string
  assistantEntryId: string
  toolResultEntryId: string
}

const bounded = (value: string) => value.length > 0 && value.length <= 4096 && !value.includes('\0')

// Builtin text/image parts and generated metadata are flat scalar records. Check
// exact objects and their original fields, including in-place hook mutations.
function snapshotObject(value: object): () => boolean {
  const prototype = Object.getPrototypeOf(value)
  const fields = Reflect.ownKeys(value).map(key => [key, Object.getOwnPropertyDescriptor(value, key)!] as const)
  return () => Object.getPrototypeOf(value) === prototype && Reflect.ownKeys(value).length === fields.length
    && fields.every(([key, expected]) => {
      const field = Object.getOwnPropertyDescriptor(value, key)
      return !!field && field.enumerable === expected.enumerable && 'value' in field && 'value' in expected
        && field.value === expected.value
    })
}

export function createGeneratedImageProvenance(options: {
  runtimeId: string
  cwd: string
  isCurrent(): boolean
  identities: ReturnType<typeof createMessageIdentities>
  publish(proof: GeneratedImageAppendProof): Promise<void>
}) {
  let captures = new WeakMap<object, Capture>()
  let stop: (() => void) | undefined
  type Capture = {
    toolCallId: string; transferId: number; content: AgentToolResult<unknown>['content']; details: object
    assistant?: object; message?: object; append?: ReturnType<ReturnType<typeof createMessageIdentities>['expectAppend']>
    matches(): boolean
  }
  return {
    prepare(toolCallId: string, result: AgentToolResult<{ imageGeneration: object }>) {
      const { content, details } = result
      const checks = [result, content, details, details.imageGeneration, ...content].map(snapshotObject)
      const matches = () => checks.every(check => check())
      const source = captures
      return (transferId: number) => {
        if (source === captures && options.isCurrent() && matches() && Number.isSafeInteger(transferId) && transferId > 0 && bounded(toolCallId)) {
          captures.set(result, { toolCallId, transferId, content, details, matches })
        }
      }
    },
    attach(session: AgentSession) {
      const manager = session.sessionManager
      const agent = session.agent
      const dispose = session.dispose
      let completed = new Map<string, Capture>()
      const reset = () => { captures = new WeakMap(); completed = new Map() }
      const current = () => stop !== undefined && options.isCurrent() && session.sessionManager === manager && manager.getCwd() === options.cwd
      // Only the root Agent goes through this hook. Nested tools call the SDK
      // session hook directly. Observe the original result before any tool_result
      // handler, then let the SDK run normally. A non-undefined override makes
      // core spread a new envelope; reject it, including SDK preview rewrites.
      const originalAfter = agent.afterToolCall
      if (!originalAfter) return
      const after: typeof originalAfter = async (context, signal) => {
        const { result, toolCall, assistantMessage, isError } = context
        const capture = captures.get(result)
        const outcome = await originalAfter.call(agent, context, signal)
        if (capture) {
          try {
            if (current() && !isError && toolCall.name === TOOL && toolCall.id === capture.toolCallId
              && outcome === undefined && capture.matches()) capture.assistant = assistantMessage
            else captures.delete(result)
          } catch { captures.delete(result) }
        }
        return outcome
      }
      agent.afterToolCall = after
      // Agent subscribers see the root loop's own result and turn objects.
      stop = agent.subscribe(async event => {
        try {
          if (!current() || event.type === 'turn_start' || event.type === 'agent_end') { reset(); return }
          if (event.type === 'tool_execution_end') {
            const capture = captures.get(event.result)
            captures.delete(event.result)
            // An additional end invalidates a candidate, including rewrites that reuse its ID.
            if (completed.delete(event.toolCallId)) return
            if (capture?.assistant && !event.isError && event.toolName === TOOL && event.toolCallId === capture.toolCallId && capture.matches()) {
              completed.set(capture.toolCallId, capture)
            }
          } else if (event.type === 'message_start' && event.message.role === 'toolResult') {
            const message = event.message
            const capture = completed.get(message.toolCallId)
            if (!capture) return
            if (capture.message || message.toolName !== TOOL || message.isError !== false || message.content !== capture.content
              || message.details !== capture.details || !capture.matches()) completed.delete(message.toolCallId)
            else {
              // Core creates a fresh toolResult message, retaining the builtin
              // content/details references. Session message_end runs pre-append
              // and can rewrite this object in place; qualify it at the append.
              const unchanged = snapshotObject(message)
              capture.message = message
              capture.append = options.identities.expectAppend(message, () =>
                current() && unchanged() && capture.matches())
            }
          } else if (event.type === 'turn_end') {
            const candidates = completed
            reset()
            if (!candidates.size || event.message.role !== 'assistant' || !manager.isPersisted()) return
            const assistant = event.message
            const assistantEntry = options.identities.getCurrentAppend(assistant)
            const sessionPath = manager.getSessionFile()
            const sessionId = manager.getSessionId()
            if (!assistantEntry || !sessionPath || !bounded(sessionPath) || !bounded(sessionId) || !bounded(assistantEntry.id)) return
            for (const [toolCallId, capture] of candidates) {
              if (!current() || manager.getSessionFile() !== sessionPath || manager.getSessionId() !== sessionId
                || options.identities.getCurrentAppend(assistant) !== assistantEntry) return
              const results = event.toolResults.filter(result => result.toolCallId === toolCallId)
              const result = results.length === 1 ? results[0] : undefined
              if (assistant !== capture.assistant || !result || result !== capture.message || result.toolName !== TOOL || result.isError !== false
                || result.content !== capture.content || result.details !== capture.details || !capture.matches()) continue
              const resultEntry = capture.append?.()
              if (!resultEntry || !bounded(resultEntry.id)) continue
              const branch = manager.getBranch()
              const start = branch.indexOf(assistantEntry), end = branch.indexOf(resultEntry)
              if (start < 0 || end <= start || branch.slice(start + 1, end).some(entry => entry.type === 'compaction'
                || entry.type === 'branch_summary' || (entry.type === 'message' && (entry.message.role === 'assistant' || entry.message.role === 'user')))) continue
              let calls = 0, resultCount = 0
              for (const entry of branch) {
                if ((entry.id === assistantEntry.id && entry !== assistantEntry) || (entry.id === resultEntry.id && entry !== resultEntry)
                  || (entry.type === 'context_edit' && (entry.targetId === assistantEntry.id || entry.targetId === resultEntry.id))) {
                  calls = -1; break
                }
                if (entry.type !== 'message') continue
                if (entry.message.role === 'assistant') for (const part of entry.message.content) {
                  if (part.type === 'toolCall' && part.id === toolCallId) {
                    if (entry !== assistantEntry || part.name !== TOOL) { calls = -1; break }
                    calls++
                  }
                }
                if (calls < 0) break
                if (entry.message.role === 'toolResult' && entry.message.toolCallId === toolCallId) resultCount++
              }
              if (calls !== 1 || resultCount !== 1) continue
              await options.publish({ transferId: capture.transferId, runtimeId: options.runtimeId, toolCallId, sessionPath, sessionId,
                assistantEntryId: assistantEntry.id, toolResultEntryId: resultEntry.id })
            }
          }
        } catch { reset() /* Missing evidence or delivery failure never changes the SDK result. */ }
      })
      session.dispose = function (this: AgentSession) {
        const unsubscribe = stop
        stop = undefined
        reset()
        if (agent.afterToolCall === after) agent.afterToolCall = originalAfter
        try { unsubscribe?.() } finally {
          session.dispose = dispose
          dispose.call(this)
        }
      }
    }
  }
}
