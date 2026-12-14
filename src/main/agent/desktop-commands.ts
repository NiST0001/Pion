import { execFile } from 'node:child_process'
import { resolveModelScopeWithDiagnostics, type AgentSession } from '@earendil-works/pi-coding-agent'
import { messageText, type WireMessage } from '../../shared/types'
import { sessionMode } from './wire'
import { promptPreview } from './utils'
import { isDesktopInspection } from '../../shared/slash-commands'
import { isGeneratedImageOnBranch } from './generated-image-bridge-receipt'
import type { DesktopRuntimeRequest } from '../../host/policy-pipe'

// The SDK exposes these helpers to its interactive mode, outside its public barrel.
// Resolve against the same installed SDK as the active runtime, only on invocation.
const sdk = (path: string) => import(new URL(path, import.meta.resolve('@earendil-works/pi-coding-agent')).href)

async function scopedModels(session: AgentSession, argument: string): Promise<string> {
  const settings = session.settingsManager
  if (!argument) {
    const scope = session.scopedModels.map(({ model }) => `${model.provider}/${model.id}`)
    return `当前轮换范围：${scope.join('、') || '全部可用模型'}\n/scoped-models provider/model,provider/model\n/scoped-models all 恢复全部\n/scoped-models next 切换到下一个模型`
  }
  if (argument === 'next') {
    const result = await session.cycleModel('forward')
    return result ? `当前模型：${result.model.provider}/${result.model.id}` : '没有可轮换的模型。'
  }
  const patterns = argument === 'all' ? [] : argument.split(',').map(s => s.trim())
  const scope = patterns.length ? await resolveModelScopeWithDiagnostics(patterns, session.modelRuntime) : undefined
  if (scope && (!scope.scopedModels.length || scope.diagnostics.length)) return '模型范围未完整匹配，请检查提供商和模型 ID。'
  settings.setEnabledModels(patterns.length ? patterns : undefined)
  await settings.flush()
  if (settings.drainErrors().length) return '模型轮换设置保存失败。'
  session.setScopedModels(scope?.scopedModels ?? [])
  return patterns.length ? `已保存轮换范围：${patterns.join('、')}` : '已恢复全部可用模型。'
}

async function share(session: AgentSession): Promise<string> {
  const { serializeSessionBranch } = await sdk('./core/session-export.js')
  const content: string = serializeSessionBranch(session.sessionManager)
  // Secret Gist, like Pi's gh route. Keep the transcript off argv and disk.
  return new Promise((resolve, reject) => {
    const child = execFile('gh', ['api', '--hostname', 'github.com', '--method', 'POST', '/gists', '--input', '-', '--jq', '.html_url'],
      (error, stdout) => resolve(error ? '分享失败，请检查 GitHub CLI 和登录状态。' : `持链接者可查看：${stdout.trim()}`))
    if (!child.stdin) { reject(new Error('GitHub CLI stdin unavailable')); return }
    child.stdin.on('error', () => {}) // The process callback owns completion, including early exit.
    child.stdin.end(JSON.stringify({ public: false, files: { 'session.jsonl': { content } } }))
  })
}

async function report(session: AgentSession, hint: string): Promise<string> {
  if (!hint) return '用法：/bug 问题描述'
  const { collectBugReportMetadata } = await sdk('./core/bug-report.js')
  const { uploadBugReport } = await sdk('./core/bug-report-upload.js')
  const metadata = collectBugReportMetadata({ hint, sessionId: session.sessionId, cwd: session.sessionManager.getCwd(),
    includeSession: false, includeSummary: false, messageCount: session.messages.length, thinkingLevel: session.thinkingLevel,
    extensions: [], extensionErrors: [], globalSettings: {}, projectSettings: {} })
  const diagnostics = { schemaVersion: metadata.schemaVersion, sessionId: session.sessionId,
    entryCount: session.sessionManager.getEntryCount(), assistantMessageCount: session.messages.filter(m => m.role === 'assistant').length,
    assistant: [], crashes: [] }
  const result = await uploadBugReport({ metadata, diagnostics }, { gatewayUrl: 'https://radius.pi.dev' })
  return `Pi 已接收问题报告：${result.id}`
}

async function llama(session: AgentSession, argument: string): Promise<string> {
  const match = /^(load|unload|download)\s+(.+)$/.exec(argument)
  const usage = '/llama list · /llama load 模型 · /llama unload 模型 · /llama download 仓库:量化'
  if (argument && argument !== 'list' && !match) return usage
  const { LlamaClient, normalizeLlamaServerUrl } = await sdk('./extensions/llama/client.js')
  const auth = session.modelRuntime.getProvider('llama.cpp') ? await session.modelRuntime.getAuth('llama.cpp') : undefined
  const configured = auth?.env?.LLAMA_BASE_URL || auth?.auth.baseUrl || process.env.LLAMA_BASE_URL
  if (!configured) return '请先配置 llama.cpp 的服务地址 LLAMA_BASE_URL。'
  const client = new LlamaClient(normalizeLlamaServerUrl(configured), auth?.auth.apiKey)
  if (match) {
    const [, action, model] = match
    if (action === 'unload') await client.unloadAndWait(model)
    else if (action === 'load') await client.loadAndWait(model, () => {})
    else await client.downloadAndWait(model, () => {})
  }
  const models: { id: string; status: { value: string } }[] = await client.list()
  return `${usage}\n${models.map(m => `${m.id} · ${m.status.value}`).join('\n') || '暂无模型'}`
}

/** Called exclusively by the parent over the captured runtime's private pipe. */
export async function runDesktopCommand(session: AgentSession | undefined, request: DesktopRuntimeRequest,
  taskEditor?: import('./task-planning').TaskEditor): Promise<string> {
  if (!session || session.sessionId !== request.sessionId || session.sessionFile !== request.sessionPath) {
    throw new Error('Desktop session changed')
  }
  const { name, argument } = request
  const manager = session.sessionManager
  const leaf = manager.getLeafId()
  if (name === 'task-edit') {
    if (!taskEditor || !request.task) throw new Error('Task editor unavailable')
    return taskEditor(request.task, manager)
  }
  if (name === 'session-leaf') return leaf ?? ''
  if (name === 'image-on-branch') {
    return request.binding && isGeneratedImageOnBranch(manager.getBranch(), request.binding) ? 'present' : 'absent'
  }
  if (name === 'fork-points') {
    const points = manager.getBranch().flatMap(entry => entry.type === 'message' && entry.message.role === 'user'
      ? [{ entryId: entry.id, preview: messageText(entry.message as unknown as WireMessage) }] : [])
    return JSON.stringify({ leafId: leaf, points })
  }
  if (leaf !== request.leafId) throw new Error('Desktop session changed')
  if (name === 'rewind-entry' || name === 'rewind-mode') {
    const branch = manager.getBranch()
    const position = branch.findIndex(entry => entry.id === argument)
    const entry = branch[position]
    if (entry?.type !== 'message' || entry.message.role !== 'user') throw new Error('Native rewind entry changed')
    if (name === 'rewind-mode') return sessionMode(branch, position)
    if (manager.getEntries().filter(candidate => candidate.id === argument).length !== 1) throw new Error('Ambiguous rewind entry')
    return JSON.stringify({ parentId: entry.parentId, message: entry.message })
  }
  if (isDesktopInspection(name, argument)) {
    if (name === 'scoped-models') return scopedModels(session, argument)
    const rows = manager.getEntries().map(entry => {
      const kind = entry.type === 'message' ? entry.message.role : entry.type
      const preview = entry.type === 'message' && entry.message.role === 'user'
        ? promptPreview(messageText(entry.message as unknown as WireMessage), 100, false) : ''
      return `${entry.id === leaf ? '●' : '○'} ${entry.id} ← ${entry.parentId ?? '根'} · ${kind} ${preview}`
    })
    return ['● 当前分支末端 · 条目 ← 父条目', '/tree 条目ID 切换分支；选择用户消息会回到所选消息之前。', ...rows].join('\n')
  }
  if (session.isStreaming || session.isCompacting || session.pendingMessageCount) throw new Error('Desktop session changed')
  switch (name) {
    case 'tree': {
      if (!session.sessionManager.getEntry(argument)) return '未找到该条目，请重新查看 /tree。'
      const result = await session.navigateTree(argument, { summarize: false })
      if (result.cancelled) return '分支切换已取消。'
      // SDK branch() moves only the in-memory leaf. Anchor it for the disk-backed history reader.
      session.sessionManager.appendCustomEntry('pion-tree', { target: argument })
      return `已切换分支：${argument}${result.editorText ? '（已回到所选消息之前）' : ''}`
    }
    case 'reload': await session.reload(); return '已重新加载当前会话的扩展、技能、模板与配置。'
    case 'scoped-models': return scopedModels(session, argument)
    case 'share': return share(session)
    case 'bug': return report(session, argument)
    case 'llama': return llama(session, argument)
  }
}
