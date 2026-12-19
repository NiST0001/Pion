import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { isAbsolute } from 'node:path'

type Root = { root: string; rootId: string }
type Change = Root & { path: string; parentId: string; leafId: string } & (
  { operation: 'unlink' } | { operation: 'replace'; temporary: string; content: string }
)
type Approval = {
  recheck?(): Promise<void>
  admit(stagedId: string): void
  cleanupUnconfirmed?(): void
}

/** The Git source owns this call through child/stdio close. No argv paths, shell,
 * PATH lookup or filesystem fallback. On refusal EOF asks the helper to clean up
 * its own temporary entry before releasing the retained directory handles. */
async function run(executable: string | undefined, request: Change | (Root & { operation: 'snapshot' }),
  approval?: Approval): Promise<string> {
  if (!executable || !isAbsolute(executable)) throw new Error('Git handle-relative filesystem helper unavailable')
  const input = JSON.stringify(request) + '\n'
  const child = spawn(executable, ['--git-fs-worker'], { stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true, env: {} })
  let failure: unknown
  const fail = (error: unknown) => { failure ??= error }
  child.on('error', fail)
  child.stdin.on('error', fail)
  const closed = new Promise<number | null>(resolve => child.once('close', code => resolve(code)))
  const inputClosed = new Promise<void>(resolve => child.stdin.once('close', resolve))
  const written = new Promise<void>(resolve => child.stdin.write(input, error => { if (error) fail(error); resolve() }))
  let ended: Promise<void> | undefined
  const finish = (reply = '') => {
    ended ??= new Promise<void>(resolve => child.stdin.end(reply, () => resolve()))
  }
  const hash = createHash('sha256')
  let ready = '', published = false
  if (!approval) finish()
  try {
    for await (const chunk of child.stdout) {
      if (!approval) { hash.update(chunk); continue }
      ready += chunk.toString('utf8')
      if (!ready.includes('\n')) continue
      const match = /^ready:(\d+:\d+)?\n$/.exec(ready)
      if (!match || published || Boolean(match[1]) !== (request.operation === 'replace')) throw new Error('Invalid Git helper receipt')
      await approval.recheck?.()
      if (failure) break
      approval.admit(match[1] ?? '')
      // No await between the captured owner/policy check and publication.
      published = true
      finish('publish\n')
    }
  } catch (error) { fail(error) }
  finish()
  const [code] = await Promise.all([closed, inputClosed, written, ended])
  if (code === 2 || (code === null && request.operation === 'replace')) approval?.cleanupUnconfirmed?.()
  // A missing executable must never be treated as a missing Git source (ENOENT).
  if (failure || code !== 0 || (approval && !published)) {
    throw new Error(`Git handle-relative filesystem operation failed${failure instanceof Error ? `: ${failure.message}` : ''}`, { cause: failure })
  }
  return hash.digest('hex')
}

export const gitDirectoryHash = (executable: string | undefined, root: string, rootId: string) =>
  run(executable, { operation: 'snapshot', root, rootId })

export const changeGitFile = (executable: string | undefined, request: Change, approval: Approval) =>
  run(executable, request, approval)
