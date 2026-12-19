import { basename, dirname, join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { link, mkdir, readFile, stat, unlink, writeFile } from 'node:fs/promises'
import { mutateSessionFile } from './session-files'
import type { NativeP4SessionCoreHooks } from '../../../shared/desktop-protocol/native-p4-sessions'
import type { DeleteSessionResult } from '../../../shared/types'
import { sessionFileParts } from './session-source'
import { pathExists } from '../utils'
import type { BridgeRuntime } from './runtime'

type SessionTransferPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable'
  | 'backendKeysBySessionPath' | 'backendPool' | 'deletedSubagentParentPaths' | 'dispatchLifecycle'
  | 'ensureActiveBackend' | 'finishSessionRemoval' | 'forgetRemovedSessionSource' | 'getActiveBackend'
  | 'markSubagentBackendGone' | 'nativeSessionFileUnknown' | 'newSessionKey' | 'pushRunCheckpoint'
  | 'pushSessionInfo' | 'pushSubagentSessions' | 'pushUnreadSessions' | 'refreshSidebarSessions'
  | 'resolveListedSession' | 'retainSessionFileResources' | 'retainStoppingBackend' | 'sessionBackend'
  | 'sessionDirFor' | 'sessionListCache' | 'sessionManagerSignatures' | 'sessionManagers'
  | 'sessionModelPreferences' | 'sessionRemovalPaths' | 'sessionSelectionGeneration' | 'setStatus'
  | 'start' | 'status' | 'stopBackend' | 'stopHistoryWriter' | 'stopping' | 'subagentVisibilityRevision'
  | 'switchSession' | 'syncBackendSession' | 'unreadSessionPaths' | 'usageLedger'
>

/**
 * Migrate the active session to another project: move the session file into
 * the target project's bucket, rewrite its header cwd, then activate it.
 * Unsaved sessions have no file to move and just switch the project.
 */
export async function migrateSessionToProject(bridge: SessionTransferPort, targetCwd: string,
  nativeIntent?: NativeP4SessionCoreHooks
): Promise<string | null> {
  if (nativeIntent) return mutateNativeSessionFile(bridge, 'migrate', nativeIntent, targetCwd)
  bridge.assertHistoryAvailable()
  const target = resolve(targetCwd)
  const fromCwd = bridge.activeCwd
  const backend = bridge.getActiveBackend()
  if (backend?.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
  if (!fromCwd || resolve(fromCwd) === target) return bridge.activeSessionPath ?? null
  const generation = bridge.sessionSelectionGeneration
  const key = bridge.activeKey
  const client = backend?.client
  const originalPath = bridge.activeSessionPath ?? backend?.sessionPath
  const assertOwner = () => {
    if (bridge.stopping || generation !== bridge.sessionSelectionGeneration || key !== bridge.activeKey
      || bridge.activeCwd !== fromCwd || (backend && backend.client !== client)) {
      throw new Error('会话已切换，未继续迁移')
    }
  }
  let stopped = false
  let stopAttempted = false
  let published: string | undefined
  let staged: string | undefined
  let sourceRemoved = false
  let usageWarning: string | undefined
  const reportUsageError = (error: unknown) => {
    console.warn('[oneiron] usage capture:', error)
    usageWarning = '用量采集失败；迁移继续，原账本保留。'
  }
  try {
    const state = backend ? (await backend.startPromise, await backend.client.getState()) : null
    assertOwner()
    if (backend && (state?.isStreaming || state?.isCompacting || state?.pendingMessageCount
      || backend.busy || backend.compacting || backend.localQueueDispatching
      || (backend.localFollowUps?.length ?? 0) > 0 || backend.runCompletionPromise
      || backend.controlDispatchPromises?.size
      || bridge.dispatchLifecycle(backend).token || backend.historyMutation)) {
      throw new Error('当前会话正在运行，请等待完成或中止后再迁移项目')
    }
    let sessionPath = originalPath ?? state?.sessionFile
    if (sessionPath && backend) {
      // An empty SDK session can already have a path. Read its bytes only after exit.
      try { await stat(sessionPath) }
      catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT' || !state || state.messageCount !== 0
          || state.pendingMessageCount !== 0) throw error
        sessionPath = undefined
      }
      assertOwner()
    } else if (!sessionPath && state && state.messageCount !== 0) {
      throw new Error('会话尚未保存，不能丢弃已有消息进行迁移')
    }
    if (!sessionPath) {
      // SDK allocates sessionFile before an empty session has a disk file.
      // Explicit migration must prepare the target, unlike lazy workspace selection.
      await bridge.start(target)
      if (bridge.activeCwd !== target || bridge.sessionSelectionGeneration !== generation + 1) {
        throw new Error('会话已切换，未启动迁移目标')
      }
      const targetGeneration = bridge.sessionSelectionGeneration
      const targetKey = bridge.activeKey
      const targetBackend = await bridge.ensureActiveBackend()
      const assertTarget = () => {
        if (targetGeneration !== bridge.sessionSelectionGeneration || targetKey !== bridge.activeKey
          || bridge.activeCwd !== target || bridge.getActiveBackend() !== targetBackend) {
          throw new Error('会话已切换，未更新迁移目标')
        }
      }
      assertTarget()
      if (state?.model) {
        await targetBackend.client.setModel(state.model.provider, state.model.id)
        assertTarget()
      }
      await bridge.syncBackendSession(targetBackend)
      assertTarget()
      await bridge.pushSessionInfo()
      return null
    }
    const source = resolve(sessionPath)
    const targetDir = bridge.sessionDirFor(target)
    const targetPath = join(targetDir, basename(source))
    if (targetPath === source) throw new Error('项目会话目录编码冲突，未迁移')
    if ([...bridge.backendPool.values()].some((other) => other !== backend
      && other.sessionPath && [source, targetPath].includes(resolve(other.sessionPath)))) {
      throw new Error('会话路径仍由其他后端占用，未迁移')
    }
    if (await pathExists(targetPath)) throw new Error('目标已存在同名会话，未覆盖')
    assertOwner()
    if (backend) {
      backend.historyMutation = true
      backend.busy = true
      stopAttempted = true
      bridge.markSubagentBackendGone(backend, false)
      await bridge.stopHistoryWriter(backend)
      stopped = true
      assertOwner()
    }
    const { header, body } = sessionFileParts(await readFile(source))
    assertOwner()
    // Capture remains ancillary to this explicit migration.
    await bridge.usageLedger?.captureSession(source).catch(reportUsageError)
    assertOwner()
    if (header.type !== 'session' || !header.cwd || resolve(header.cwd) !== resolve(fromCwd)) {
      throw new Error('会话归属已变化，未迁移')
    }
    await mkdir(targetDir, { recursive: true })
    assertOwner()
    staged = join(targetDir, `.${basename(source)}.${randomUUID()}.tmp`)
    await writeFile(staged, [JSON.stringify({ ...header, cwd: target }), body], { flag: 'wx' })
    assertOwner()
    await link(staged, targetPath) // Atomic no-replace publication; never overwrite a target.
    published = targetPath
    await bridge.usageLedger?.captureSession(targetPath).catch(reportUsageError)
    assertOwner()
    await unlink(staged)
    staged = undefined
    assertOwner()
    const preference = bridge.sessionModelPreferences?.getSessionModel(source)
    if (preference) await bridge.sessionModelPreferences!.setSessionModel(targetPath, preference)
    assertOwner()
    await unlink(source)
    sourceRemoved = true
    bridge.forgetRemovedSessionSource(source)
    bridge.sessionListCache?.invalidate(fromCwd)
    bridge.sessionListCache?.invalidate(target)
    bridge.sessionManagers.delete(targetPath)
    bridge.sessionManagerSignatures.delete(targetPath)
    assertOwner()
    const activated = await bridge.switchSession(targetPath)
    if (activated.cancelled) throw new Error('迁移后选择已变化')
    await bridge.refreshSidebarSessions()
    if (usageWarning && bridge.activeSessionPath === targetPath) bridge.setStatus({ error: usageWarning })
    return targetPath
  } catch (error) {
    if (backend && stopAttempted && !stopped) bridge.retainStoppingBackend(backend)
    if (stopped && generation === bridge.sessionSelectionGeneration && key === bridge.activeKey) {
      bridge.setStatus({ phase: 'error', cwd: fromCwd, error: '迁移未完成，原 Agent 已退出；请重新选择可用会话。' })
    }
    if (published) throw new Error(`会话已保存到 ${published}；${sourceRemoved ? '源文件已移除' : '源文件仍保留'}${staged ? `，临时文件：${staged}` : ''}，迁移后续步骤未完成：${String(error)}`)
    if (staged) throw new Error(`迁移未发布目标，源文件仍保留；临时文件可能保留在 ${staged}：${String(error)}`)
    throw error
  } finally {
    if (backend && stopAttempted) {
      backend.historyMutation = false
      backend.busy = false
    }
  }
}

export function retainSessionFileResources(bridge: SessionTransferPort, resources: object): void {
  (bridge.nativeSessionFileUnknown ??= new Set()).add(resources)
}

/** Scoped persisted-file branch of the legacy methods. No target SDK startup. */
async function mutateNativeSessionFile(bridge: SessionTransferPort, operation: 'delete' | 'migrate',
  hooks: NativeP4SessionCoreHooks,
  destination?: string): Promise<string | null> {
  hooks.assertCurrent()
  bridge.assertHistoryAvailable()
  const source = hooks.source.sessionPath
  if (!source || !hooks.source.sessionId || !bridge.usageLedger) throw new Error('Actual archived native source required')
  const backend = operation === 'delete' ? bridge.sessionBackend(source) : bridge.getActiveBackend()
  if ((!backend && operation === 'migrate') || (backend && (backend.sessionPath !== source || resolve(backend.cwd) !== hooks.source.cwd))) {
    throw new Error('Actual archived native source required')
  }
  const targetCwd = destination === undefined ? undefined : resolve(destination)
  if (operation === 'migrate' && (!destination || targetCwd !== destination || targetCwd === hooks.source.cwd)) throw new Error('Distinct exact migration destination required')
  const targetDir = targetCwd ? bridge.sessionDirFor(targetCwd) : undefined
  const targetPath = targetDir ? join(targetDir, basename(source)) : undefined
  if (dirname(source) !== bridge.sessionDirFor(hooks.source.cwd) || targetPath === source) throw new Error('Native session bucket mismatch')
  const removals = bridge.sessionRemovalPaths ??= new Set<string>()
  if (removals.has(source) || (targetPath && removals.has(targetPath))) throw new Error('Native session file pending')
  removals.add(source)
  if (targetPath) removals.add(targetPath)
  try {
    if (backend) {
      backend.historyMutation = true
      backend.busy = true
      hooks.assertCurrent()
      // Stopping the writer alone leaves the file intact. Delete marks
      // invocation in mutateSessionFile, after the source is verified.
      if (operation === 'migrate') hooks.beforeMutation()
      bridge.markSubagentBackendGone(backend, false)
      await bridge.stopHistoryWriter(backend)
    }
    await mutateSessionFile({
      source, target: targetPath && targetCwd ? { cwd: targetCwd, path: targetPath } : undefined,
      hooks, ledger: bridge.usageLedger, preferences: bridge.sessionModelPreferences,
      assertDestinationFree: path => {
        if ([...bridge.backendPool.values()].some(other => other !== backend && other.sessionPath === path)) {
          throw new Error('Native destination writer occupied')
        }
      },
      forgetSource: path => bridge.forgetRemovedSessionSource(path),
      retain: resources => bridge.retainSessionFileResources(resources)
    })
    // Metadata failures after unlink retain accepted/partial facts, never retryable.
    await bridge.finishSessionRemoval(source, hooks.source.cwd, operation === 'delete')
    if (targetCwd) bridge.sessionListCache?.invalidate(targetCwd)
    if (targetPath) {
      bridge.sessionManagers.delete(targetPath)
      bridge.sessionManagerSignatures.delete(targetPath)
    }
    hooks.completed()
    return targetPath ?? null
  } finally {
    // Resource uncertainty stays in the original transaction record. The
    // settled UI operation releases its navigation and dispatch reservations.
    removals.delete(source)
    if (targetPath) removals.delete(targetPath)
    if (backend) {
      backend.historyMutation = false
      backend.busy = false
    }
  }
}

export async function deleteSession(bridge: SessionTransferPort, sessionPath: string,
  nativeIntent?: NativeP4SessionCoreHooks
): Promise<DeleteSessionResult> {
  if (nativeIntent) {
    if (sessionPath !== nativeIntent.source.sessionPath) throw new Error('Native deletion source changed')
    await mutateNativeSessionFile(bridge, 'delete', nativeIntent)
    return { activeSessionChanged: true }
  }
  bridge.assertHistoryAvailable()
  const target = await bridge.resolveListedSession(sessionPath)
  const removals = bridge.sessionRemovalPaths ??= new Set<string>()
  if (removals.has(target)) throw new Error('会话删除仍在处理，请稍后重试')
  removals.add(target)
  try { return await removeArchivedSession(bridge, target) }
  finally { removals.delete(target) }
}

async function removeArchivedSession(bridge: SessionTransferPort, target: string): Promise<DeleteSessionResult> {
  const selection = bridge.sessionSelectionGeneration
  let usageWarning: string | undefined
  const backendKey = bridge.backendKeysBySessionPath.get(target) ?? target
  await bridge.stopBackend(backendKey)

  await bridge.usageLedger?.captureSession(target).catch(error => {
    console.warn('[oneiron] usage capture:', error)
    usageWarning = '用量采集失败；会话已按明确操作删除，原账本保留。'
  })
  if (bridge.backendPool.getStart?.(target) || bridge.backendKeysBySessionPath.has(target)
    || [...bridge.backendPool.values()].some(backend => backend.sessionPath && resolve(backend.sessionPath) === target)) {
    throw new Error('会话已重新启用，未删除')
  }
  await unlink(target)
  const ownerCwd = bridge.sessionManagers.get(target)?.getCwd()
  bridge.forgetRemovedSessionSource(target)
  bridge.deletedSubagentParentPaths ??= new Set()
  bridge.deletedSubagentParentPaths.add(target)
  bridge.subagentVisibilityRevision = (bridge.subagentVisibilityRevision ?? 0) + 1
  bridge.pushSubagentSessions()
  if (ownerCwd) bridge.sessionListCache?.invalidate(ownerCwd)
  const wasUnread = bridge.unreadSessionPaths.delete(target)
  if (wasUnread) bridge.pushUnreadSessions()
  await bridge.sessionModelPreferences?.deleteSessionModel(target)
  const active = bridge.activeSessionPath === target
  if (active) {
    bridge.activeSessionPath = undefined
    bridge.activeKey = bridge.newSessionKey(bridge.activeCwd ?? bridge.status.cwd ?? dirname(target))
    bridge.setStatus({ phase: 'ready', error: undefined, cwd: bridge.activeCwd })
    bridge.pushRunCheckpoint()
  }
  await bridge.pushSessionInfo()
  void bridge.refreshSidebarSessions()
  if (usageWarning && selection === bridge.sessionSelectionGeneration) bridge.setStatus({ error: usageWarning })
  return { activeSessionChanged: active }
}
