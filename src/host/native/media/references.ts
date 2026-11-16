import { randomUUID } from 'node:crypto'
import * as fs from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, parse, resolve } from 'node:path'
import { CommandRunner, type CommandChunk, type CommandResult, type CommandSpec } from '../../../main/command-runner'
import {
  isNativeReferencePath, NATIVE_REFERENCE_LIMITS as LIMITS, parseNativeReferenceParams,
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
type Stat = Awaited<ReturnType<NativeReferenceFiles['lstat']>>
const identity = (stat: Stat): string => `${stat.dev}:${stat.ino}`
const stamp = (stat: Stat): string => `${identity(stat)}:${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`

/** Filename candidates only. No contents, SDK, authentication, model or network.
 * React's buildReferenceMessage separately embeds selected file contents; this
 * service deliberately supplies no read/resolve receipt or equivalent promise.
 * Path identity checks are cooperative race detection, not an OS sandbox.
 */
export class NativeReferenceService {
  private retired = false
  private unknownClose = false
  private readonly pending = new Set<Promise<unknown>>()
  constructor(private readonly owner: object, private readonly runner: NativeReferenceRunner = new CommandRunner(),
    private readonly files: NativeReferenceFiles = localFiles) {
    if (!owner || typeof owner !== 'object') rejected()
  }
  private check(owner: object, guard: () => void): void {
    if (owner !== this.owner || this.retired || this.unknownClose || typeof guard !== 'function') rejected()
    guard()
    if (this.retired || this.unknownClose) rejected()
  }
  private async directories(path: string): Promise<string[]> {
    const parents: string[] = []
    for (let current = path; ; current = dirname(current)) {
      parents.unshift(current)
      if (current === parse(current).root) break
    }
    const result: string[] = []
    for (const parent of parents) {
      const before = await this.files.lstat(parent)
      if (!before.isDirectory() || before.isSymbolicLink() || await this.files.realpath(parent) !== parent) rejected()
      const after = await this.files.lstat(parent)
      if (!after.isDirectory() || after.isSymbolicLink() || identity(before) !== identity(after)) rejected()
      result.push(identity(after))
    }
    return result
  }
  private async candidate(cwd: string, relative: string): Promise<string | undefined> {
    const path = join(cwd, relative)
    // lstat each component before realpath; symbolic links are never opened.
    const parts = relative.split('/')
    let current = cwd
    const stamps: string[] = []
    for (let index = 0; index < parts.length; index++) {
      current = join(current, parts[index])
      let stat: Stat
      try { stat = await this.files.lstat(current) } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
        throw error
      }
      if (stat.isSymbolicLink() || (index === parts.length - 1 ? !stat.isFile() : !stat.isDirectory())) return undefined
      stamps.push(stamp(stat))
    }
    if (await this.files.realpath(path) !== path) rejected()
    return stamps.join('|')
  }
  list(owner: object, raw: unknown, guard: () => void): Promise<NativeReferenceResponse> {
    this.check(owner, guard)
    const params = parseNativeReferenceParams('references.list', raw)
    const { target, query, limit } = params
    if (!isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd
      || (target.sessionPath !== null && (!isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath))) rejected()
    // No queuing of stale searches. Hung processes retain the actual slot.
    if (this.pending.size) rejected()
    const operation = (async (): Promise<NativeReferenceResponse> => {
      const roots = await this.directories(target.cwd)
      this.check(owner, guard)
      // Project/worktree roots only; no upward Git discovery into another cwd.
      let metadata: Stat
      try { metadata = await this.files.lstat(join(target.cwd, '.git')) } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') unsupported()
        throw error
      }
      if (metadata.isSymbolicLink() || (!metadata.isDirectory() && !metadata.isFile())) unsupported()
      let output = ''
      let bytes = 0
      let result: CommandResult
      this.check(owner, guard)
      try {
        result = await this.runner.run(`native-references-${randomUUID()}`, {
          executable: 'git', args: ['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
            'ls-files', '--cached', '--others', '--exclude-standard', '-z'],
          cwd: target.cwd, timeoutMs: 15000,
          env: { GIT_DIR: undefined, GIT_WORK_TREE: undefined, GIT_INDEX_FILE: undefined, GIT_COMMON_DIR: undefined,
            GIT_CONFIG: undefined, GIT_CONFIG_COUNT: '0', GIT_CONFIG_PARAMETERS: undefined,
            GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null',
            GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0' }
        }, chunk => {
          bytes += Buffer.byteLength(chunk.text, 'utf8')
          if (bytes > LIMITS.outputBytes) throw new Error('Native reference output budget exceeded')
          if (chunk.stream === 'stdout') output += chunk.text
        })
      } catch {
        // A rejected injected runner gives no positive child/stdio receipt.
        this.unknownClose = true
        throw new Error('Native reference command closure unconfirmed')
      }
      if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
        this.unknownClose = true
        throw new Error('Native reference command closure unconfirmed')
      }
      this.check(owner, guard)
      if (JSON.stringify(await this.directories(target.cwd)) !== JSON.stringify(roots)) rejected()
      const afterMetadata = await this.files.lstat(join(target.cwd, '.git'))
      if (afterMetadata.isSymbolicLink() || stamp(afterMetadata) !== stamp(metadata)) rejected()
      if (result.timedOut || result.cancelled || bytes > LIMITS.outputBytes) rejected()
      if (result.spawnError || result.exitCode !== 0) unsupported()
      if (output && !output.endsWith('\0')) rejected()
      const paths = output ? output.slice(0, -1).split('\0') : []
      if (paths.length > LIMITS.paths) rejected()
      const entries: NativeReferenceResponse['entries'] = []
      const seen = new Set<string>()
      const selected: { path: string; stamp: string }[] = []
      let truncated = false
      const needle = query.toLowerCase()
      for (const path of paths) {
        if (!isNativeReferencePath(path) || seen.has(path) || !path.toLowerCase().includes(needle)) continue
        seen.add(path)
        this.check(owner, guard)
        const before = await this.candidate(target.cwd, path)
        if (before === undefined) continue
        if (entries.length === limit) { truncated = true; break }
        entries.push({ path, label: basename(path) })
        selected.push({ path, stamp: before })
      }
      for (const entry of selected) if (await this.candidate(target.cwd, entry.path) !== entry.stamp) rejected()
      if (JSON.stringify(await this.directories(target.cwd)) !== JSON.stringify(roots)) rejected()
      const finalMetadata = await this.files.lstat(join(target.cwd, '.git'))
      if (finalMetadata.isSymbolicLink() || stamp(finalMetadata) !== stamp(metadata)) rejected()
      this.check(owner, guard)
      return { target: { ...target }, query, entries, truncated }
    })()
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }
  retire(): void { this.retired = true }
  hasPending(): boolean { return this.pending.size > 0 || this.unknownClose }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    if (this.unknownClose) throw new Error('Native reference command closure unconfirmed')
  }
}
