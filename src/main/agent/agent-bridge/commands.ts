import type { NativeP4CommandLease } from '../../../host/native/business/commands'
import { basename, isAbsolute, join, resolve } from 'node:path'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { isDesktopInspection } from '../../../shared/slash-commands'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { capabilityBackendIdle, capabilityNeedsApplication } from '../capability-state'
import type { PiChangelog, SessionCommandInfo, SessionCommandTarget } from '../../../shared/slash-command-protocol'
import { readPiChangelog, sessionCommandExportPath } from '../slash-command-files'
import { copySessionAssistantText, exportOwnedSession, readSessionCommandInfo } from './session-commands'
import { RpcClient, parseSessionEntries } from '@earendil-works/pi-coding-agent'
import type { BridgeRuntime } from './runtime'

type CommandsPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'backendPool'
  | 'backendStillOwned' | 'capabilityHasPendingInteraction' | 'capturePendingScope' | 'compactNow'
  | 'dispatchLifecycle' | 'dispatchNextLocalFollowUp' | 'existingNativeBackend' | 'getActiveBackend'
  | 'getProjectTrust' | 'historyRevision' | 'nativeBackendAvailable' | 'nativeCommandReceipts'
  | 'policyPipes' | 'publishNativeModelMetadataHint' | 'requireHost' | 'runStore'
  | 'scheduleCapabilityApplications' | 'sessionDirFor' | 'sessionManagerSignatures' | 'sessionManagers'
  | 'sessionSelectionGeneration' | 'stopping' | 'win' | 'withSessionCommandRead' | 'withSessionOperation'
>

export async function importDesktopSession(bridge: CommandsPort, cwd: string, input: string, check: () => void): Promise<string> {
  return bridge.withSessionOperation(async () => {
    check()
    const source = resolve(cwd, input.replace(/^(['"])(.*)\1$/, '$2'))
    if (!source.endsWith('.jsonl')) return '用法：/import 文件.jsonl'
    const bytes = await readFile(source)
    const [header] = parseSessionEntries(bytes.toString('utf8'))
    if (header?.type !== 'session' || !header.id || !header.cwd || resolve(header.cwd) !== resolve(cwd)) {
      return '请在会话文件所属项目中导入有效的 Pi JSONL。'
    }
    const dir = bridge.sessionDirFor(cwd)
    await mkdir(dir, { recursive: true })
    check()
    const destination = join(dir, basename(source))
    if (source !== destination) {
      try { await writeFile(destination, bytes, { flag: 'wx', mode: 0o600 }) }
      catch (e) {
        if ((e as NodeJS.ErrnoException).code === 'EEXIST') return '同名会话已存在，请更改导入文件名。'
        throw e
      }
    }
    return `已导入 ${basename(source)}，可从侧栏或 /resume 打开。`
  })
}

/** Pure cache capture. A receipt exists only after explicit existing-SDK prepare. */
export function captureNativeCommandLease(
  bridge: CommandsPort,
  target: NativeConversationTarget,
  assertCurrent: () => void
): NativeP4CommandLease | null {
  assertCurrent()
  if (!target.sessionId || !target.sessionPath) return null
  const backend = bridge.existingNativeBackend(target)
  if (!backend || bridge.getActiveBackend() !== backend) return null
  const lease = bridge.nativeCommandReceipts?.get(backend)
  if (!lease || lease.scope.cwd !== target.cwd || lease.scope.sessionPath !== target.sessionPath
    || lease.scope.sessionId !== target.sessionId || lease.scope.selectionRevision !== target.selectionRevision) return null
  try { lease.assertCurrent() } catch { assertCurrent(); return null }
  return { ...lease, assertCurrent: () => { assertCurrent(); lease.assertCurrent() },
    assertIdle: ownControl => { assertCurrent(); lease.assertIdle(ownControl) },
    compact: (instructions, assertOperationCurrent = () => {}) => {
      const beforeMutation = () => { assertOperationCurrent(); assertCurrent() }
      beforeMutation(); return lease.compact(instructions, beforeMutation)
    } }
}

/** User-requested metadata only, never ensures a backend or reads a session file. */
export async function prepareNativeCommandLease(
  bridge: CommandsPort,
  target: NativeConversationTarget,
  assertCurrent: () => void
): Promise<NativeP4CommandLease | null> {
  assertCurrent()
  if (!target.sessionId || !target.sessionPath) return null
  const sessionId = target.sessionId
  const backend = bridge.existingNativeBackend(target)
  if (!backend || bridge.getActiveBackend() !== backend || !backend.liveState) return null
  const client = backend.client, win = bridge.win, frame = win?.webContents.mainFrame
  const capability = backend.capability, epoch = capability?.epoch
  const cwd = backend.cwd, path = backend.sessionPath, backendId = backend.liveState.backendId
  const selection = bridge.sessionSelectionGeneration, historyRevision = bridge.historyRevision
  const revision = backend.liveState.revision, trust = bridge.getProjectTrust(cwd).decision
  if (!backendId || !Number.isSafeInteger(revision) || revision < 0) return null
  const lifecycle = bridge.capturePendingScope(backend)
  const ownsBackend = () => bridge.nativeBackendAvailable(backend) && backend.client === client
    && bridge.getActiveBackend() === backend && backend.cwd === cwd && backend.sessionPath === path
    && backend.liveState?.backendId === backendId && backend.capability === capability && capability?.epoch === epoch
    && bridge.sessionSelectionGeneration === selection && bridge.win === win && win?.webContents.mainFrame === frame
    && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.() && !frame?.detached
  const check = () => {
    assertCurrent(); bridge.assertHistoryAvailable()
    if (!ownsBackend() || !win || bridge.activeCwd !== cwd || bridge.activeSessionPath !== path
      || bridge.historyRevision !== historyRevision || backend.liveState?.revision !== revision
      || lifecycle.runId !== backend.activeRunId || lifecycle.token !== bridge.dispatchLifecycle(backend).token
      || lifecycle.generation !== bridge.dispatchLifecycle(backend).generation) throw new Error('Native command target retired')
  }
  const stateCheck = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
    check()
    if (state.sessionId !== sessionId || state.sessionFile !== path) throw new Error('Native command SDK header changed')
  }
  check()
  const pipe = bridge.policyPipes.get(client)
  if (!pipe || !path) return null
  const readLeaf = async () => {
    const id = await pipe.runDesktop({ name: 'session-leaf', argument: '', sessionId, sessionPath: path, leafId: null })
    check()
    return id || null
  }
  const final = await client.getState(); stateCheck(final)
  const leafId = await readLeaf()
  let pending: Promise<void> | undefined
  const controls = backend.controlDispatchPromises ??= new Set()
  const idle = (ownControl = false) => {
    check()
    const others = [...controls].filter(work => work !== pending)
    if (backend.controlDispatchPromises !== controls
      || others.length > (ownControl ? 1 : 0)
      || !capabilityBackendIdle({ ...backend, controlDispatchPromises: new Set() })
      || backend.pendingRunIds.length || backend.localFollowUps?.length || backend.rawQueue?.steering.length
      || backend.rawQueue?.followUp.length || backend.directSteering?.length || backend.companionRunIds?.length
      || backend.subagentsModePending || bridge.capabilityHasPendingInteraction(backend)
      || (backend.sessionPath && bridge.runStore.hasUnsettledSessionRuns(backend.sessionPath))
      || (capability && capabilityNeedsApplication(backend))) throw new Error('Native command requires actual idle')
  }
  const lease: NativeP4CommandLease = {
    scope: { cwd, ...(path ? { sessionPath: path } : {}), sessionId, backendId,
      selectionRevision: target.selectionRevision, revision, leafId },
    statusText: `backend=${backendId}\nsession=${target.sessionId}\nleaf=${leafId ?? 'empty'}\nrevision=${revision}\nstreaming=${final.isStreaming}\ncompacting=${final.isCompacting}\npending=${final.pendingMessageCount}`,
    assertCurrent: check, assertIdle: ownControl => idle(ownControl),
    runDesktop: async (name, argument, assertOperationCurrent) => {
      assertOperationCurrent(); check()
      const request = { name, argument, sessionId, sessionPath: path, leafId }
      if (isDesktopInspection(name, argument)) {
        const text = await pipe.runDesktop(request)
        assertOperationCurrent(); check()
        return text
      }
      idle()
      if (trust !== 'trusted' || bridge.getProjectTrust(cwd).decision !== 'trusted') return '请先确认项目信任。'
      const work = pipe.runDesktop(request)
      const control = work.then(() => {}, () => {})
      controls.add(control)
      try {
        const text = await work
        if (ownsBackend() && name === 'scoped-models' && argument === 'next' && backend.liveState) {
          bridge.publishNativeModelMetadataHint(backend, client, capability, epoch, backend.liveState, 'model_change', true)
        }
        if (ownsBackend() && name === 'tree') {
          bridge.historyRevision += 1
          bridge.sessionManagers.delete(path)
          bridge.sessionManagerSignatures.delete(path)
        }
        return text
      } finally {
        controls.delete(control)
        if (bridge.nativeCommandReceipts.get(backend) === lease) bridge.nativeCommandReceipts.delete(backend)
      }
    },
    compact: (instructions, assertOperationCurrent = () => {}) => {
      const operationCheck = () => { assertOperationCurrent(); check() }
      const operationIdle = (ownControl = false) => { operationCheck(); idle(ownControl) }
      if (pending) throw new Error('Native command still pending')
      operationIdle()
      if (final.isStreaming !== false || final.isCompacting !== false || final.pendingMessageCount !== 0) throw new Error('Native command SDK idle unverified')
      const work = Promise.resolve().then(async () => {
        operationIdle()
        const current = await client.getState(); stateCheck(current); operationIdle()
        if (current.isStreaming !== false || current.isCompacting !== false || current.pendingMessageCount !== 0) throw new Error('Native command SDK idle unverified')
        if (await readLeaf() !== leafId) throw new Error('Native compact branch changed')
        operationIdle()
        if (trust !== 'trusted' || bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native compact project is untrusted')
        return bridge.compactNow(instructions, { assertCurrent: operationCheck, assertIdle: operationIdle, ownsBackend })
      })
      pending = work; controls.add(work)
      const release = () => {
        controls.delete(work)
        if (pending === work) pending = undefined
        if (bridge.nativeCommandReceipts.get(backend) === lease) bridge.nativeCommandReceipts.delete(backend)
        if (backend.client === client && bridge.backendStillOwned(backend) && backend.queueAutoReady
          && backend.localFollowUps?.length) bridge.dispatchNextLocalFollowUp(backend)
      }
      void work.then(release, release)
      return work
    }
  }
  check(); (bridge.nativeCommandReceipts ??= new WeakMap()).set(backend, lease)
  return lease
}

function captureSessionCommand(bridge: CommandsPort, target: SessionCommandTarget, ownerId: number, exporting = false) {
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const assertWindow = () => {
    if (!win || bridge.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
      || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) {
      throw new Error('只允许所属主窗口执行会话命令')
    }
  }
  assertWindow()
  bridge.assertHistoryAvailable()
  const validString = (value: unknown): value is string => typeof value === 'string'
    && value.length > 0 && !/[\x00-\x1f\x7f]/.test(value)
  if (!target || typeof target !== 'object' || Array.isArray(target)
    || !validString(target.cwd) || !isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd
    || !validString(target.sessionId)
    || (target.sessionPath !== undefined && (!validString(target.sessionPath)
      || !isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath))
    || (target.backendId !== undefined && !validString(target.backendId))) throw new Error('会话命令目标无效')
  const { cwd, sessionId, sessionPath: requestedSessionPath, backendId: requestedBackendId } = target
  const key = bridge.activeKey
  const sessionPath = bridge.activeSessionPath
  const backend = bridge.getActiveBackend()
  if (!backend || backend.phase !== 'running' || backend.historyMutation) throw new Error('所选会话后端尚未就绪，未启动新后端')
  const client = backend.client
  const backendId = backend.liveState?.backendId
  const generation = bridge.sessionSelectionGeneration
  const revision = bridge.historyRevision
  const lifecycle = bridge.capturePendingScope(backend)
  const assertOwned = () => {
    assertWindow()
    if (bridge.stopping
      || backend.phase !== 'running' || backend.historyStopFailed || (!exporting && backend.historyMutation)
      || key !== bridge.activeKey || key !== backend.key || bridge.getActiveBackend() !== backend
      || bridge.backendPool.get(backend.key) !== backend || client !== backend.client
      || backendId !== backend.liveState?.backendId || generation !== bridge.sessionSelectionGeneration
      || revision !== bridge.historyRevision || cwd !== bridge.activeCwd || cwd !== backend.cwd
      || sessionPath !== bridge.activeSessionPath || sessionPath !== backend.sessionPath
      || (requestedSessionPath !== undefined && sessionPath !== undefined && requestedSessionPath !== sessionPath)
      || (requestedBackendId !== undefined && requestedBackendId !== backendId)
      || (!exporting && (lifecycle.runId !== backend.activeRunId || lifecycle.token !== bridge.dispatchLifecycle(backend).token
        || lifecycle.generation !== bridge.dispatchLifecycle(backend).generation))) {
      throw new Error('窗口、会话或运行状态已变化，请重试会话命令')
    }
  }
  assertOwned()
  const expectedPath = requestedSessionPath ?? sessionPath
  const assertState = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
    assertOwned()
    if (!state || state.sessionId !== sessionId
      || (state.sessionFile !== undefined && (!validString(state.sessionFile)
        || !isAbsolute(state.sessionFile) || resolve(state.sessionFile) !== state.sessionFile))
      || (expectedPath !== undefined && state.sessionFile !== expectedPath)) throw new Error('SDK 会话身份已变化')
  }
  return { backend, client, cwd, sessionId, assertOwned, assertState }
}

/** Reads only an existing runtime; no factory, history-page approximation or model call. */
export async function getSessionCommandInfo(
  bridge: CommandsPort,
  target: SessionCommandTarget,
  ownerId: number,
  nativeGuard: () => void = () => {}
): Promise<SessionCommandInfo> {
  nativeGuard()
  const scope = captureSessionCommand(bridge, target, ownerId)
  const check = () => { nativeGuard(); scope.assertOwned() }
  return bridge.withSessionCommandRead(() => readSessionCommandInfo(scope, check))
}

export async function copyLastAssistantText(
  bridge: CommandsPort,
  target: SessionCommandTarget,
  ownerId: number,
  nativeGuard: () => void = () => {}
): Promise<boolean> {
  nativeGuard()
  const scope = captureSessionCommand(bridge, target, ownerId)
  const check = () => { nativeGuard(); scope.assertOwned() }
  return bridge.withSessionCommandRead(() => copySessionAssistantText(scope, check, () => bridge.requireHost()))
}

export async function getPiChangelog(bridge: CommandsPort, ownerId: number): Promise<PiChangelog> {
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const assertOwned = () => {
    if (!win || bridge.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
      || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) {
      throw new Error('只允许所属主窗口读取 Pi 更新日志')
    }
  }
  assertOwned()
  return bridge.withSessionCommandRead(async () => {
    const result = await readPiChangelog(assertOwned)
    assertOwned()
    return result
  })
}

export async function exportSessionForCommand(
  bridge: CommandsPort,
  target: SessionCommandTarget,
  outputPath: string | undefined,
  ownerId: number,
  nativeGuard: () => void = () => {}
): Promise<string> {
  nativeGuard()
  const scope = captureSessionCommand(bridge, target, ownerId, true)
  const backend = scope.backend
  const assertIdle = () => {
    nativeGuard(); scope.assertOwned()
  }
  assertIdle()
  if (backend.sessionExportPending) throw new Error('此会话已有导出请求')
  const destination = sessionCommandExportPath(scope.cwd, outputPath)
  // Do not use historyMutation: this writer is alive and every SDK event,
  // permission, usage and independent run must still be processed.
  backend.sessionExportPending = true
  return exportOwnedSession(scope, destination, assertIdle, () => {
    // The original export Promise has settled; release only its backend slot.
    backend.sessionExportPending = false
    bridge.scheduleCapabilityApplications()
    if (bridge.backendStillOwned(backend) && backend.queueAutoReady === true) bridge.dispatchNextLocalFollowUp(backend)
  })
}
