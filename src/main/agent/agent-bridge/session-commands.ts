import type { RpcClient } from '@earendil-works/pi-coding-agent'
import type { AgentHostServices } from '../../../host/agent-host'
import type { SessionCommandInfo } from '../../../shared/slash-command-protocol'
import { knownCapabilityRpcRejection, observeCapabilityRpcRejections } from '../capability-state'
import {
  publishSessionCommandExport, SESSION_COMMAND_TEXT_MAX_BYTES, SessionCommandFileStateUnknownError,
  sessionCommandJsonl, writeSessionCommandJsonl
} from '../slash-command-files'
import { pathExists } from '../utils'

type SessionState = Awaited<ReturnType<RpcClient['getState']>>

interface SessionCommandSource {
  cwd: string
  sessionId: string
  assertState(state: SessionState): void
}

export async function readSessionCommandInfo(scope: SessionCommandSource & {
  client: Pick<RpcClient, 'getState' | 'getSessionStats'>
}, check: () => void): Promise<SessionCommandInfo> {
  check()
  const state = await scope.client.getState()
  check(); scope.assertState(state)
  const stats = await scope.client.getSessionStats()
  check()
  if (!stats || stats.sessionId !== scope.sessionId || stats.sessionFile !== state.sessionFile) {
    throw new Error('SDK 会话统计身份已变化')
  }
  const counts = [stats.userMessages, stats.assistantMessages, stats.toolCalls, stats.toolResults,
    stats.totalMessages, stats.tokens?.input, stats.tokens?.output, stats.tokens?.cacheRead,
    stats.tokens?.cacheWrite, stats.tokens?.total]
  if (counts.some((value) => !Number.isSafeInteger(value) || value < 0)
    || typeof stats.cost !== 'number' || !Number.isFinite(stats.cost) || stats.cost < 0) {
    throw new Error('SDK 会话统计缺失或无效，未以零值替代')
  }
  const current = await scope.client.getState()
  check(); scope.assertState(current)
  if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
  if (current.sessionName !== undefined && (typeof current.sessionName !== 'string'
    || current.sessionName.length > 4096)) throw new Error('SDK 会话名称无效或过长')
  return { cwd: scope.cwd, sessionId: scope.sessionId,
    ...(current.sessionFile !== undefined ? { sessionPath: current.sessionFile } : {}),
    ...(current.sessionName !== undefined ? { sessionName: current.sessionName } : {}),
    stats: { userMessages: stats.userMessages, assistantMessages: stats.assistantMessages,
      toolCalls: stats.toolCalls, toolResults: stats.toolResults, totalMessages: stats.totalMessages,
      tokens: { input: stats.tokens.input, output: stats.tokens.output, cacheRead: stats.tokens.cacheRead,
        cacheWrite: stats.tokens.cacheWrite, total: stats.tokens.total }, cost: stats.cost } }
}

export async function copySessionAssistantText(scope: Pick<SessionCommandSource, 'assertState'> & {
  client: Pick<RpcClient, 'getState' | 'getLastAssistantText' | 'getMessages'>
}, check: () => void, requireHost: () => Pick<AgentHostServices, 'nativeScopedEvents' | 'writeClipboardText'>): Promise<boolean> {
  check()
  const state = await scope.client.getState()
  check(); scope.assertState(state)
  const text = await scope.client.getLastAssistantText()
  check()
  // SDK 1.0.4 can omit text despite the RPC declaration's null contract.
  if (text != null && (typeof text !== 'string' || text.length > SESSION_COMMAND_TEXT_MAX_BYTES
    || Buffer.byteLength(text, 'utf8') > SESSION_COMMAND_TEXT_MAX_BYTES)) throw new Error('助手正文无效或超过复制上限')
  const host = requireHost()
  let lastReplySource: object | undefined
  if (text && host.nativeScopedEvents) {
    if (Buffer.byteLength(text, 'utf8') > 64 * 1024) throw new Error('助手正文超过原生复制上限')
    const messages = await scope.client.getMessages()
    check()
    const last = messages.slice().reverse().find(message => message.role === 'assistant'
      && !(message.stopReason === 'aborted' && message.content.length === 0))
    if (!last || last.role !== 'assistant'
      || last.content.filter(part => part.type === 'text').map(part => part.text).join('').trim() !== text) {
      throw new Error('SDK 最后助手来源已变化')
    }
    lastReplySource = last
  }
  const current = await scope.client.getState()
  check(); scope.assertState(current)
  if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
  if (!text) return false
  check()
  if (lastReplySource) await host.writeClipboardText(text, { lastReplySource, context: scope, assertCurrent: check })
  else await host.writeClipboardText(text)
  return true
}

// The Bridge takes the existing backend/queue reservation before calling this.
// Observe the actual export and release that exact reservation in its finally.
export async function exportOwnedSession(scope: SessionCommandSource & { client: RpcClient }, destination: string,
  assertIdle: () => void, onUnknown: () => void, release: () => void): Promise<string> {
  const assertState = (state: SessionState) => {
    scope.assertState(state)
    assertIdle()
    if (state.isStreaming !== false || state.isCompacting !== false || state.pendingMessageCount !== 0) {
      throw new Error('SDK 会话仍在执行或状态未知，未导出')
    }
  }
  try {
    const state = await scope.client.getState()
    assertState(state)
    let content: string | undefined
    if (destination.toLowerCase().endsWith('.jsonl')) {
      const history = await scope.client.getEntries()
      assertIdle()
      const current = await scope.client.getState()
      assertState(current)
      if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
      content = sessionCommandJsonl(scope.cwd, scope.sessionId, history)
    } else {
      if (!state.sessionFile || !Number.isSafeInteger(state.messageCount) || state.messageCount < 0
        || !(await pathExists(state.sessionFile))) {
        // SDK allocates a path before the first message is persisted. This is a
        // known preflight failure, not an unknown export RPC or file writer.
        throw new Error('当前会话没有已落盘的消息，无法导出 HTML')
      }
      assertIdle()
      if (state.messageCount === 0) {
        // getState counts the active branch, but HTML exports the entire tree.
        // Check only this ambiguous case; never load/start a different backend.
        const history = await scope.client.getEntries()
        assertIdle()
        if (!history || !Array.isArray(history.entries) || history.entries.length > 100_000) {
          throw new Error('会话树数据无效或超过 HTML 导出上限')
        }
        const current = await scope.client.getState()
        assertState(current)
        if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
        if (!history.entries.some((entry) => entry?.type === 'message')) {
          throw new Error('当前会话没有已落盘的消息，无法导出 HTML')
        }
      }
    }
    assertIdle()
    return await publishSessionCommandExport(destination, async (scratchPath) => {
      assertIdle()
      if (content !== undefined) {
        await writeSessionCommandJsonl(scratchPath, content, assertIdle)
      } else {
        let result: Awaited<ReturnType<RpcClient['exportHtml']>>
        const requestId = observeCapabilityRpcRejections(scope.client)
        try {
          result = await scope.client.exportHtml(scratchPath)
        } catch (error) {
          if (knownCapabilityRpcRejection(scope.client, error, { command: 'export_html', requestId })) throw error
          // Lost ACKs, timeouts and broken pipes leave the private writer
          // unknown; keep its scratch and isolate subsequent exports.
          throw new SessionCommandFileStateUnknownError('SDK 未确认 HTML 导出完成；保留私有恢复目录，重启后再导出')
        }
        assertIdle()
        if (!result || result.path !== scratchPath) throw new Error('SDK 未确认指定的私有导出路径')
        const current = await scope.client.getState()
        assertState(current)
        if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
      }
      assertIdle()
    }, assertIdle)
  } catch (error) {
    if (error instanceof SessionCommandFileStateUnknownError) onUnknown()
    throw error
  } finally {
    release()
  }
}
