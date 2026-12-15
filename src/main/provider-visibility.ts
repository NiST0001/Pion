import { readFile } from 'node:fs/promises'
import { settleJsonQueue, writeAtomicJson } from './atomic-json-file'

function validProviderId(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}

export function parseDisabledProviders(value: unknown): Set<string> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('提供商显示设置无效')
  const record = value as Record<string, unknown>
  if (!Object.hasOwn(record, 'version') || !Object.hasOwn(record, 'disabledProviderIds') || record.version !== 1 ||
      !Array.isArray(record.disabledProviderIds) ||
      !record.disabledProviderIds.every(validProviderId)) {
    throw new Error('提供商显示设置无效')
  }
  return new Set(record.disabledProviderIds)
}

/** Oneiron-owned display preferences only: never modifies SDK models, credentials or sessions. */
export class ProviderVisibilityStore {
  private loaded = false
  private loadFailure: { error: unknown } | undefined
  private operations: Promise<void> = Promise.resolve()
  private closed = false
  private disabled = new Set<string>()
  private source: Record<string, unknown> = {}
  private revision = 0

  constructor(private readonly filePath: string) {}

  getRevision(): number { return this.revision }
  get disabledProviderIds(): readonly string[] { return [...this.disabled].sort() }

  /** An explicit read may retry a settled failure; writes remain blocked meanwhile. */
  load(): Promise<void> {
    return this.enqueue(() => {
      this.loaded = false
      return this.ensureLoaded(true)
    })
  }

  private async ensureLoaded(retry = false): Promise<void> {
    if (this.loaded) return
    if (this.loadFailure && !retry) throw this.loadFailure.error
    try {
      await this.readSettings()
      this.loaded = true
      this.loadFailure = undefined
    } catch (error) {
      this.loadFailure = { error }
      throw error
    }
  }

  private async readSettings(): Promise<void> {
    let raw: string
    try {
      raw = await readFile(this.filePath, 'utf8')
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      this.disabled = new Set()
      this.source = {}
      this.revision++
      return
    }
    const value = JSON.parse(raw)
    const next = parseDisabledProviders(value)
    this.source = value
    this.disabled = next
    this.revision++
  }

  async setEnabled(providerId: string, enabled: boolean, assertCurrent: () => void = () => undefined): Promise<void> {
    return this.setEnabledMany(new Map([[providerId, enabled]]), assertCurrent)
  }

  async setEnabledMany(changes: ReadonlyMap<string, boolean>, assertCurrent: () => void = () => undefined): Promise<void> {
    const entries = [...changes]
    for (const [id, visible] of entries) {
      if (!validProviderId(id) || typeof visible !== 'boolean') throw new Error('提供商显示参数无效')
    }
    await this.enqueue(async () => {
      assertCurrent()
      await this.ensureLoaded()
      assertCurrent()
      if (entries.every(([id, visible]) => this.disabled.has(id) === !visible)) return
      const next = new Set(this.disabled)
      for (const [id, visible] of entries) {
        if (visible) next.delete(id)
        else next.add(id)
      }
      await writeAtomicJson(this.filePath, { ...this.source, version: 1, disabledProviderIds: [...next].sort() }, assertCurrent)
      this.disabled = next
      this.revision++
    })
  }

  async filterModels<T extends { provider: string }>(models: T[]): Promise<T[]> {
    return this.enqueue(async () => {
      await this.ensureLoaded(true)
      return models.filter((model) => !this.disabled.has(model.provider))
    })
  }

  async projectProviders<T extends { id: string }>(providers: T[]): Promise<Array<T & { enabled: boolean }>> {
    return this.enqueue(async () => {
      await this.ensureLoaded(true)
      return providers.map((provider) => ({ ...provider, enabled: !this.disabled.has(provider.id) }))
    })
  }

  private enqueue<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Provider visibility settings are closed'))
    const result = this.operations.then(operation)
    this.operations = settleJsonQueue(result)
    return result
  }

  /** Close admission and wait for actual reads, writes and staging cleanup. */
  shutdown(): Promise<void> {
    this.closed = true
    return this.operations
  }
}
