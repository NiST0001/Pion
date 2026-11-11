import { mkdir, open, rename, unlink } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { DEFAULT_QUESTION_SETTINGS, QUESTION_SETTINGS_MAX_BYTES, validateQuestionSettings, type QuestionSettings } from '../shared/question-settings'

export function questionSettingsFilePath(userData: string): string { return join(userData, 'pion-questions.json') }
export function assertQuestionSettingsOwner(event: Electron.IpcMainInvokeEvent, ownerId: number | undefined): void {
  if (event.sender.id !== ownerId || event.senderFrame !== event.sender.mainFrame || event.sender.isDestroyed()) {
    throw new Error('只允许所属主窗口操作 AI 提问设置')
  }
}

/** Deadlines stop waiting, not disk operations. Actual pending retains its slot. */
export class QuestionSettingsStore {
  private reading: Promise<QuestionSettings> | undefined
  private revision = {}
  private readingRevision = this.revision
  private writing = false
  private readonly pending = new Set<Promise<unknown>>()
  private closing: Promise<void> | undefined
  private unknown: { error: unknown } | undefined
  constructor(private readonly path: () => string) {}

  private track<T>(operation: Promise<T>): Promise<T> {
    this.pending.add(operation)
    const clear = () => { this.pending.delete(operation) }
    void operation.then(clear, clear)
    return operation
  }

  private startTracked<T>(start: () => Promise<T>, registered?: (operation: Promise<T>) => void): Promise<T> {
    let resolve!: (value: T | PromiseLike<T>) => void
    let reject!: (error: unknown) => void
    const operation = this.track(new Promise<T>((ok, fail) => { resolve = ok; reject = fail }))
    registered?.(operation)
    try { resolve(start()) } catch (error) { reject(error) }
    return operation
  }

  private failUnknown(error: unknown): never {
    this.unknown ??= { error }
    throw error
  }

  private assertKnown(): void {
    if (this.unknown) throw this.unknown.error
  }

  shutdown(): Promise<void> {
    if (!this.closing) {
      this.closing = (async () => {
        while (this.pending.size) await Promise.allSettled([...this.pending])
        this.assertKnown()
      })()
    }
    return this.closing
  }

  private wait<T>(operation: Promise<T>, onTimeout: () => void = () => undefined, timeoutMs = 5000): Promise<T> {
    let timer: ReturnType<typeof setTimeout>
    return Promise.race([operation, new Promise<never>((_, reject) => {
      timer = setTimeout(() => { onTimeout(); reject(new Error('AI 提问设置操作超时，请稍后重新打开设置')) }, timeoutMs)
    })]).finally(() => clearTimeout(timer))
  }

  get(): Promise<QuestionSettings> {
    if (this.closing) return Promise.reject(new Error('AI 提问设置正在关闭'))
    if (this.unknown) return Promise.reject(this.unknown.error)
    return this.startTracked(() => this.readBefore(performance.now() + 5000))
  }

  private readBefore(deadline: number): Promise<QuestionSettings> {
    if (this.unknown) return Promise.reject(this.unknown.error)
    const remaining = deadline - performance.now()
    if (remaining <= 0) return Promise.reject(new Error('AI 提问设置操作超时，请稍后重新打开设置'))
    if (!this.reading) {
      this.readingRevision = this.revision
      this.startTracked(async () => {
        const path = this.path()
        let file
        try {
          file = await open(path, 'r')
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === 'ENOENT') return { ...DEFAULT_QUESTION_SETTINGS }
          throw error
        }
        let primary: { error: unknown } | undefined
        try {
          const buffer = Buffer.alloc(QUESTION_SETTINGS_MAX_BYTES + 1)
          let length = 0
          while (length < buffer.length) {
            const { bytesRead } = await file.read(buffer, length, buffer.length - length, length)
            if (!bytesRead) break
            length += bytesRead
          }
          if (length > QUESTION_SETTINGS_MAX_BYTES) throw new Error('AI 提问设置文件过大')
          return validateQuestionSettings(JSON.parse(buffer.subarray(0, length).toString('utf8')))
        } catch (error) {
          primary = { error }
          throw error
        } finally {
          try { await file.close() } catch (error) {
            this.failUnknown(primary ? new AggregateError([primary.error, error], 'AI 提问设置读取及关闭失败') : error)
          }
        }
      }, (pending) => {
        this.reading = pending
        const clear = () => { if (this.reading === pending) this.reading = undefined }
        void pending.then(clear, clear)
      })
    }
    const reading = this.reading
    if (!reading) throw new Error('AI 提问设置读取未登记')
    const revision = this.readingRevision
    return this.wait(reading, undefined, remaining).then((value) => {
      this.assertKnown()
      if (performance.now() >= deadline) throw new Error('AI 提问设置操作超时，请稍后重新打开设置')
      return revision === this.revision ? { ...value } : this.readBefore(deadline)
    })
  }

  set(value: unknown, assertCurrent: () => void = () => undefined): Promise<QuestionSettings> {
    if (this.closing) return Promise.reject(new Error('AI 提问设置正在关闭'))
    if (this.unknown) return Promise.reject(this.unknown.error)
    if (this.writing) return Promise.reject(new Error('AI 提问设置仍在保存，请稍后重试'))
    this.writing = true
    let expired = false
    const deadline = performance.now() + 5000
    const operation = this.startTracked(async () => {
      const settings = validateQuestionSettings(value)
      const path = this.path()
      const temporary = `${path}.${randomUUID()}.tmp`
      const current = () => {
        this.assertKnown()
        if (expired || performance.now() >= deadline) throw new Error('AI 提问设置保存已超时')
        assertCurrent()
      }
      let ownsTemporary = false
      let preserveTemporary = false
      let primary: { error: unknown } | undefined
      try {
        current()
        await mkdir(dirname(path), { recursive: true })
        current()
        const file = await open(temporary, 'wx', 0o600)
        ownsTemporary = true
        let writeFailure: { error: unknown } | undefined
        try {
          current()
          await file.writeFile(`${JSON.stringify(settings)}\n`, 'utf8')
        } catch (error) {
          writeFailure = { error }
          throw error
        } finally {
          try { await file.close() } catch (error) {
            preserveTemporary = true
            const errors = writeFailure ? [writeFailure.error, error] : [error]
            this.failUnknown(new AggregateError(errors, `AI 提问设置暂存文件关闭状态未知，恢复路径：${temporary}`))
          }
        }
        current()
        try { await rename(temporary, path) } catch (error) {
          preserveTemporary = true
          this.failUnknown(new Error(`AI 提问设置发布状态未知，恢复路径：${temporary}`, { cause: error }))
        }
        ownsTemporary = false
        this.revision = {}
        this.assertKnown()
        if (performance.now() >= deadline) throw new Error('AI 提问设置已保存但等待超时，请重新读取')
        return { ...settings }
      } catch (error) {
        primary = { error }
        throw error
      } finally {
        if (ownsTemporary && !preserveTemporary) {
          try { await unlink(temporary) } catch (error) {
            if ((error as NodeJS.ErrnoException | null | undefined)?.code !== 'ENOENT') {
              this.failUnknown(primary ? new AggregateError([primary.error, error], `AI 提问设置操作及暂存清理失败，恢复路径：${temporary}`) : error)
            }
          }
        }
      }
    })
    void operation.then(() => { this.writing = false }, () => { this.writing = false })
    return this.wait(operation, () => { expired = true })
  }
}
