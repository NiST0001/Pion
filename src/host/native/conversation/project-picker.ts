import { realpath, stat } from 'node:fs/promises'
import { isAbsolute, resolve } from 'node:path'
import type { ProjectStore } from '../../../main/projects'
import { parseProjectMutation } from '../../../shared/desktop-protocol/native-project-picker'

export function createNativeProjectPicker(projects: Pick<ProjectStore, 'listGrouped' | 'touchCanonical' | 'removeCanonical'>) {
  const requireListed = async (cwd: string, guard: () => void) => {
    if (!isAbsolute(cwd) || resolve(cwd) !== cwd) throw new Error('Expected an exact project path')
    const records = await projects.listGrouped()
    guard()
    if (!records.some(project => project.cwd === cwd)) throw new Error('Project is not registered')
  }
  return {
    async mutate(method: 'project.add' | 'project.remove', raw: unknown, guard: () => void) {
      guard()
      const { cwd } = parseProjectMutation(raw)
      if (method === 'project.add') {
        if (!isAbsolute(cwd)) throw new Error('Expected a directory picker path')
        const directory = await realpath(cwd)
        if (!(await stat(directory)).isDirectory() || directory.length > 4096) throw new Error('Expected a project directory')
        guard()
        await projects.touchCanonical(directory)
      } else {
        await requireListed(cwd, guard)
        await projects.removeCanonical(cwd)
      }
      guard()
      return { cwd, saved: true }
    },
    async verifySelection(cwd: string, guard: () => void) {
      guard()
      if (!isAbsolute(cwd) || resolve(cwd) !== cwd || await realpath(cwd) !== cwd
        || !(await stat(cwd)).isDirectory()) throw new Error('Exact project directory unavailable')
      await requireListed(cwd, guard)
    }
  }
}
