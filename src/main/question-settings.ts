import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { DEFAULT_QUESTION_SETTINGS, validateQuestionSettings, type QuestionSettings } from '../shared/question-settings'
import { JsonSettingsStore, writeAtomicJson } from './atomic-json-file'

export function questionSettingsFilePath(userData: string): string { return join(userData, 'pion-questions.json') }

/** Serialize actual disk operations and share only the current read. */
export class QuestionSettingsStore extends JsonSettingsStore {
  private reading: Promise<QuestionSettings> | undefined
  private writing = false
  constructor(private readonly path: () => string) { super('Question') }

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
      assertCurrent()
      const previous = await this.read(path)
      assertCurrent()
      const next = { ...previous, ...settings }
      await writeAtomicJson(path, next, assertCurrent)
      return { ...next }
    })
    void operation.then(() => { this.writing = false }, () => { this.writing = false })
    return operation
  }
}
