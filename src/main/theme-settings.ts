import { readFile } from 'node:fs/promises'
import { isThemeId, type ThemeId } from '../shared/theme'
import { JsonSettingsStore, writeAtomicJson } from './atomic-json-file'

/** Separate from both Chromium cache and application files replaced by installs.
 * Older application versions cannot erase this key when saving other settings. */
export class ThemeSettingsStore extends JsonSettingsStore {
  constructor(private readonly path: () => string) { super('Theme') }

  private async read(path: string): Promise<ThemeId | null> {
    try {
      const value: unknown = JSON.parse(await readFile(path, 'utf8'))
      if (!isThemeId(value)) throw new Error('主题配置无效')
      return value
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null
      throw error
    }
  }

  get(): Promise<ThemeId | null> {
    return this.enqueue(() => this.read(this.path()))
  }

  set(value: unknown, assertCurrent: () => void = () => undefined): Promise<ThemeId> {
    if (!isThemeId(value)) throw new Error('主题参数无效')
    return this.enqueue(async () => {
      assertCurrent()
      const path = this.path()
      await this.read(path)
      await writeAtomicJson(path, value, assertCurrent)
      return value
    })
  }
}
