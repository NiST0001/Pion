import { contentText } from '@earendil-works/pi-ai'
import type { ExtensionAPI, ExtensionContext, ExtensionFactory } from '@earendil-works/pi-coding-agent'
import { promptPreview } from './utils'

const titlePrompt = '为这段对话拟一个简短、具体的标题，概括用户的主要目标，保留关键专有名词。使用用户的语言，中文约 8–18 字，英文约 3–8 个词。只输出一行纯文本标题，省去引号、前缀和句末标点。'

async function nameFirstTurn(pi: ExtensionAPI, ctx: ExtensionContext, signal: AbortSignal) {
  const { model, sessionManager } = ctx
  if (!model || pi.getSessionName()) return
  const sessionId = sessionManager.getSessionId()
  const branch = sessionManager.getBranch()
  const first = branch.find(entry => entry.type === 'message' && entry.message.role === 'user')
  const last = branch.findLast(entry => entry.type === 'message' && entry.message.role === 'assistant')
  if (first?.type !== 'message' || first.message.role !== 'user'
    || last?.type !== 'message' || last.message.role !== 'assistant' || last.message.stopReason !== 'stop') return

  // File references are appended to the user's text by NativeTextReferenceStore.
  const request = contentText(first.message.content).split(/(?:^|\n\n)\[文件参考 @/u, 1)[0]
  const question = promptPreview(request, 1000)
  const answer = promptPreview(contentText(last.message.content), 600)
  if (!question && !answer) return
  const result = await ctx.modelRegistry.streamSimple(model, {
    systemPrompt: titlePrompt,
    messages: [{ role: 'user', content: JSON.stringify({ question, answer }), timestamp: Date.now() }]
  }, { signal, maxRetries: 0, maxTokens: 256 }).result()

  if (sessionManager.getSessionId() !== sessionId) return
  const { provider, model: modelId, usage } = result
  pi.appendUsage({ kind: 'session_title', provider, model: modelId, usage })
  if (signal.aborted || result.stopReason !== 'stop' || pi.getSessionName()) return
  const title = contentText(result.content).trim().split(/\r?\n/, 1)[0]
    .replace(/^(?:标题|title)\s*[:：]\s*/iu, '').replace(/^["“「]|["”」]$/gu, '').trim()
  if (title) pi.setSessionName(promptPreview(title, 64))
}

/** One background completion per new desktop session, outside the agent's prompt queue. */
export const autoNameSession: ExtensionFactory = pi => {
  let eligible = false
  let pending: Promise<void> | undefined
  const controller = new AbortController()
  pi.on('session_start', event => { eligible = event.reason === 'startup' || event.reason === 'new' })
  pi.on('agent_settled', (event, ctx) => {
    if (!eligible) return
    eligible = false
    if (event.aborted) return
    pending = nameFirstTurn(pi, ctx, controller.signal).catch(() => {
      // Discovery continues to show the first message when no title was saved.
    })
  })
  pi.on('session_shutdown', async () => {
    eligible = false
    controller.abort()
    await pending
  })
}
