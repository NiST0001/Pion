import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { DEFAULT_QUESTION_SETTINGS, validateQuestionSettings, type QuestionSettings } from '../shared/question-settings'
import { settleJsonQueue, writeAtomicJson } from './atomic-json-file'

export function questionSettingsFilePath(userData: string): string { return join(userData, 'pion-questions.json') }

/** Serialize actual disk operations and share only the current read. */
export class QuestionSettingsStore {
  private reading: Promise<QuestionSettings> | undefined
  private writing = false
  private operations: Promise<void> = Promise.resolve()
  private closed = false
  constructor(private readonly path: () => string) {}

  private async read(path: string): Promise<QuestionSettings> {
    let raw: string
    try { raw = await readFile(path, 'utf8') }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return { ...DEFAULT_QUESTION_SETTINGS }
      throw error
    }
    const value = JSON.parse(raw)
    return { ...value, ...validateQuestionSettings(value) }
  }

  get(): Promise<QuestionSettings> {
    if (this.closed) return Promise.reject(new Error('Question settings are closed'))
    // A read accepted after a save observes that save, not an older shared read.
    if (this.writing) return this.enqueue(() => this.read(this.path()))
    if (!this.reading) {
      const pending = this.enqueue(() => this.read(this.path()))
      this.reading = pending
      const clear = () => { if (this.reading === pending) this.reading = undefined }
      void pending.then(clear, clear)
    }
    return this.reading.then((value) => ({ ...value }))
  }

  set(value: unknown, assertCurrent: () => void = () => undefined): Promise<QuestionSettings> {
    const settings = validateQuestionSettings(value)
    if (this.closed) return Promise.reject(new Error('Question settings are closed'))
    if (this.writing) return Promise.reject(new Error('AI 提问设置仍在保存，请稍后重试'))
    this.writing = true
    const operation = this.enqueue(async () => {
      const path = this.path()
      const current = assertCurrent
      current()
      const previous = await this.read(path)
      current()
      const next = { ...previous, ...settings }
      await writeAtomicJson(path, next, current)
      return { ...next }
    })
    void operation.then(() => { this.writing = false }, () => { this.writing = false })
    return operation
  }

  private enqueue<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Question settings are closed'))
    const result = this.operations.then(operation)
    this.operations = settleJsonQueue(result)
    return result
  }

  /** Close admission and drain actual FS operations. */
  shutdown(): Promise<void> {
    this.closed = true
    return this.operations
  }
}
