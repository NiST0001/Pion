import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { DEFAULT_SUBAGENT_SETTINGS, validateSubagentSettings, type SubagentSettings } from '../shared/subagents'
import { settleJsonQueue, writeAtomicJson } from './atomic-json-file'

export function subagentSettingsFilePath(userData: string): string {
  return join(userData, 'pion-subagents.json')
}

export function assertSubagentSettingsOwner(event: Electron.IpcMainInvokeEvent, ownerId: number | undefined): void {
  if (event.sender.id !== ownerId || event.senderFrame !== event.sender.mainFrame) {
    throw new Error('只允许所属主窗口操作子代理设置')
  }
}

/** Serialize reads with atomic replacement so later batches observe accepted saves. */
export class SubagentSettingsStore {
  private operations: Promise<void> = Promise.resolve()
  private closed = false
  constructor(private readonly path: () => string) {}

  private async read(path: string): Promise<SubagentSettings> {
    let raw: string
    try { raw = await readFile(path, 'utf8') }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return validateSubagentSettings(DEFAULT_SUBAGENT_SETTINGS)
      throw error
    }
    return validateSubagentSettings(JSON.parse(raw))
  }

  get(): Promise<SubagentSettings> {
    return this.enqueue(() => this.read(this.path()))
  }

  set(value: unknown, assertCurrent: () => void = () => undefined): Promise<SubagentSettings> {
    // Capture nested identities before waiting for any earlier operation.
    const settings = validateSubagentSettings(value)
    return this.update(() => settings, assertCurrent)
  }

  /** Merge at the actual store slot so independent field groups never clobber each other. */
  update(merge: (current: SubagentSettings) => SubagentSettings, assertCurrent: () => void): Promise<SubagentSettings> {
    return this.enqueue(async () => {
      assertCurrent()
      const path = this.path()
      // Ordinary save requires a valid source; only a missing file initializes defaults.
      const current = await this.read(path)
      assertCurrent()
      const settings = validateSubagentSettings(merge(current))
      await writeAtomicJson(path, settings, assertCurrent)
      assertCurrent()
      return validateSubagentSettings(settings)
    })
  }

  private enqueue<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Subagent settings are closed'))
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
