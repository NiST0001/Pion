import { lstat, realpath, rename } from 'node:fs/promises'
import { basename, dirname, join, resolve, sep } from 'node:path'
import type { AgentBridge } from '../../../main/agent/agent-bridge'
import { mutateSessionFile } from '../../../main/agent/agent-bridge/session-files'
import { sessionDiscoveryDirectory } from '../../../main/agent/session-discovery'
import type { AppSettings } from '../../../main/app-settings'
import type { CommandRunner } from '../../../main/command-runner'
import { worktreeDirectoryName } from '../../../main/git'
import type { ProjectStore } from '../../../main/projects'
import { ProjectPaths } from '../../../main/project-paths'
import type { RunStore } from '../../../main/run-store'
import type { SessionOrganizationStore } from '../../../main/session-organization'
import type { UsageLedgerCollector } from '../../../shared/usage-overview'
import { validateProjectRename, type ProjectRename } from '../../../shared/desktop-protocol/native-project-picker'
import { worktreeCommand } from '../business/worktree-helper'
import type { NativeDisplaySettingsStore } from '../system/display-settings'
import type { NativeDraftStore } from './draft-store'
import type { NativeReadingStore } from './reading-store'
import { readCatalogWorktrees } from './workspace'

interface RenamePorts {
  agentDir: string
  projects: ProjectStore
  bridge: Pick<AgentBridge, 'withNativeGitMutation' | 'assertNativeGitMutationReady' | 'withProjectRename' | 'streamSidebarMetadata'>
  runner: Pick<CommandRunner, 'run'>
  ledger: UsageLedgerCollector
  settings: AppSettings
  runStore: RunStore
  organization: SessionOrganizationStore
  drafts: NativeDraftStore
  reading: NativeReadingStore
  display: NativeDisplaySettingsStore
  assertIdle(cwd: string): void
  retain(resources: object): void
}

type Undo = () => Promise<void>
class RenameFailure extends Error {
  constructor(readonly reason: 'target' | 'exists' | 'git' | 'busy' | 'data' | 'partial') { super(reason) }
}

async function vacant(path: string) {
  try { await lstat(path) }
  catch (error) { if ((error as NodeJS.ErrnoException).code === 'ENOENT') return; throw error }
  throw new RenameFailure('exists')
}

/** Only this explicit action moves data. Catalog reads never repair Git or infer a new cwd. */
export async function renameProject(ports: RenamePorts, input: ProjectRename, current: () => void) {
  const { projectCwd: root, cwd, branch, name } = validateProjectRename(input)
  const to = join(dirname(cwd), branch === null ? name : worktreeDirectoryName(name))
  const primary = root === cwd
  const git = async (at: string, ...args: string[]) => {
    const { ok, stdout } = await worktreeCommand(ports.runner, at, args)
    if (!ok) throw new RenameFailure('git')
    return stdout.replace(/\r?\n$/, '')
  }
  const undo: Undo[] = []
  let partial = false
  try {
    current()
    if (dirname(cwd) === cwd || (branch === null ? cwd === to : branch === name)
      || resolve(cwd) !== cwd || resolve(root) !== root) throw new RenameFailure('target')
    const paths = await ports.projects.changeDirectories(async (projects, registries, publish) => {
      if (!projects.some(row => row.cwd === root)) throw new RenameFailure('target')
      const registry = await readCatalogWorktrees(root, current, registries.get(root))
      const trees = registry?.worktrees ?? []
      if (registry && registry.projectCwd !== root || branch !== null && !trees.some(row => row.cwd === cwd && row.gitBranch === branch)) {
        throw new RenameFailure('target')
      }
      if (await realpath(cwd) !== cwd || await realpath(root) !== root) throw new RenameFailure('target')
      if (cwd !== to) {
        await vacant(to)
        if ([...projects, ...trees].some(row => row.cwd === to || row.cwd.startsWith(to + sep))) throw new RenameFailure('exists')
      }
      const linked = new Map<string, string[]>()
      const moved = new Set([cwd])
      // Each registered subproject owns its own .git/worktrees registry.
      for (const project of projects) {
        const at = project.cwd
        if (at !== root && (cwd === to || !at.startsWith(cwd + sep))) continue
        if (at !== root) moved.add(at)
        const repo = at === root ? registry : await readCatalogWorktrees(at, current, registries.get(at))
        const branches = repo?.worktrees.filter(row => !row.isMain).map(row => row.cwd) ?? []
        if (branches.length) linked.set(at, branches)
        if (cwd !== to) for (const path of branches) if (path.startsWith(cwd + sep)) moved.add(path)
      }
      const directories = new Map<string, string>()
      if (cwd !== to) for (const old of moved) directories.set(old, to + old.slice(cwd.length))
      const check = () => {
        current()
        for (const path of moved) ports.assertIdle(path)
        ports.bridge.assertNativeGitMutationReady(cwd)
        if (!primary) ports.bridge.assertNativeGitMutationReady(root)
      }
      check()
      return ports.bridge.withNativeGitMutation(cwd, async () => {
        if (branch !== null && await git(cwd, 'check-ref-format', '--branch', name) !== name) throw new RenameFailure('git')
        const common = ['rev-parse', '--path-format=absolute', '--git-common-dir']
        for (const [at, branches] of linked) {
          const expected = await git(at, ...common)
          for (const path of branches) {
            if (!moved.has(at) && !moved.has(path)) continue
            if (await git(path, ...common) !== expected) throw new RenameFailure('target')
          }
        }
        return ports.bridge.withProjectRename(moved, check, async () => {
          const sessions = new Map<string, string>(), owners = new Map<string, string>(), ids = new Map<string, string>()
          for (const [before, after] of directories) {
            const bucket = sessionDiscoveryDirectory(after, ports.agentDir)
            for await (const row of ports.bridge.streamSidebarMetadata(before)) {
              const dest = join(bucket, basename(row.path))
              await vacant(dest)
              sessions.set(row.path, dest)
              owners.set(row.path, before)
              ids.set(row.path, row.id)
            }
          }
          const paths = new ProjectPaths(directories, sessions, owners)
          const reverse = paths.reverse()
          const moveSession = async (map: ProjectPaths, source: string, id: string, onMoved: () => void) => {
            const from = map.owners.get(source)!, dest = map.sessions.get(source)!
            let linked = false, removed = false
            try {
              await mutateSessionFile({ source, target: { cwd: map.cwd(from), path: dest }, parentPaths: map.sessions,
                ledger: ports.ledger, assertDestinationFree: () => {}, retain: ports.retain,
                forgetSource: () => { removed = true; onMoved() },
                hooks: { source: { cwd: from, sessionId: id, sessionPath: source },
                  assertCurrent: () => {}, beforeMutation: () => {}, committed: () => { linked = true } } })
            } finally { if (linked && !removed) partial = true }
          }
          // Keep the original mutation lease through repair, publication and any compensation.
          check()
          try {
            if (branch !== null) {
              if (await git(cwd, 'branch', '--show-current') !== branch) throw new RenameFailure('target')
              await git(cwd, 'branch', '-m', '--', branch, name)
              undo.push(async () => { await git(cwd, 'branch', '-m', '--', name, branch) })
            }
            if (directories.size) {
              const move = async (from: string, dest: string) => {
                await vacant(dest)
                if (primary) await rename(from, dest)
                else await git(root, 'worktree', 'move', '--', from, dest)
              }
              const repair = async (path: (cwd: string) => string) => {
                for (const [at, branches] of linked) {
                  if (moved.has(at)) await git(path(at), 'worktree', 'repair', ...branches.filter(p => moved.has(p)).map(path))
                }
              }
              await move(cwd, to)
              undo.push(async () => { await move(to, cwd); await repair(path => path) })
              await repair(paths.cwd)
              for (const [source, dest] of sessions) {
                const id = ids.get(source)!
                await moveSession(paths, source, id, () => undo.push(() => moveSession(reverse, dest, id, () => {})))
              }
              const stores = [ports.drafts, ports.reading, ports.organization, ports.display]
              for (const store of stores) {
                await store.rename(paths)
                undo.push(() => store.rename(reverse))
              }
              await ports.settings.renameSessions(paths.sessions)
              undo.push(() => ports.settings.renameSessions(reverse.sessions))
              undo.push(() => ports.runStore.renameProject(reverse))
              await ports.runStore.renameProject(paths)
              await publish(directories)
            }
            return paths
          } catch (error) {
            for (const revert of undo.reverse()) {
              try { await revert() } catch { partial = true }
            }
            throw error instanceof RenameFailure ? error : new RenameFailure('data')
          }
        })
      })
    })
    return { saved: true, cwd, nextCwd: to, directories: [...paths.directories], sessions: [...paths.sessions] }
  } catch (error) {
    return { saved: false, cwd, reason: partial ? 'partial' : error instanceof RenameFailure ? error.reason : 'busy' }
  }
}
