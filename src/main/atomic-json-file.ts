import { randomUUID } from 'node:crypto'
import { link, mkdir, open, rename, unlink } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'

/** Ordinary settled failures permit retry; explicit resource-owner uncertainty retains isolation. */
export function settleJsonQueue(operation: Promise<unknown>): Promise<void> {
  const tail = operation.then(() => undefined, (error: unknown) => {
    if (error && (error as { closeUnknown?: unknown }).closeUnknown === true) throw error
  })
  void tail.catch(() => undefined)
  return tail
}

/** Positive no-publish outcome: staged FD closed and cleanup completed. */
export class AtomicJsonPrecommitError extends Error {
  constructor(cause: unknown) { super('JSON publication retired before commit', { cause }) }
}

/** Publish a complete, closed sibling file; callers commit their cache afterwards. */
export async function writeAtomicJson(file: string, value: unknown, beforePublish?: () => void, noReplace = false): Promise<void> {
  const json = `${JSON.stringify(value, null, 2)}\n`
  const directory = dirname(file)
  await mkdir(directory, { recursive: true })
  const temporary = join(directory, `.${basename(file)}.tmp-${randomUUID()}`)
  const handle = await open(temporary, 'wx', 0o600)
  let closed = false
  try {
    try {
      await handle.writeFile(json, 'utf8')
      await handle.sync()
    } finally {
      // Wait for the actual close; a failed close retains its private staging file.
      await handle.close()
      closed = true
    }
    try { beforePublish?.() } catch (error) { throw new AtomicJsonPrecommitError(error) }
    if (noReplace) {
      await link(temporary, file)
      await unlink(temporary)
    } else await rename(temporary, file)
  } catch (error) {
    if (closed) {
      try { await unlink(temporary) } catch (cleanupError) {
        const failure = new AggregateError([error, cleanupError], `JSON staging cleanup failed: ${temporary}`, { cause: error })
        if ([error, cleanupError].some((cause) => cause && (cause as { closeUnknown?: unknown }).closeUnknown === true)) {
          Object.assign(failure, { closeUnknown: true })
        }
        throw failure
      }
    }
    throw error
  }
}
