import type { AsyncLocalStorage } from 'node:async_hooks'
import { isAbsolute, join, relative, resolve, sep } from 'node:path'
import type { AgentBridge } from '../../main/agent/agent-bridge'
import { CommandRunner } from '../../main/command-runner'
import type { GitService } from '../../main/git-service'
import type { ProjectStore } from '../../main/projects'
import type { TerminalService } from '../../main/terminal-service'
import type { VerificationService } from '../../main/verification'
import { isNativeGitConflictMutation } from '../../shared/desktop-protocol/native-p4-git'
import { createNativeP4GitDomain, type NativeP4GitPorts } from '../native/business/git'
import { createNativeP4GitSource } from '../native/business/git-source'
import type { NativeBusinessDomain } from '../native/business/types'
import { createNativeWorktreeHelperScope } from '../native/business/worktree-helper'
import { createNativeP4WorktreeSource } from '../native/business/worktree-source'

interface GitWorkspacePorts {
  userData: string
  readOnly: boolean
  git: GitService
  gitFsHelper?: string
  projects: ProjectStore
  bridge: AgentBridge
  terminal?: TerminalService
  verification: VerificationService
  nativeConflictReadback: AsyncLocalStorage<true>
  publishConflictSnapshot: NativeP4GitPorts['publishConflictSnapshot']
  assertCurrent(): void
  documentClosed(): boolean
}

/** Project operations and the Git domain share one worktree lifecycle and mutation lane. */
export function createGitWorkspace({
  userData, readOnly, git, gitFsHelper, projects, bridge, terminal, verification,
  nativeConflictReadback, publishConflictSnapshot, assertCurrent, documentClosed
}: GitWorkspacePorts) {
  const legacyRoleRoot = join(userData, 'workflow-worktrees')
  const assertExternalGitIdle = (cwd: string) => {
    assertCurrent()
    // Keep native Git writes out of retired role directories without loading old
    // workflow records. Branch deletion also checks the shared Git-side guard.
    const path = resolve(cwd)
    const fromLegacyRoot = relative(legacyRoleRoot, path)
    if (path.split(sep).some(part => part.toLowerCase() === '.pion-workflow-worktrees')
      || (!isAbsolute(fromLegacyRoot) && fromLegacyRoot !== '..' && !fromLegacyRoot.startsWith(`..${sep}`))) {
      throw new Error('Historical workflow worktree is protected')
    }
    verification.assertWorktreeDeletionIdle(cwd)
    terminal?.assertWorktreeDeletionIdle(cwd)
  }
  const assertMutationReady = (cwd: string) => {
    bridge.assertNativeGitMutationReady(cwd)
    assertExternalGitIdle(cwd)
  }
  const worktreeRunner = new CommandRunner()
  const worktreeHelper = createNativeWorktreeHelperScope({
    runner: worktreeRunner, assertCurrent, assertMutationReady,
    withMutation: (cwd, work) => bridge.withNativeGitMutation(cwd, work)
  })
  const worktreeLifecycle = createNativeP4WorktreeSource({
    bridge, helperScope: worktreeHelper, assertCurrent, assertExternalIdle: assertExternalGitIdle,
    terminal: terminal ? { kind: 'enabled', assertIdle: cwd => terminal.assertWorktreeDeletionIdle(cwd) } : { kind: 'disabled' }
  })
  const nativeGitSource = createNativeP4GitSource({
    git, gitFsHelper, runner: new CommandRunner(), assertCurrent, assertMutationReady, worktreeLifecycle,
    assertTrusted: cwd => { if (bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Git project trust required') }
  })
  const domain = createNativeP4GitDomain({ ...nativeGitSource, publishConflictSnapshot })
  const gitDomain: NativeBusinessDomain = {
    ...domain,
    async execute(operation, args, context) {
      if (operation === 'readConflict' || isNativeGitConflictMutation(operation)) {
        const cwd = context.target?.cwd
        const guard = () => {
          context.assertCurrent()
          if (readOnly || documentClosed() || !cwd || (args as { root?: string }).root !== cwd) throw new Error('Git conflict target unavailable')
        }
        guard()
        const { projects: registered, guard: membership } = await projects.captureNativeProjects(guard)
        if (!registered.some(row => row.cwd === cwd)) {
          const worktrees = await nativeGitSource.listWorktrees(cwd!); membership()
          const main = worktrees.find(row => row.isMain)
          if (!main || !registered.some(row => row.cwd === main.cwd)) throw new Error('Git conflict project registration required')
          const ownerWorktrees = await nativeGitSource.listWorktrees(main.cwd); membership()
          if (JSON.stringify(ownerWorktrees) !== JSON.stringify(worktrees)) throw new Error('Git conflict worktree registration changed')
        }
        const captured = { ...context, assertCurrent: membership }
        membership()
        if (operation === 'readConflict') return domain.execute(operation, args, captured)
        return bridge.withNativeGitMutation(cwd!, () => nativeConflictReadback.run(true, async () =>
          domain.execute(operation, args, captured)))
      }
      return ['stage', 'unstage', 'discard', 'commit', 'applySelection', 'createWorktree', 'deleteWorktree', 'renameBranch'].includes(operation)
        ? bridge.withNativeGitMutation(context.target!.cwd, () => Promise.resolve(domain.execute(operation, args, context)))
        : domain.execute(operation, args, context)
    }
  }
  return { nativeGitSource, gitDomain, worktreeRunner, worktreeHelper, assertExternalGitIdle }
}
