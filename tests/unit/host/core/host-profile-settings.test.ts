import { join, parse } from 'node:path'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createProfileSettings } from '../../../../src/host/profile-settings'
import { AppSettings } from '../../../../src/main/app-settings'
import { ThemeSettingsStore } from '../../../../src/main/theme-settings'
import { SubagentSettingsStore } from '../../../../src/main/subagent-settings'
import { QuestionSettingsStore } from '../../../../src/main/question-settings'
import { SessionOrganizationStore } from '../../../../src/main/session-organization'

vi.mock('electron', () => { throw new Error('profile settings must not load Electron at runtime') })
const fs = vi.hoisted(() => {
  const missing = (..._args: unknown[]) => Promise.reject(Object.assign(new Error('missing'), { code: 'ENOENT' }))
  const unexpected = (..._args: unknown[]) => { throw new Error('unexpected filesystem operation') }
  return {
    readFile: vi.fn(missing), open: vi.fn(missing), mkdir: vi.fn(unexpected),
    rename: vi.fn(unexpected), unlink: vi.fn(unexpected), writeFile: vi.fn(unexpected)
  }
})
vi.mock('node:fs/promises', () => fs)

const root = join(parse(process.cwd()).root, 'pion-profile-fixture')
const otherRoot = join(parse(process.cwd()).root, 'pion-other-profile-fixture')

beforeEach(() => {
  for (const mock of Object.values(fs)) mock.mockClear()
  fs.open.mockReset().mockImplementation((..._args: unknown[]) => Promise.reject(Object.assign(new Error('missing'), { code: 'ENOENT' })))
})

describe('profile settings assembly', () => {
  it('creates independent actual stores without implicit filesystem access', () => {
    const first = createProfileSettings(root)
    const second = createProfileSettings(root)
    expect(first.appSettings).toBeInstanceOf(AppSettings)
    expect(first.themeSettings).toBeInstanceOf(ThemeSettingsStore)
    expect(first.subagentSettings).toBeInstanceOf(SubagentSettingsStore)
    expect(first.questionSettings).toBeInstanceOf(QuestionSettingsStore)
    expect(first.sessionOrganization).toBeInstanceOf(SessionOrganizationStore)
    for (const key of Object.keys(first) as (keyof typeof first)[]) expect(first[key]).not.toBe(second[key])
    for (const mock of Object.values(fs)) expect(mock).not.toHaveBeenCalled()
  })

  it('rejects invalid roots before any filesystem access', () => {
    for (const invalid of ['', '.', 'relative/profile', '\0', '/profile\0name', undefined, null]) {
      expect(() => createProfileSettings(invalid as unknown as string)).toThrow()
    }
    for (const mock of Object.values(fs)) expect(mock).not.toHaveBeenCalled()
  })

  it('retains each question store’s own real pending read slot', async () => {
    const first = createProfileSettings(root)
    const second = createProfileSettings(root)
    const rejects: ((error: Error) => void)[] = []
    fs.open.mockImplementation(() => new Promise<never>((_, reject) => { rejects.push(reject) }))
    const reads = [first.questionSettings.get(), first.questionSettings.get(), second.questionSettings.get()]
    // Each store admits its actual read through its own serial queue.
    await Promise.resolve()
    expect(fs.open).toHaveBeenCalledTimes(2)
    for (const reject of rejects) reject(Object.assign(new Error('missing'), { code: 'ENOENT' }))
    await Promise.all(reads)
    await Promise.all([first.questionSettings.shutdown(), second.questionSettings.shutdown()])
  })

  it('captures each profile path once and resolves store getters only on use', async () => {
    const first = createProfileSettings(root)
    const second = createProfileSettings(otherRoot)
    for (const mock of Object.values(fs)) expect(mock).not.toHaveBeenCalled()

    // Interleave two profiles and repeat the lazy getters after creating both.
    for (const [stores, profile, initial] of [
      [first, root, true], [second, otherRoot, true],
      [first, root, false], [second, otherRoot, false]
    ] as const) {
      const readStart = fs.readFile.mock.calls.length
      const openStart = fs.open.mock.calls.length
      await stores.appSettings.load()
      await stores.themeSettings.get()
      await stores.subagentSettings.get()
      await stores.questionSettings.get()
      await stores.sessionOrganization.get()
      // App settings load once; the other stores read on each explicit get.
      expect(fs.readFile.mock.calls.slice(readStart).map(([path]) => path)).toEqual([
        ...(initial ? [join(profile, 'pion-settings.json')] : []),
        join(profile, 'pion-theme.json'), join(profile, 'pion-subagents.json'),
        join(profile, 'pion-session-organization.json')
      ])
      expect(fs.open.mock.calls.slice(openStart).map(([path]) => path)).toEqual([
        join(profile, 'pion-questions.json')
      ])
    }
    for (const mock of [fs.mkdir, fs.rename, fs.unlink, fs.writeFile]) expect(mock).not.toHaveBeenCalled()
  })
})
