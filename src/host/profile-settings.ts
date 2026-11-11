import { AppSettings } from '../main/app-settings'
import { ThemeSettingsStore } from '../main/theme-settings'
import { SubagentSettingsStore } from '../main/subagent-settings'
import { QuestionSettingsStore } from '../main/question-settings'
import { SessionOrganizationStore } from '../main/session-organization'
import { describeProfilePaths } from './profile-paths'

/** Pure assembly only. Before use, the caller must establish exclusive profile
 * writer admission and retain it through every store's actual pending work.
 * Lexical paths do not prove filesystem identity, and this is not a shutdown API. */
export function createProfileSettings(userData: string) {
  const { appSettings, themeSettings, subagentSettings, questionSettings, sessionOrganization } = describeProfilePaths(userData)
  return {
    appSettings: new AppSettings(appSettings),
    themeSettings: new ThemeSettingsStore(() => themeSettings),
    subagentSettings: new SubagentSettingsStore(() => subagentSettings),
    questionSettings: new QuestionSettingsStore(() => questionSettings),
    sessionOrganization: new SessionOrganizationStore(() => sessionOrganization)
  }
}
