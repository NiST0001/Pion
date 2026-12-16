import { isAbsolute } from 'node:path'
import { validateNativeConversationParams } from './native-conversation'

export function validateProjectMutation(value: unknown): { cwd: string } {
  const p = value as { cwd?: unknown } | null
  if (!p || typeof p !== 'object' || Object.keys(p).length !== 1 || !Object.hasOwn(p, 'cwd')
    || typeof p.cwd !== 'string' || !isAbsolute(p.cwd) || p.cwd.includes('\0')) {
    throw new Error('Invalid project picker path')
  }
  return { cwd: p.cwd }
}

/** null selects the project itself; a branch requires the exact local ref. */
export interface ProjectTarget {
  projectCwd: string
  cwd: string
  branch: string | null
}
export interface ProjectRename extends ProjectTarget { name: string }
export type ProjectDelete = (ProjectTarget & { confirmed: false })
  | { confirmed: true; reviewId: string; selected: number[] }

function validTarget(p: ProjectTarget): boolean {
  return typeof p.projectCwd === 'string' && isAbsolute(p.projectCwd) && !p.projectCwd.includes('\0')
    && typeof p.cwd === 'string' && isAbsolute(p.cwd) && !p.cwd.includes('\0')
    && (p.branch === null ? p.cwd === p.projectCwd : typeof p.branch === 'string' && !!p.branch && !p.branch.includes('\0'))
}

export function validateProjectDelete(value: unknown): ProjectDelete {
  const p = value as ProjectDelete
  if (p && typeof p === 'object') {
    if (p.confirmed === false && Object.keys(p).length === 4 && validTarget(p) && (p.branch === null || p.cwd !== p.projectCwd)) return p
    if (p.confirmed === true && Object.keys(p).length === 3 && typeof p.reviewId === 'string' && p.reviewId
      && Array.isArray(p.selected) && p.selected.length && p.selected.every(i => Number.isSafeInteger(i) && i >= 0)) return p
  }
  throw new Error('Invalid project deletion')
}

export function validateProjectRename(value: unknown): ProjectRename {
  const p = value as ProjectRename
  if (!p || typeof p !== 'object' || Object.keys(p).length !== 4 || !validTarget(p)
    || typeof p.name !== 'string' || !p.name.trim() || p.name !== p.name.trim()
    || /[\\\x00-\x1f\x7f]/.test(p.name) || (p.branch === null && p.name.includes('/'))
    || p.name.split('/').some(part => ['', '.', '..', '.git'].includes(part.toLowerCase()))) {
    throw new Error('Invalid project rename')
  }
  return p
}

export function validateProjectSelection(value: unknown) {
  const p = validateNativeConversationParams('conversation.select', value)
  if (p.viewEpoch === undefined || !isAbsolute(p.target.cwd) || p.target.sessionPath !== null || p.target.sessionId !== null) {
    throw new Error('Project picker requires a new draft target')
  }
  return p
}
