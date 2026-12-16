import { randomUUID } from 'node:crypto'
import { lstat, readdir, realpath, rm } from 'node:fs/promises'
import { homedir } from 'node:os'
import { dirname, join, resolve, sep } from 'node:path'
import type { AgentBridge } from '../../../main/agent/agent-bridge'
import { pathExists } from '../../../main/agent/utils'
import { parseGitWorktrees, type ProjectWorktreeRegistry } from '../../../main/git'
import type { ProjectStore } from '../../../main/projects'
import type { SessionOrganizationStore } from '../../../main/session-organization'
import type { ProjectDelete, ProjectTarget } from '../../../shared/desktop-protocol/native-project-picker'
import type { ProjectMeta } from '../../../shared/types'
import type { createNativeP4GitSource } from '../business/git-source'
import type { createNativeConversationService } from './conversation'
import { catalogSessionLabel } from './project-catalog'
import { readCatalogWorktrees } from './workspace'

interface Ports {
  projects: ProjectStore
  organization: SessionOrganizationStore
  bridge: Pick<AgentBridge, 'streamSidebarMetadata' | 'assertNativeGitMutationReady' | 'withNativeGitMutation'
    | 'withProjectWritersStopped' | 'deleteProjectSession'>
  git: Pick<ReturnType<typeof createNativeP4GitSource>, 'deleteBranch'>
  ownerId: number
  userData: string
  agentDir: string
  assertIdle(cwd: string): void
  conversation: Pick<ReturnType<typeof createNativeConversationService>, 'selectedTarget' | 'withExternalMutation'>
}

type Directory = { kind: 'project' | 'branch'; cwd: string; projectCwd: string; name: string; selectable: boolean }
type Session = { kind: 'session'; cwd: string; name: string; sessionId: string; sessionPath: string }
type Item = Directory | Session
interface Review { target: ProjectTarget; reviewId: string; items: Item[]; directories: Directory[]; identities: Map<string, string> }
const inside = (path: string, root: string) => path === root || path.startsWith(root + sep)

async function identity(cwd: string) {
  const stat = await lstat(cwd, { bigint: true })
  if (!stat.isDirectory() || await realpath(cwd) !== cwd) throw new Error('Project directory changed')
  return `${stat.dev}:${stat.ino}`
}

/** Only descend along the prefixes of retained paths. A retained child keeps its
 * parent directories; ordinary subtrees and symlinks are removed as units. */
async function removeExcept(cwd: string, keep: string[], guard: () => void): Promise<void> {
  guard()
  if (keep.includes(cwd)) return
  const children = keep.filter(path => inside(path, cwd))
  if (!children.length) return rm(cwd, { recursive: true })
  for (const entry of await readdir(cwd, { withFileTypes: true })) {
    const path = join(cwd, entry.name)
    if (children.some(child => inside(child, path)) && !entry.isDirectory()) continue
    await removeExcept(path, children, guard)
  }
}

/** The UI chooses indices in one host-owned review. No file paths from the
 * checked list are interpreted as filesystem instructions. */
export function createProjectDeletion(ports: Ports) {
  let review: Review | undefined
  const profiles = [ports.userData, ports.agentDir]
  async function layout(target: ProjectTarget, projects: ProjectMeta[], registries: ReadonlyMap<string, ProjectWorktreeRegistry>,
    guard: () => void) {
    const { cwd, projectCwd, branch } = target
    const owner = projects.find(p => p.cwd === projectCwd)
    if (!owner || resolve(cwd) !== cwd || dirname(cwd) === cwd) throw new Error('Project unavailable')
    const directories: Directory[] = []
    const roots = branch === null ? [owner, ...projects.filter(p => p !== owner && inside(p.cwd, cwd))] : [owner]
    const keep = [...profiles]
    // Linked checkouts owned by a different registered repository stay with it.
    for (const [root, registry] of registries) {
      if (!registry || !('output' in registry) || roots.some(p => p.cwd === root)) continue
      for (const tree of parseGitWorktrees(registry.output)) if (inside(tree.path, cwd)) keep.push(tree.path)
    }
    for (const root of roots) {
      const repo = await readCatalogWorktrees(root.cwd, guard, registries.get(root.cwd))
      if (repo && repo.projectCwd !== root.cwd) throw new Error('Project owner changed')
      if (branch === null) directories.push({ kind: 'project', cwd: root.cwd, projectCwd: root.cwd, name: root.name,
        selectable: !profiles.some(path => inside(root.cwd, path)) && !inside(homedir(), root.cwd) })
      for (const tree of repo?.worktrees ?? []) {
        if (tree.isMain || (branch !== null && (tree.cwd !== cwd || tree.gitBranch !== branch))) continue
        const linked = tree.cwd
        const nested = projects.some(p => inside(p.cwd, linked)) || repo?.worktrees.some(t => t !== tree && inside(t.cwd, linked))
        const managed = !inside(linked, root.cwd) || dirname(linked) === join(root.cwd, '.pion-worktrees')
        directories.push({ kind: 'branch', cwd: linked, projectCwd: root.cwd, name: tree.gitBranch ?? '游离 HEAD',
          selectable: !!tree.gitBranch && managed && !nested && !inside(homedir(), linked)
            && !keep.some(path => inside(path, linked) || inside(linked, path)) })
      }
    }
    if (!directories.length) throw new Error('Branch changed')
    // A nested project's external checkout may itself be inside another
    // repository's checkout. Git removes that whole tree in one operation.
    for (const dir of directories) {
      if (dir.kind === 'branch' && directories.some(other => other.projectCwd !== dir.projectCwd && inside(other.cwd, dir.cwd))) {
        dir.selectable = false
      }
    }
    return { directories, keep }
  }

  async function preview(target: ProjectTarget, guard: () => void) {
    review = undefined
    const registries = new Map<string, ProjectWorktreeRegistry>()
    const projects = await ports.projects.listGrouped((cwd, registry) => registries.set(cwd, registry))
    const { directories } = await layout(target, projects, registries, guard)
    const organization = await ports.organization.get()
    const archived = new Set(organization.sessions.filter(s => s.archived).map(s => s.path))
    const items: Item[] = []
    const identities = new Map<string, string>()
    let archivedCount = 0
    for (const dir of directories) {
      guard()
      if (dir.selectable) identities.set(dir.cwd, await identity(dir.cwd))
      items.push(dir)
      for await (const row of ports.bridge.streamSidebarMetadata(dir.cwd)) {
        if (archived.has(row.path)) { archivedCount++; continue }
        items.push({ kind: 'session', cwd: dir.cwd, name: catalogSessionLabel(row), sessionId: row.id, sessionPath: row.path })
      }
    }
    guard()
    const reviewId = randomUUID()
    review = { target, reviewId, items, directories, identities }
    return { reviewId, items, archivedCount }
  }

  async function apply(plan: Review, selected: number[], guard: () => void) {
    const indices = new Map([...new Set(selected)].map(index => [plan.items[index], index]))
    const chosen = [...indices.keys()]
    const done: number[] = []
    const removed = new Map<string, null>()
    let reason = 'changed', warning: string | undefined
    const receipt = () => ({ reviewId: plan.reviewId, done, removed: [...removed.keys()], reason, warning })
    if (chosen.some(item => !item || (item.kind !== 'session' && !item.selectable))) return receipt()
    const sessions = chosen.filter(item => item.kind === 'session')
    const branches = chosen.filter((item): item is Directory => item.kind === 'branch')
    const folders = chosen.filter((item): item is Directory => item.kind === 'project').sort((a, b) => b.cwd.length - a.cwd.length)
    const cwds = new Set(chosen.map(item => item.cwd))
    const paths = new Set(sessions.map(s => s.sessionPath))
    const disk = new Set([...branches, ...folders].map(d => d.cwd))
    const checkouts = new Set(branches.map(d => d.cwd))
    const complete = (item: Item) => done.push(indices.get(item)!)
    try {
      await ports.projects.changeDirectories(async (projects, registries, publish) => {
        const { directories, keep } = await layout(plan.target, projects, registries, guard)
        if (JSON.stringify(directories) !== JSON.stringify(plan.directories)) return
        for (const path of disk) if (await identity(path) !== plan.identities.get(path)) return
        for (const dir of directories) if (!disk.has(dir.cwd)) keep.push(dir.cwd)
        const active = ports.conversation.selectedTarget()
        if (active && checkouts.has(active.cwd)) { reason = 'active'; return }
        reason = 'busy'
        const change = async (assertSelection: () => void) => {
          const current = () => { guard(); assertSelection() }
          const check = () => {
            current()
            for (const cwd of cwds) {
              ports.assertIdle(cwd)
              ports.bridge.assertNativeGitMutationReady(cwd)
            }
          }
          check()
          // Branch removal owns its own writer barrier in AgentBridge.deleteBranch.
          const stopWriter = (cwd: string, path?: string) => !checkouts.has(cwd) && (disk.has(cwd) || !!path && paths.has(path))
          const write = () => ports.bridge.withProjectWritersStopped(cwds, check, async () => {
            check()
            for (const dir of branches) {
              reason = 'git'
              const result = await ports.git.deleteBranch(dir.projectCwd, dir.cwd, dir.name, ports.ownerId, current)
              if (result.worktree !== 'removed') return
              removed.set(dir.cwd, null)
              if (result.branchState !== 'removed') { reason = 'branchKept'; return }
              complete(dir)
            }
            for (const session of sessions) {
              reason = 'session'
              await ports.bridge.deleteProjectSession(session, current, () => complete(session), message => { warning = message })
            }
            for (const dir of folders) {
              reason = 'directory'
              const linked = directories.some(other => other.kind === 'branch' && other.projectCwd === dir.cwd && !removed.has(other.cwd))
              if (linked) keep.push(join(dir.cwd, '.git'))
              const legacy = join(dir.cwd, '.pion-workflow-worktrees')
              if (await pathExists(legacy)) keep.push(legacy)
              if (await identity(dir.cwd) !== plan.identities.get(dir.cwd)) return
              await removeExcept(dir.cwd, keep, current)
              if (!linked) removed.set(dir.cwd, null)
              complete(dir)
            }
            reason = ''
          }, stopWriter)
          await ports.bridge.withNativeGitMutation(plan.target.projectCwd, () => sessions.length
            ? ports.organization.withSnapshot(async snapshot => {
                if (snapshot.sessions.some(s => s.archived && paths.has(s.path))) { reason = 'archived'; return }
                await write()
              })
            : write())
        }
        try {
          if (active && cwds.has(active.cwd)) await ports.conversation.withExternalMutation(active, change)
          else await change(guard)
        } finally {
          // A successful worktree remove remains a fact even if branch -d fails.
          if (removed.size) await publish(removed).catch(() => { reason = 'registration' })
        }
      })
    } catch { /* report the stage and committed subset, never replay it */ }
    return receipt()
  }

  return async (request: ProjectDelete, guard: () => void) => {
    guard()
    if (!request.confirmed) return preview(request, guard)
    if (!review || request.reviewId !== review.reviewId) throw new Error('Project review expired')
    const plan = review
    review = undefined
    return apply(plan, request.selected, guard)
  }
}
