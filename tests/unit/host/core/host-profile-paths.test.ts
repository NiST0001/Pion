import { isAbsolute, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { describeProfilePaths } from '../../../../src/host/profile-paths'

const filenames = {
  appSettings: 'pion-settings.json',
  themeSettings: 'pion-theme.json',
  subagentSettings: 'pion-subagents.json',
  questionSettings: 'pion-questions.json',
  sessionOrganization: 'pion-session-organization.json'
} as const

describe('host profile path descriptions', () => {
  it('requires an explicit non-empty absolute host path without NUL', () => {
    for (const root of ['', '.', 'relative/profile', 'C:relative', ' ', '\0', '/profile\0name']) {
      expect(() => describeProfilePaths(root)).toThrow()
    }
    expect(() => describeProfilePaths(undefined as unknown as string)).toThrow()
    expect(() => describeProfilePaths(null as unknown as string)).toThrow()
  })

  it('classifies Linux and Windows spellings according to the running host', () => {
    const roots = [
      '/profile', '/profile/../other//', '/路径/ a /',
      'C:\\Profiles\\test', 'C:/Profiles/test/../other/',
      '\\\\server\\share\\profile', '\\rooted\\profile', 'C:profile'
    ]
    for (const root of roots) {
      if (!isAbsolute(root)) {
        expect(() => describeProfilePaths(root)).toThrow()
        continue
      }
      const actual = describeProfilePaths(root)
      expect(actual).toEqual({
        userData: root,
        appSettings: join(root, filenames.appSettings),
        themeSettings: join(root, filenames.themeSettings),
        subagentSettings: join(root, filenames.subagentSettings),
        questionSettings: join(root, filenames.questionSettings),
        sessionOrganization: join(root, filenames.sessionOrganization)
      })
    }
  })

  it('keeps special path components literal and follows node:path join', () => {
    for (const name of ['~', '$HOME', ' leading and trailing ', 'CON', 'name:stream', 'a\\b']) {
      const root = join(process.platform === 'win32' ? 'C:\\' : '/', name)
      const paths = describeProfilePaths(root)
      expect(paths.userData).toBe(root)
      expect(paths.appSettings).toBe(join(root, 'pion-settings.json'))
    }
  })
})
