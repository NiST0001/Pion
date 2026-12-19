import { dirname, resolve } from 'node:path'
import { stat } from 'node:fs/promises'
import type { NativeP4SessionCoreHooks } from '../../../shared/desktop-protocol/native-p4-sessions'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import type { ForkMessageOption, ImageContent, WireMessage } from '../../../shared/types'
import { messageText } from '../../../shared/types'
import { publishSessionChild, type SessionPublicationFact } from '../session-publication'
import { projectForkMessages } from './history-projection'
import type { BridgeRuntime } from './runtime'

type BranchPublicationPort = Pick<BridgeRuntime,
  | 'activateLogicalSession' | 'activeSessionPath' | 'assertHistoryAvailable' | 'assertSessionLoadAllowed'
  | 'captureForkUsage' | 'pushSessionInfo' | 'refreshSidebarSessions' | 'rememberTranscriptModel'
  | 'resolveListedSessionSource' | 'sessionListCache' | 'sessionManagerSignatures' | 'sessionManagers'
  | 'sessionModelPreferences' | 'sessionPublicationFacts' | 'sessionSelectionGeneration' | 'stopInFlight'
  | 'usageLedger'
>

function releaseSessionPublication(bridge: BranchPublicationPort, fact: SessionPublicationFact): void {
  if (!fact.source && !fact.target && !fact.stage && !fact.directory && !fact.temporary) bridge.sessionPublicationFacts.delete(fact)
}

function createEmptyChildSession(manager: SessionManager, parentSession: string): SessionManager {
  const child = SessionManager.create(manager.getCwd(), manager.getSessionDir())
  child.newSession({ parentSession })
  return child
}

// createBranchedSession mutates its receiver into the child. Open a private
// writer once; a cached reader may still own an in-flight history snapshot.
function openBranchWriter(bridge: BranchPublicationPort, sessionPath: string, intent?: NativeP4SessionCoreHooks): SessionManager {
  bridge.assertSessionLoadAllowed(sessionPath)
  const manager = SessionManager.open(sessionPath, dirname(sessionPath))
  if (intent) {
    const { source, sourceLeafId } = intent
    if (source.sessionPath !== sessionPath || source.sessionId !== manager.getSessionId()
      || source.cwd !== resolve(manager.getCwd())) throw new Error('Native session source identity changed')
    if (sourceLeafId !== undefined && sourceLeafId !== manager.getLeafId()) throw new Error('Native source leaf changed')
  }
  return manager
}

async function createPublishedSessionBranch(bridge: BranchPublicationPort, manager: SessionManager, leafId: string | null,
  nativeIntent?: NativeP4SessionCoreHooks,
  draft: { text: string; images: ImageContent[] } = { text: '', images: [] }
) {
  const sourcePath = manager.getSessionFile()
  if (!sourcePath) throw new Error('当前会话尚未持久化')
  const selection = bridge.sessionSelectionGeneration
  let fact: SessionPublicationFact | undefined
  try {
    const result = await publishSessionChild(manager, retained => {
      if (leafId === null) return createEmptyChildSession(manager, resolve(sourcePath))
      try {
        if (!manager.createBranchedSession(leafId)) throw new Error('无法创建分支会话')
        return manager
      } finally {
        if (manager.getSessionFile() !== sourcePath) {
          retained.child = manager
          retained.path = manager.getSessionFile() ? resolve(manager.getSessionFile()!) : undefined
        }
      }
    }, {
      assertCurrent: () => {
        assertUsageSelection(bridge, selection)
        bridge.assertSessionLoadAllowed(sourcePath)
        nativeIntent?.assertCurrent()
      },
      beforeMutation: () => { nativeIntent?.beforeMutation() },
      retain: retained => { fact = retained; (bridge.sessionPublicationFacts ??= new Set()).add(retained) },
      published: evidence => {
        // Journal the actual file before starting the single ledger operation.
        // Its rejection must leave verify/sync/close and committed facts intact.
        nativeIntent?.published?.(evidence)
        fact!.usageCapture = bridge.captureForkUsage(sourcePath, evidence.path)
        // Observe immediately while file publication continues; await the original
        // Promise below, preserving its failure and the original child fact.
        void fact!.usageCapture.catch(() => {})
      },
      committed: path => {
        nativeIntent?.committed(path)
        const header = fact!.evidence!.header
        nativeIntent?.realTarget({ cwd: resolve(header.cwd), sessionPath: path, sessionId: header.id }, draft.text, draft.images)
      }
    })
    bridge.sessionManagers.set(result.path, result.manager)
    bridge.sessionManagerSignatures.delete(result.path)
    const warning = [fact!.warning, await fact!.usageCapture].filter(Boolean).join('\n') || undefined
    if (warning) nativeIntent?.warning?.(warning)
    assertUsageSelection(bridge, selection, result.path)
    nativeIntent?.assertCurrent()
    return { ...result, publicationFact: fact!, warning }
  } catch (error) {
    // Failed publication still owns the actual ledger request until it settles.
    // Preserve the primary error; the observed Promise remains in the fact.
    if (fact?.usageCapture) { try { await fact.usageCapture } catch { /* retained original failure */ } }
    throw error
  } finally {
    // The private writer changes into the child. Leave independent readers
    // and their signature-based freshness checks intact.
    if (bridge.sessionManagers.get(sourcePath) === manager) {
      bridge.sessionManagers.delete(sourcePath)
      bridge.sessionManagerSignatures.delete(sourcePath)
    }
  }
}

async function createForkedSession(bridge: BranchPublicationPort, manager: SessionManager, entryId: string,
  nativeIntent?: NativeP4SessionCoreHooks
) {
  const entry = manager.getEntry(entryId)
  if (!entry || entry.type !== 'message' || entry.message.role !== 'user') {
    throw new Error('无效的分叉消息')
  }
  const text = messageText(entry.message as unknown as WireMessage)
  const currentPath = manager.getSessionFile()
  if (!currentPath) throw new Error('当前会话尚未持久化')
  bridge.assertSessionLoadAllowed(currentPath)
  if (!manager.getBranch().includes(entry)) {
    throw new Error('分叉消息已离开当前分支')
  }
  // The SDK writer moves to the child, excluding this message.
  const images: ImageContent[] = nativeIntent && Array.isArray(entry.message.content)
    ? entry.message.content.flatMap(part => part.type === 'image' && typeof part.data === 'string' && typeof part.mimeType === 'string'
      ? [{ type: 'image' as const, data: part.data, mimeType: part.mimeType }] : []) : []
  const result = await createPublishedSessionBranch(bridge, manager, entry.parentId, nativeIntent, { text, images })
  bridge.sessionListCache?.invalidate(manager.getCwd())
  return { ...result, text }
}

function assertUsageSelection(bridge: BranchPublicationPort, generation: number, createdPath?: string): void {
  if (bridge.stopInFlight || generation !== bridge.sessionSelectionGeneration) {
    throw new Error(createdPath
      ? `会话副本已创建，但选择已变化，未自动切换。副本路径：${createdPath}`
      : '会话已切换，未继续复制或分叉')
  }
}

export async function captureForkUsage(bridge: BranchPublicationPort, sourcePath: string, childPath: string): Promise<string | undefined> {
  if (!bridge.usageLedger) return
  try {
    // Copy/fork preserve the source; collect it once after SDK creation, then bind the child.
    await bridge.usageLedger.captureSession(sourcePath)
    const child = await stat(childPath).catch(error => {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
    })
    if (child) await bridge.usageLedger.captureSession(childPath)
  } catch {
    return `会话副本已创建，用量归档未完成；原会话与副本均已保留。副本路径：${childPath}`
  }
}

export async function rememberTranscriptModel(bridge: BranchPublicationPort, sessionPath: string): Promise<void> {
  if (!bridge.sessionModelPreferences) return
  try {
    const target = resolve(sessionPath)
    const context = SessionManager.open(target).buildSessionContext()
    if (!context.model) return
    await bridge.sessionModelPreferences.setSessionModel(target, {
      provider: context.model.provider,
      modelId: context.model.modelId
    })
  } catch (error) {
    // Fork/copy success must not depend on shell metadata persistence.
    console.warn('[oneiron] unable to remember forked session model:', error)
  }
}

/** Fork the selected session without starting or switching a backend. */
export async function forkAt(bridge: BranchPublicationPort, entryId: string): Promise<{ text: string; cancelled: boolean; warning?: string }> {
  bridge.assertHistoryAvailable()
  if (!bridge.activeSessionPath) throw new Error('当前会话尚未持久化')
  const selection = bridge.sessionSelectionGeneration
  const manager = openBranchWriter(bridge, resolve(bridge.activeSessionPath))
  assertUsageSelection(bridge, selection)
  const result = await createForkedSession(bridge, manager, entryId)
  const usageError = result.warning
  await bridge.rememberTranscriptModel(result.path)
  assertUsageSelection(bridge, selection, result.path)
  bridge.activateLogicalSession(result.path, manager.getCwd())
  await bridge.pushSessionInfo()
  void bridge.refreshSidebarSessions()
  releaseSessionPublication(bridge, result.publicationFact)
  return { text: result.text, cancelled: false, ...(usageError ? { warning: usageError } : {}) }
}

export async function copySession(bridge: BranchPublicationPort, sessionPath: string,
  nativeIntent?: NativeP4SessionCoreHooks
): Promise<{ cancelled: boolean; warning?: string }> {
  bridge.assertHistoryAvailable()
  const selection = bridge.sessionSelectionGeneration
  const target = resolve(sessionPath)
  const manager = openBranchWriter(bridge, target, nativeIntent)
  const leafId = manager.getLeafId()
  if (!leafId) return { cancelled: true }
  assertUsageSelection(bridge, selection)
  bridge.assertSessionLoadAllowed(target)
  nativeIntent?.assertCurrent()
  const { path, publicationFact, warning: usageError } = await createPublishedSessionBranch(bridge, manager, leafId, nativeIntent)
  bridge.sessionListCache?.invalidate(manager.getCwd())
  await bridge.rememberTranscriptModel(path)
  if (nativeIntent) { nativeIntent.completed(); releaseSessionPublication(bridge, publicationFact); return { cancelled: false } }
  assertUsageSelection(bridge, selection, path)
  bridge.activateLogicalSession(path, manager.getCwd())
  await bridge.pushSessionInfo()
  void bridge.refreshSidebarSessions()
  releaseSessionPublication(bridge, publicationFact)
  return { cancelled: false, ...(usageError ? { warning: usageError } : {}) }
}

export async function getSessionForkMessages(bridge: BranchPublicationPort, sessionPath: string): Promise<ForkMessageOption[]> {
  const { manager } = await bridge.resolveListedSessionSource(sessionPath)
  return projectForkMessages(manager.getEntries())
}

export async function forkSession(
  bridge: BranchPublicationPort,
  sessionPath: string,
  entryId: string,
  nativeIntent?: NativeP4SessionCoreHooks
): Promise<{ text: string; cancelled: boolean; warning?: string }> {
  bridge.assertHistoryAvailable()
  const selection = bridge.sessionSelectionGeneration
  const target = resolve(sessionPath)
  const manager = openBranchWriter(bridge, target, nativeIntent)
  assertUsageSelection(bridge, selection)
  nativeIntent?.assertCurrent()
  const result = await createForkedSession(bridge, manager, entryId, nativeIntent)
  const usageError = result.warning
  await bridge.rememberTranscriptModel(result.path)
  if (nativeIntent) { nativeIntent.completed(); releaseSessionPublication(bridge, result.publicationFact); return { text: result.text, cancelled: false } }
  assertUsageSelection(bridge, selection, result.path)
  bridge.activateLogicalSession(result.path, manager.getCwd())
  await bridge.pushSessionInfo()
  void bridge.refreshSidebarSessions()
  releaseSessionPublication(bridge, result.publicationFact)
  return { text: result.text, cancelled: false, ...(usageError ? { warning: usageError } : {}) }
}
