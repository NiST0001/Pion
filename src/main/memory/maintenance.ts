import { SessionManager } from '@earendil-works/pi-coding-agent'
import type { Bot, BotTurnEntry } from '../../shared/bots'
import { dialogueEntry } from '../bots/dialogue'
import type { BotRepository, DailyProgress } from '../bots/repository'

const dayMs = 86_400_000

export function localDay(date = new Date()) {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / dayMs
}

export function dailyDelay(bot: Bot, lastDay?: number) {
  const schedule = bot.maintenance
  if (!schedule?.enabled || !bot.embedding || !bot.settings.memoryProfile.model) return
  const now = new Date(), day = localDay(now)
  const previous = Math.max(lastDay ?? -1, bot.lastCollectionDay ?? -1)
  const date = new Date((previous >= day ? day + 1 : day) * dayMs).toISOString().slice(0, 10)
  const due = Date.parse(`${date}T${schedule.localTime.trim()}`)
  return Number.isNaN(due) ? undefined : Math.max(0, due - now.getTime())
}

export type RetainStatus = 'completed' | 'failed' | 'unknown'

// Each Bot has one permanent SDK session. Resume a paused scan by entry position.
export async function collectDaily(repo: BotRepository, paused: () => boolean,
  retain: (bot: Bot, entries: BotTurnEntry[]) => Promise<RetainStatus>) {
  const bot = await repo.read()
  if (bot.status !== 'active' || !bot.sessionPath || !bot.sessionId || dailyDelay(bot) !== 0) return
  const { progress: previous } = await repo.memorySettings()
  const entries = SessionManager.open(bot.sessionPath).getEntries()
  const start = previous?.nextEntry ?? 0
  const progress: DailyProgress = { day: localDay(), nextEntry: start, total: entries.length, operations: 0,
    state: 'running', incomplete: previous?.incomplete ?? false }
  let settings = await repo.saveProgress(progress)
  try {
    for (let i = start; i < entries.length; i++) {
      if (paused() || !settings.maintenance.enabled || !settings.memoryProfile.model) {
        progress.state = 'partial'
        return
      }
      const entry = dialogueEntry(entries[i])
      if (!entry?.text.trim()) { progress.nextEntry = i + 1; continue }
      progress.operations++
      const status = await retain(bot, [entry])
      if (status === 'unknown') {
        progress.state = 'unknown'
        throw new Error('Hindsight 补收结果未确认')
      }
      if (status === 'failed') progress.incomplete = true
      progress.nextEntry = i + 1
      settings = await repo.saveProgress(progress)
    }
    progress.nextEntry = 0
    progress.state = progress.incomplete ? 'partial' : 'completed'
    progress.incomplete = false
    return progress.state === 'completed'
  } catch (error) {
    if (progress.state !== 'unknown') progress.state = 'failed'
    throw error
  } finally {
    await repo.saveProgress(progress)
  }
}
