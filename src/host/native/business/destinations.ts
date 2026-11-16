import { lstatSync, realpathSync } from 'node:fs'
import { isAbsolute, resolve } from 'node:path'
import type { ProjectStore } from '../../../main/projects'
import type { BranchInfo } from '../../../shared/types'

/** Registered projects remain valid metadata destinations without Git. Branch
 * destinations additionally require a successful, exact Git registry receipt.
 * No directory creation, SDK preparation, credentials or implicit discovery. */
export function createNativeP4Destinations(ports: {
  projects: Pick<ProjectStore, 'list' | 'captureNativeMembership'>
  listWorktrees(cwd: string): Promise<BranchInfo[]>
}) {
  function directory(cwd: string): string {
    if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0') || realpathSync(cwd) !== cwd) throw new Error('Canonical destination required')
    const stat = lstatSync(cwd, { bigint: true })
    if (!stat.isDirectory() || stat.isSymbolicLink()) throw new Error('Destination directory unavailable')
    return `${stat.dev}:${stat.ino}`
  }
  async function discover(guard: () => void) {
    guard()
    const projects = await ports.projects.list(); guard()
    const rows = new Map<string, { cwd: string; title: string; project: string; assertMembership(): void }>()
    for (const project of projects) {
      const membership = await ports.projects.captureNativeMembership(project.cwd, guard); guard()
      directory(project.cwd)
      rows.set(project.cwd, { cwd: project.cwd, title: project.name, project: project.cwd, assertMembership: membership })
      let registered: BranchInfo[]
      try { registered = await ports.listWorktrees(project.cwd) }
      catch { guard(); membership(); continue } // ProjectStore proof stays distinct from unavailable Git proof.
      guard(); membership()
      for (const branch of registered) {
        directory(branch.cwd)
        rows.set(branch.cwd, { cwd: branch.cwd, title: branch.isMain ? project.name : `${project.name} · ${branch.name}`,
          project: project.cwd, assertMembership: membership })
      }
    }
    return rows
  }
  return {
    async list(guard: () => void) {
      const rows = await discover(guard); guard()
      return [...rows.values()].map(({ cwd, title }) => ({ cwd, title }))
    },
    async capture(cwd: string, guard: () => void): Promise<() => void> {
      const row = (await discover(guard)).get(cwd); guard()
      if (!row) throw new Error('Destination is absent from registered projects/worktrees')
      const identity = directory(cwd)
      return () => { guard(); row.assertMembership(); if (directory(cwd) !== identity) throw new Error('Destination identity changed') }
    }
  }
}
