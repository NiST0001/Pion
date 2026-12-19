import { ONEIRON_TOOLS } from '../../../shared/capabilities'
import { randomUUID } from 'node:crypto'
import type { NativeGeneratedImageClaimer } from '../../../host/native/media/generated-images'
import { type GeneratedImageBranchReader, type GeneratedImageScope } from '../generated-image-bridge-receipt'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { QUESTION_WAIT_WIDGET_KEY, parseQuestionWaitMetadata } from '../../../shared/question-settings'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { LiveSessionProjection } from '../live-session-state'
import { reclaimCompletedToolReceipts } from '../completed-tool-receipts'
import type { ToolReceiptArchive } from '../tool-receipt-archive'
import { SUBAGENT_SESSION_WIDGET_KEY } from '../../../shared/subagent-sessions'
import { cacheMcpStatusWidget, isMcpStatusWidget } from '../mcp-status-bridge'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type ReceiptsPort = Pick<BridgeRuntime,
  | 'assertHistoryAvailable' | 'capturePendingScope' | 'existingNativeBackend'
  | 'generatedImageBranchReads' | 'generatedImages' | 'historyRevision' | 'host' | 'policyPipes'
  | 'pushMcpStatus' | 'questionWaitStages' | 'runStore' | 'sessionSelectionGeneration'
  | 'subagentRuntimeSources' | 'subagentSessions' | 'toolReceiptArchive'
  | 'toolReceiptArchiveErrorReported' | 'toolReceiptScopes'
>

export function configureToolReceiptArchive(bridge: ReceiptsPort, archive: ToolReceiptArchive): void {
  if (bridge.toolReceiptArchive) throw new Error('工具回执回收已配置')
  bridge.toolReceiptArchive = archive
}

export function prepareToolReceipt(bridge: ReceiptsPort, backend: BackendRecord, toolCallId: string): boolean {
  const archive = bridge.toolReceiptArchive
  bridge.toolReceiptScopes ??= new WeakMap()
  let scope = bridge.toolReceiptScopes.get(backend)
  if (!scope) {
    scope = { id: randomUUID(), client: backend.client, retired: false, seen: new Set() }
    bridge.toolReceiptScopes.set(backend, scope)
  }
  if (scope.retired || scope.client !== backend.client || scope.seen.has(toolCallId)) return false
  if (archive && !scope.archiveFailed) {
    try {
      if (archive.has(scope.id, toolCallId)) return false
      const receipts = backend.nativeToolReceipts!
      if (receipts.size >= 384) reclaimCompletedToolReceipts(receipts, scope.id, archive)
    } catch {
      scope.archiveFailed = true
      reportToolReceiptArchiveError(bridge)
    }
  }
  // Keep replay identities even when SQLite is unavailable. Completed receipt
  // objects can stay in memory; an archive error never consumes usage twice.
  scope.seen.add(toolCallId)
  return true
}

export function retireToolReceiptScope(bridge: ReceiptsPort, backend: BackendRecord): void {
  const scope = bridge.toolReceiptScopes?.get(backend)
  if (!scope || scope.retired) return
  scope.retired = true
  try { bridge.toolReceiptArchive?.forget(scope.id) } catch { reportToolReceiptArchiveError(bridge) }
}

function reportToolReceiptArchiveError(bridge: ReceiptsPort): void {
  if (bridge.toolReceiptArchiveErrorReported) return
  bridge.toolReceiptArchiveErrorReported = true
  console.error('[oneiron] 已完成工具回执索引不可用，当前来源改用内存去重。')
}

function activeToolReceipt(bridge: ReceiptsPort, backend: BackendRecord, toolCallId: string, name: string) {
  const receipt = backend.nativeToolReceipts?.get(toolCallId)
  const run = receipt && bridge.runStore.get(receipt.runId)
  if (receipt?.name === name && !receipt.parentId
    && receipt.runId === backend.activeRunId && receipt.state === 'running'
    && !!backend.usageBackendId && receipt.backendId === backend.usageBackendId
    && run?.usageBackendId === backend.usageBackendId && run.cwd === backend.cwd
    && (run.state === 'dispatching' || run.state === 'running' || run.state === 'ending')
    && (!backend.sessionPath || run.sessionPath === backend.sessionPath)) return receipt
}

/** Consume reserved records, including malformed ones, before billing, history and UI. */
export function consumePrivateWidget(bridge: ReceiptsPort, backend: BackendRecord, event: unknown): boolean {
  const key = (event as { widgetKey?: unknown }).widgetKey
  if (key === SUBAGENT_SESSION_WIDGET_KEY) {
    if (backend.phase === 'error') return true
    const backendId = backend.liveState?.backendId
    if (backendId && backend.subagentViewNonce) bridge.subagentSessions().consume({
      backendId, nonce: backend.subagentViewNonce, cwd: backend.cwd, parentSessionPath: backend.sessionPath
    }, event, id => {
      const receipt = activeToolReceipt(bridge, backend, id, ONEIRON_TOOLS.subagents)
      return receipt?.rootId === id ? receipt : undefined
    }, runtimeId => {
      const sources = bridge.subagentRuntimeSources ??= new WeakMap()
      let runtimes = sources.get(backend)
      if (!runtimes) sources.set(backend, runtimes = new Set())
      runtimes.add(runtimeId)
    })
    return true
  }
  if (key === QUESTION_WAIT_WIDGET_KEY) {
    if (backend.phase === 'error') return true
    const widget = event as { type?: unknown; method?: unknown; widgetLines?: unknown; parentToolCallId?: unknown }
    const metadata = parseQuestionWaitMetadata(widget.widgetLines)
    if (widget.type !== 'extension_ui_request' || widget.method !== 'setWidget'
      || widget.parentToolCallId !== undefined || !metadata || metadata.nonce !== backend.questionUiNonce) return true
    if (metadata.phase === 'end') {
      if (bridge.questionWaitStages?.get(backend)?.toolCallId === metadata.toolCallId) bridge.questionWaitStages?.delete(backend)
      return true
    }
    if (activeToolReceipt(bridge, backend, metadata.toolCallId, ONEIRON_TOOLS.askUser)) {
      ;(bridge.questionWaitStages ??= new WeakMap()).set(backend, { ...metadata, scope: bridge.capturePendingScope(backend) })
    }
    return true
  }
  if (!isMcpStatusWidget(event)) return false
  if (backend.phase !== 'error') {
    backend.liveState ??= new LiveSessionProjection()
    if (cacheMcpStatusWidget(backend, event)) bridge.pushMcpStatus(backend)
  }
  return true
}

/** The host guard owns native selection (it may differ from the Bridge's
 * foreground session). The captured runtime checks image membership on FD3. */
export function captureGeneratedImageBranch(
  bridge: ReceiptsPort,
  backend: BackendRecord,
  client: RpcClient,
  scope: GeneratedImageScope
): GeneratedImageBranchReader {
  const read: GeneratedImageBranchReader = async (target, assertCurrent, binding) => {
    const selection = bridge.sessionSelectionGeneration, history = bridge.historyRevision
    const projection = backend.liveState, revision = projection?.revision
    if (!projection) throw new Error('Generated image branch unavailable')
    const check = () => {
      assertCurrent()
      bridge.assertHistoryAvailable()
      if (bridge.existingNativeBackend(target) !== backend || backend.client !== client
        || bridge.sessionSelectionGeneration !== selection || bridge.historyRevision !== history
        || backend.liveState !== projection || projection.revision !== revision) throw new Error('Generated image branch changed')
    }
    check()
    const pipe = bridge.policyPipes.get(client)
    if (!pipe) throw new Error('Generated image branch unavailable')
    const result = await pipe.runDesktop({ name: 'image-on-branch', argument: '', binding,
      sessionId: scope.sessionId, sessionPath: scope.sessionPath, leafId: null })
    check()
    return { present: result === 'present', assertCurrent: check }
  }
  return (target, assertCurrent, binding) => {
    let reads = bridge.generatedImageBranchReads.get(backend)
    if (!reads) bridge.generatedImageBranchReads.set(backend, reads = new Set())
    const pending = reads
    // Register before dispatch; stopping waits for the actual read to settle.
    const operation = Promise.resolve().then(() => read(target, assertCurrent, binding))
    pending.add(operation)
    const release = () => { pending.delete(operation) }
    void operation.then(release, release)
    return operation
  }
}

/** Private one-shot claim. The Store receives only the captured FD3 source. */
export function captureNativeGeneratedImageClaim(
  bridge: ReceiptsPort,
  target: NativeConversationTarget,
  assertCurrent: () => void
): NativeGeneratedImageClaimer | null {
  assertCurrent()
  if (bridge.host?.nativeScopedEvents !== true) return null
  return bridge.generatedImages.claimer(target, assertCurrent)
}
