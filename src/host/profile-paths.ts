import { isAbsolute, join } from 'node:path'

/** Describes only Oneiron-owned lightweight configuration paths. */
export interface ProfilePaths {
  readonly userData: string
  readonly appSettings: string
  readonly themeSettings: string
  readonly subagentSettings: string
  readonly questionSettings: string
  readonly sessionOrganization: string
}

/**
 * The host supplies the root explicitly. This is a lexical description using
 * node:path on the host platform; no filesystem access or realpath is involved.
 * Symlinks, actual opened paths, and SDK/CLI and worker roots require separate
 * wiring and verification. This establishes neither a sandbox nor a writer lock.
 */
export function describeProfilePaths(userData: string): ProfilePaths {
  if (typeof userData !== 'string' || userData.length === 0 || userData.includes('\0') || !isAbsolute(userData)) {
    throw new Error('userData must be a non-empty absolute path without NUL')
  }

  return {
    userData,
    appSettings: join(userData, 'pion-settings.json'),
    themeSettings: join(userData, 'pion-theme.json'),
    subagentSettings: join(userData, 'pion-subagents.json'),
    questionSettings: join(userData, 'pion-questions.json'),
    sessionOrganization: join(userData, 'pion-session-organization.json')
  }
}
