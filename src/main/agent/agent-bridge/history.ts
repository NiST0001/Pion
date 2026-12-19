import { CAPABILITY_RUNTIME_COMMAND } from '../../../shared/capability-settings'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { SessionEntriesPage, SessionHistoryIndex, SessionTaskRun, SlashCommandInfo, WireEntry } from '../../../shared/types'
import { toTreeNodeLite } from '../wire'
import { projectHistoryEntries, projectHistoryIndex, projectHistoryPage, projectSessionTaskHistory } from './history-projection'
import { BUILTIN_SLASH_COMMANDS } from '../constants'
import type { PushedTree } from '../types'
import type { BridgeRuntime } from './runtime'

type HistoryPort = Pick<BridgeRuntime,
  | 'activeSessionPath' | 'assertSessionLoadAllowed' | 'captureSessionBranch' | 'getActiveBackend'
  | 'getActiveEntries' | 'openCurrentSessionManager' | 'openSessionManager' | 'readCapabilityCommands'
  | 'resolveListedSessionSource' | 'waitForActiveBackend'
>

export async function getActiveEntries(
  bridge: HistoryPort,
  requestedSessionPath?: string
): Promise<{ entries: SessionEntry[]; leafId: string | null } | null> {
  const backend = bridge.getActiveBackend()
  try {
    if (requestedSessionPath) {
      const { manager, path } = await bridge.resolveListedSessionSource(requestedSessionPath)
      bridge.assertSessionLoadAllowed(path)
      return { entries: manager.getEntries(), leafId: manager.getLeafId() }
    }
    const sessionPath = bridge.activeSessionPath ?? backend?.sessionPath
    if (sessionPath) {
      const manager = bridge.openSessionManager(sessionPath)
      return { entries: manager.getEntries(), leafId: manager.getLeafId() }
    }
    if (backend) {
      const { entries, leafId } = await backend.client.getEntries()
      return { entries, leafId }
    }
    return { entries: [], leafId: null }
  } catch {
    return null
  }
}

export async function getEntries(bridge: HistoryPort): Promise<{ entries: WireEntry[]; leafId: string | null } | null> {
  const result = await bridge.getActiveEntries()
  if (!result) return null
  return projectHistoryEntries(result)
}

export async function getHistoryIndex(bridge: HistoryPort, sessionPath?: string): Promise<SessionHistoryIndex | null> {
  try {
    const backend = bridge.getActiveBackend()
    const source = sessionPath ? await bridge.resolveListedSessionSource(sessionPath) : undefined
    const target = source?.path ?? bridge.activeSessionPath ?? backend?.sessionPath
    if (!target) return null
    const manager = source?.manager ?? await bridge.openCurrentSessionManager(target)
    bridge.assertSessionLoadAllowed(target)
    const { branch: entries, leafId } = bridge.captureSessionBranch(target, manager)
    return projectHistoryIndex(target, entries, leafId)
  } catch {
    return null
  }
}

export async function getSessionTaskHistory(bridge: HistoryPort, sessionPath: string): Promise<SessionTaskRun[]> {
  const { path, manager } = await bridge.resolveListedSessionSource(sessionPath)
  return projectSessionTaskHistory(bridge.captureSessionBranch(path, manager).branch)
}

export async function getEntriesPage(
  bridge: HistoryPort,
  before?: number,
  limit = 160,
  sessionPath?: string
): Promise<SessionEntriesPage | null> {
  const result = await bridge.getActiveEntries(sessionPath)
  if (!result) return null
  return projectHistoryPage(result, before, limit)
}

export async function getTree(bridge: HistoryPort): Promise<PushedTree | null> {
  const backend = bridge.getActiveBackend()
  try {
    const result = backend?.phase === 'running'
      ? await backend.client.getTree()
      : bridge.activeSessionPath
        ? (() => {
            const manager = bridge.openSessionManager(bridge.activeSessionPath as string)
            return { tree: manager.getTree(), leafId: manager.getLeafId() }
          })()
        : { tree: [], leafId: null }
    return { tree: result.tree.map(toTreeNodeLite), leafId: result.leafId }
  } catch {
    return null
  }
}

export async function getCommands(bridge: HistoryPort): Promise<SlashCommandInfo[]> {
  const merged = new Map(BUILTIN_SLASH_COMMANDS.map((command) => [command.name, command]))
  const backend = await bridge.waitForActiveBackend()
  if (!backend) return [...merged.values()]
  try {
    const commands = await bridge.readCapabilityCommands(backend)
    for (const { name, description, source } of commands) {
      if (name === CAPABILITY_RUNTIME_COMMAND) continue
      if (!merged.has(name)) merged.set(name, { name, description, source })
    }
  } catch {
    // Built-ins remain available even while extension command discovery fails.
  }
  return [...merged.values()]
}
