import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { DEFAULT_SUBAGENT_SETTINGS, validateSubagentSettings, type SubagentSettings } from '../shared/subagents'
import { JsonSettingsStore, writeAtomicJson } from './atomic-json-file'

export function subagentSettingsFilePath(userData: string): string {
  return join(userData, 'pion-subagents.json')
}

/** Serialize reads with atomic replacement so later batches observe accepted saves. */
export class SubagentSettingsStore extends JsonSettingsStore {
  constructor(private readonly path: () => string) { super('Subagent') }

  private async read(path: string): Promise<SubagentSettings> {
    let raw: string
    try { raw = await readFile(path, 'utf8') }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return validateSubagentSettings(DEFAULT_SUBAGENT_SETTINGS)
      throw error
    }
    const value = JSON.parse(raw)
    return { ...value, ...validateSubagentSettings(value) }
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
      const settings = { ...current, ...validateSubagentSettings(merge(current)) }
      await writeAtomicJson(path, settings, assertCurrent)
      return settings
    })
  }
}
