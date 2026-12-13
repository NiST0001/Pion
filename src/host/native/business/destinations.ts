import type { ProjectStore } from '../../../main/projects'
import type { BranchInfo } from '../../../shared/types'

/** Project membership suffices for a registered cwd. Other destinations require
 * an exact Git registry entry from one of those projects. */
export function createNativeP4Destinations(ports: {
  projects: Pick<ProjectStore, 'captureNativeProjects'>
  listWorktrees(cwd: string): Promise<BranchInfo[]>
}) {
  async function branches(cwd: string) {
    try { return await ports.listWorktrees(cwd) }
    catch { return [] } // Unavailable Git leaves the registered project usable.
  }
  return {
    async list(assertCurrent: () => void) {
      assertCurrent()
      const { projects, guard } = await ports.projects.captureNativeProjects(assertCurrent)
      guard()
      const rows = new Map<string, string>()
      for (const project of projects) {
        rows.set(project.cwd, project.name)
        const registered = await branches(project.cwd)
        guard()
        for (const branch of registered) {
          rows.set(branch.cwd, branch.isMain ? project.name : `${project.name} · ${branch.name}`)
        }
      }
      return Array.from(rows, ([cwd, title]) => ({ cwd, title }))
    },
    async capture(cwd: string, assertCurrent: () => void): Promise<() => void> {
      assertCurrent()
      const { projects, guard } = await ports.projects.captureNativeProjects(assertCurrent)
      guard()
      if (projects.some(project => project.cwd === cwd)) return guard
      for (const project of projects) {
        const registered = await branches(project.cwd)
        guard()
        if (registered.some(branch => branch.cwd === cwd)) return guard
      }
      throw new Error('Destination is absent from registered projects/worktrees')
    }
  }
}
