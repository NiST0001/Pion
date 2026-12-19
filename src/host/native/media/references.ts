import { gitExecutable } from '../../../main/external-tools'
import { randomUUID } from 'node:crypto'
import * as fs from 'node:fs/promises'
import { basename, isAbsolute, join, resolve } from 'node:path'
import type { CommandChunk, CommandResult, CommandSpec } from '../../../main/command-runner'
import { NativeSystemHelperRunner } from '../system/helper-runner'
import {
  isNativeReferencePath, validateNativeReferenceParams,
  type NativeReferenceResponse
} from '../../../shared/desktop-protocol/native-references'

export interface NativeReferenceFiles {
  realpath(path: string): Promise<string>
  lstat(path: string): Promise<{
    dev: bigint; ino: bigint; size: bigint; mtimeNs: bigint; ctimeNs: bigint
    isDirectory(): boolean; isFile(): boolean; isSymbolicLink(): boolean
  }>
}
export interface NativeReferenceRunner {
  run(id: string, spec: CommandSpec, onChunk: (chunk: CommandChunk) => void): Promise<CommandResult>
}
const localFiles: NativeReferenceFiles = {
  realpath: path => fs.realpath(path), lstat: path => fs.lstat(path, { bigint: true })
}
function rejected(): never { throw new Error('Native reference listing rejected') }
function unsupported(): never {
  throw Object.assign(new Error('Native references unsupported: local Git project required'), { code: 'unsupported' })
}

/** Filename candidates only. No contents, SDK, authentication, model or network.
 * React's buildReferenceMessage separately embeds selected file contents; this
 * service deliberately supplies no read/resolve receipt or equivalent promise.
 */
export class NativeReferenceService {
  private retired = false
  private readonly pending = new Set<Promise<unknown>>()
  constructor(private readonly owner: object, private readonly runner: NativeReferenceRunner = new NativeSystemHelperRunner(),
    private readonly files: NativeReferenceFiles = localFiles) {
    if (!owner || typeof owner !== 'object') rejected()
  }
  private check(owner: object, guard: () => void): void {
    if (owner !== this.owner || this.retired || typeof guard !== 'function') rejected()
    guard()
    if (this.retired) rejected()
  }
  private async candidate(cwd: string, relative: string): Promise<boolean> {
    try { return (await this.files.lstat(await this.files.realpath(join(cwd, relative)))).isFile() }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return false
      throw error
    }
  }
  list(owner: object, input: unknown, guard: () => void): Promise<NativeReferenceResponse> {
    this.check(owner, guard)
    const params = validateNativeReferenceParams('references.list', input)
    const { target, query, limit } = params
    if (!isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd
      || (target.sessionPath !== null && (!isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath))) rejected()
    // No queuing of stale searches. Hung processes retain the actual slot.
    const operation = (async (): Promise<NativeReferenceResponse> => {
      this.check(owner, guard)
      let output = ''
      let result: CommandResult
      this.check(owner, guard)
      try {
        result = await this.runner.run(`native-references-${randomUUID()}`, {
          executable: gitExecutable(), args: ['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
            'ls-files', '--cached', '--others', '--exclude-standard', '-z'],
          cwd: target.cwd,
          env: { GIT_DIR: undefined, GIT_WORK_TREE: undefined, GIT_INDEX_FILE: undefined, GIT_COMMON_DIR: undefined,
            GIT_CONFIG: undefined, GIT_CONFIG_COUNT: '0', GIT_CONFIG_PARAMETERS: undefined,
            GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null',
            GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0' }
        }, chunk => {
          if (chunk.stream === 'stdout') output += chunk.text
        })
      } catch {
        throw new Error('Native reference command failed')
      }
      if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
        throw new Error('Native reference command closure unconfirmed')
      }
      this.check(owner, guard)
      if (result.timedOut || result.cancelled) rejected()
      if (result.spawnError || result.exitCode !== 0) unsupported()
      if (output && !output.endsWith('\0')) rejected()
      const paths = output ? output.slice(0, -1).split('\0') : []
      const entries: NativeReferenceResponse['entries'] = []
      const seen = new Set<string>()
      let truncated = false
      const needle = query.toLowerCase()
      for (const path of paths) {
        if (!isNativeReferencePath(path) || seen.has(path) || !path.toLowerCase().includes(needle)) continue
        seen.add(path)
        this.check(owner, guard)
        if (!await this.candidate(target.cwd, path)) continue
        if (entries.length === limit) { truncated = true; break }
        entries.push({ path, label: basename(path) })
      }
      this.check(owner, guard)
      return { target: { ...target }, query, entries, truncated }
    })()
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }
  retire(): void { this.retired = true }
  hasPending(): boolean { return this.pending.size > 0 }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
  }
}
