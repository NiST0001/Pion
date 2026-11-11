import { mkdir, open, rename, unlink } from 'node:fs/promises'
import { dirname } from 'node:path'
import { randomUUID } from 'node:crypto'
import { isThemeId, type ThemeId } from '../shared/theme'

export function assertThemeSettingsOwner(event: Electron.IpcMainInvokeEvent, ownerId: number | undefined): void {
  if (event.sender.id !== ownerId || event.senderFrame !== event.sender.mainFrame) {
    throw new Error('只允许所属主窗口操作主题设置')
  }
}

/** Separate from both Chromium cache and application files replaced by installs.
 * Older application versions cannot erase this key when saving other settings. */
export class ThemeSettingsStore {
  private writes: Promise<unknown> = Promise.resolve()
  private readonly pending = new Set<Promise<unknown>>()
  private readonly reads = new Set<{ timedOut: boolean; actual: Promise<void> }>()
  private unknown = false
  private shutdownPromise: Promise<void> | undefined
  constructor(private readonly path: () => string) {}

  private assertAvailable(): void {
    if (this.unknown || [...this.reads].some((read) => read.timedOut)) throw new Error('主题设置操作尚未收口或状态未知')
  }

  private track<T>(operation: Promise<T>): Promise<T> {
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }

  shutdown(): Promise<void> {
    if (!this.shutdownPromise) {
      this.shutdownPromise = Promise.resolve().then(async () => {
        while (this.pending.size) await Promise.allSettled([...this.pending])
        if (this.unknown) throw new Error('主题设置文件收口状态未知')
      })
    }
    return this.shutdownPromise
  }

  get(): Promise<ThemeId | null> {
    if (this.shutdownPromise) return Promise.reject(new Error('主题设置正在关闭'))
    try { this.assertAvailable() } catch (error) { return Promise.reject(error) }
    const previousWrites = this.writes
    let resolve!: (value: ThemeId | null) => void
    let reject!: (error: unknown) => void
    const result = new Promise<ThemeId | null>((done, fail) => { resolve = done; reject = fail })
    // Register before invoking the path provider or filesystem, including synchronous re-entry.
    const receipt = { timedOut: false, actual: Promise.resolve() }
    receipt.actual = this.track(Promise.resolve().then(async () => {
      let signal: AbortSignal | undefined
      let onAbort: (() => void) | undefined
      try {
        await previousWrites.catch(() => undefined)
        this.assertAvailable()
        const path = this.path()
        signal = AbortSignal.timeout(5000)
        onAbort = () => {
          receipt.timedOut = true
          reject(Object.assign(new Error('The operation was aborted', { cause: signal?.reason }), { name: 'AbortError', code: 'ABORT_ERR' }))
        }
        if (signal.aborted) onAbort()
        else signal.addEventListener('abort', onAbort, { once: true })
        let file
        try {
          file = await open(path, 'r')
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === 'ENOENT') { resolve(null); return }
          throw error
        }
        let value: unknown
        try {
          value = JSON.parse(await file.readFile({ encoding: 'utf8', signal }))
        } finally {
          try { await file.close() } catch (error) { this.unknown = true; throw error }
        }
        this.assertAvailable()
        if (!isThemeId(value)) throw new Error('主题配置无效')
        resolve(value)
      } catch (error) {
        reject(error)
      } finally {
        if (signal && onAbort) signal.removeEventListener('abort', onAbort)
        this.reads.delete(receipt)
      }
    }))
    this.reads.add(receipt)
    return result
  }

  set(value: unknown): Promise<ThemeId> {
    if (!isThemeId(value)) throw new Error('主题参数无效')
    if (this.shutdownPromise) return Promise.reject(new Error('主题设置正在关闭'))
    try { this.assertAvailable() } catch (error) { return Promise.reject(error) }
    const previousReads = [...this.reads].map((read) => read.actual)
    const write = this.writes.catch(() => undefined).then(async () => {
      await Promise.allSettled(previousReads)
      this.assertAvailable()
      const path = this.path()
      const temporary = `${path}.${randomUUID()}.tmp`
      await mkdir(dirname(path), { recursive: true })
      const file = await open(temporary, 'wx', 0o600)
      let closed = false
      try {
        try {
          await file.writeFile(`${JSON.stringify(value)}\n`, { encoding: 'utf8' })
        } finally {
          try { await file.close(); closed = true } catch (error) {
            this.unknown = true
            throw new Error(`主题暂存文件关闭状态未知：${temporary}`, { cause: error })
          }
        }
      } catch (error) {
        if (closed) {
          try { await unlink(temporary) } catch (cleanupError) {
            this.unknown = true
            throw new Error(`主题暂存文件清理状态未知：${temporary}`, { cause: cleanupError })
          }
        }
        throw error
      }
      try {
        await rename(temporary, path)
      } catch (error) {
        this.unknown = true
        throw new Error(`主题提交状态未知，暂存路径：${temporary}`, { cause: error })
      }
      return value
    })
    this.writes = this.track(write)
    return write
  }
}
