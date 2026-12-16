import { readFile, stat } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { canonicalProjectCwd, type ProjectWorktreeObserver, type ProjectWorktreeRegistry } from './git'
import { settleJsonQueue, writeAtomicJson } from './atomic-json-file'
import type { ProjectMeta } from '../shared/types'

export function parseProjects(value: unknown): ProjectMeta[] {
  if (typeof value !== 'object' || value === null || Array.isArray(value)
    || !Array.isArray((value as { projects?: unknown }).projects)) {
    throw new Error('Invalid Oneiron projects file')
  }
  const projects: unknown[] = (value as { projects: unknown[] }).projects
  for (const project of projects) {
    if (typeof project !== 'object' || project === null || Array.isArray(project)) {
      throw new Error('Invalid Oneiron project record')
    }
    const record = project as Record<string, unknown>
    if (typeof record.cwd !== 'string' || record.cwd.length === 0 || typeof record.name !== 'string'
      || typeof record.addedAt !== 'number' || !Number.isFinite(record.addedAt)
      || typeof record.lastUsedAt !== 'number' || !Number.isFinite(record.lastUsedAt)) {
      throw new Error('Invalid Oneiron project record')
    }
  }
  return projects as ProjectMeta[]
}

const copyProjects = (records: ProjectMeta[]): ProjectMeta[] => records.map((project) => ({ ...project }))

/**
 * Persistent project list (workspaces the user has opened).
 * Stored in the supplied userData directory as projects.json.
 */
export class ProjectStore {
  private file: string
  private cache: ProjectMeta[] | null = null
  private loading: Promise<ProjectMeta[]> | undefined
  private mutations: Promise<void> = Promise.resolve()
  private reads = new Set<Promise<unknown>>()
  private ownerReads = new Map<string, Promise<{ cwd: string; registry: ProjectWorktreeRegistry }>>()
  private closed = false

  constructor(userData: string) {
    this.file = join(userData, 'projects.json')
  }

  private async readRecords(): Promise<ProjectMeta[]> {
    if (this.cache) return this.cache
    if (!this.loading) {
      this.loading = (async () => {
        let raw: string
        try {
          raw = await readFile(this.file, 'utf8')
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
          this.cache = []
          return this.cache
        }
        const records = parseProjects(JSON.parse(raw))
        this.cache = records
        return records
      })()
    }
    const loading = this.loading
    try { return await loading } finally {
      if (this.loading === loading) this.loading = undefined
    }
  }

  /** One committed membership snapshot per operation. Writes replace the array;
   * even a queued mutation retires the captured transaction. */
  async captureNativeProjects(assertCurrent: () => void) {
    const records = await this.read(() => this.readRecords())
    const mutations = this.mutations
    const guard = () => {
      assertCurrent()
      if (this.closed || this.cache !== records || this.mutations !== mutations) throw new Error('Native project membership retired')
    }
    guard()
    return { projects: copyProjects(records), guard }
  }

  list(): Promise<ProjectMeta[]> {
    return this.read(async () => copyProjects(await this.readRecords()))
  }

  /** Native startup keeps the exact registered cwd (including legacy worktree
   * records). Grouping would discard the worktree's own session bucket. */
  async lastAvailableCwd(): Promise<string | undefined> {
    const records = await this.list()
    records.sort((a, b) => b.lastUsedAt - a.lastUsedAt)
    for (const { cwd } of records) {
      try {
        if ((await stat(cwd)).isDirectory()) return cwd
      } catch (error) {
        if (!['ENOENT', 'ENOTDIR', 'EACCES'].includes((error as NodeJS.ErrnoException).code ?? '')) throw error
      }
    }
  }

  /** Add a workspace or update its usage timestamp without changing its order. */
  touch(cwd: string): Promise<ProjectMeta[]> {
    return this.mutate(() => this.touchRecord(cwd))
  }

  private async touchRecord(cwd: string): Promise<ProjectMeta[]> {
    const list = copyProjects(await this.readRecords())
    const now = Date.now()
    const existing = list.find((p) => p.cwd === cwd)
    if (existing) {
      existing.lastUsedAt = now
    } else {
      list.push({ cwd, name: basename(cwd) || cwd, addedAt: now, lastUsedAt: now })
    }
    await this.save(list)
    return copyProjects(list)
  }

  remove(cwd: string): Promise<ProjectMeta[]> {
    return this.mutate(async () => {
      const list = (await this.readRecords()).filter((p) => p.cwd !== cwd)
      await this.save(list)
      return copyProjects(list)
    })
  }

  /** Read-only projection: old worktree records stay untouched on disk. */
  listGrouped(observe?: ProjectWorktreeObserver): Promise<ProjectMeta[]> {
    return this.read(async () => {
      const records = copyProjects(await this.readRecords())
      const owners = await this.projectOwners(records, observe)
      return this.grouped(records, owners)
    })
  }

  private grouped(records: ProjectMeta[], owners: string[]) {
    const groups = new Map<string, { project: ProjectMeta; position: number; hasMain: boolean }>()
    records.forEach((record, index) => {
      const cwd = owners[index]
      const isMain = record.cwd === cwd
      const group = groups.get(cwd)
      if (!group) {
        groups.set(cwd, {
          project: { ...record, cwd, name: isMain ? record.name : (basename(cwd) || cwd) },
          position: index,
          hasMain: isMain
        })
      } else {
        if (isMain && !group.hasMain) {
          group.project.name = record.name
          group.position = index
          group.hasMain = true
        }
        group.project.addedAt = Math.min(group.project.addedAt, record.addedAt)
        group.project.lastUsedAt = Math.max(group.project.lastUsedAt, record.lastUsedAt)
      }
    })
    return [...groups.values()].sort((a, b) => a.position - b.position).map((group) => group.project)
  }

  private async projectOwner(cwd: string, observe?: ProjectWorktreeObserver): Promise<string> {
    let result = this.ownerReads.get(cwd)
    if (!result) {
      let facts!: { cwd: string; registry: ProjectWorktreeRegistry }
      result = canonicalProjectCwd(cwd, (owner, registry) => { facts = { cwd: owner, registry } })
        .then(() => facts)
      this.ownerReads.set(cwd, result)
      void result.then(() => this.ownerReads.delete(cwd), () => this.ownerReads.delete(cwd))
    }
    const facts = await result
    observe?.(facts.cwd, facts.registry)
    return facts.cwd
  }

  private projectOwners(records: ProjectMeta[], observe?: ProjectWorktreeObserver): Promise<string[]> {
    return Promise.all(records.map(({ cwd }) => this.projectOwner(cwd, observe)))
  }

  /** Serialize lookup + persistence so slow Git cannot replay older mutations. */
  private mutate<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Oneiron projects are closed'))
    const result = this.mutations.then(operation)
    this.mutations = settleJsonQueue(result)
    return result
  }

  private read<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Oneiron projects are closed'))
    const result = operation()
    this.reads.add(result)
    void result.then(() => this.reads.delete(result), () => this.reads.delete(result))
    return result
  }

  async touchCanonical(cwd: string): Promise<void> {
    await this.mutate(async () => {
      const owner = await this.projectOwner(cwd)
      const records = await this.readRecords()
      if (!records.some((project) => project.cwd === owner)) {
        const owners = await this.projectOwners(records)
        const aliasIndex = owners.indexOf(owner)
        if (aliasIndex >= 0) {
          // Retain a worktree-only historical project's visible position when
          // adding its canonical record; do not migrate the existing alias.
          const now = Date.now()
          const list = copyProjects(records)
          list.splice(aliasIndex, 0, { cwd: owner, name: basename(owner) || owner, addedAt: now, lastUsedAt: now })
          await this.save(list)
          return
        }
      }
      await this.touchRecord(owner)
    })
  }

  async removeCanonical(cwd: string): Promise<void> {
    await this.mutate(async () => {
      const owner = await this.projectOwner(cwd)
      const records = await this.readRecords()
      const owners = await this.projectOwners(records)
      // Explicit removal deletes list metadata only, including hidden aliases;
      // unresolvable old paths remain independent records, never guessed away.
      await this.save(records.filter((project, index) => project.cwd !== cwd && owners[index] !== owner))
    })
  }

  /** Resolve aliases before the write: a removed worktree no longer reports its owner. */
  changeDirectories<T>(operation: (projects: ProjectMeta[], registries: ReadonlyMap<string, ProjectWorktreeRegistry>,
    publish: (paths: ReadonlyMap<string, string | null>) => Promise<void>) => Promise<T>) {
    return this.mutate(async () => {
      const records = await this.readRecords()
      const registries = new Map<string, ProjectWorktreeRegistry>()
      const owners = await this.projectOwners(records, (cwd, registry) => registries.set(cwd, registry))
      const projects = this.grouped(copyProjects(records), owners)
      return operation(projects, registries, async paths => {
        const retained = new Set(owners.filter((_, i) => paths.get(records[i].cwd) !== null))
        const next: ProjectMeta[] = []
        for (const [i, row] of records.entries()) {
          const owner = owners[i]
          if (paths.get(owner) === null) continue
          let cwd = paths.get(row.cwd)
          if (cwd === null) {
            if (retained.has(owner)) continue
            // A legacy project may have had only the linked checkout registered.
            retained.add(owner)
            cwd = owner
          }
          next.push(cwd ? { ...row, cwd, name: basename(cwd) } : row)
        }
        if (next.length !== records.length || next.some((row, i) => row !== records[i])) await this.save(next)
      })
    })
  }

  private async save(list: ProjectMeta[]): Promise<void> {
    await writeAtomicJson(this.file, { projects: list })
    this.cache = list
  }

  /** Stop admission and wait for actual accepted reads, lookups and writes. */
  async shutdown(): Promise<void> {
    this.closed = true
    await Promise.allSettled([this.mutations, ...this.reads])
    await this.mutations
  }
}
