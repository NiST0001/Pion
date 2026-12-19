import { defaultBotWindow } from '../../shared/bots'
import { getCurrentSystemMessage } from '@earendil-works/pi-ai'
import { estimateTokens, type ContextEvent, type SettingsManager } from '@earendil-works/pi-coding-agent'

// Only the permanent Bot session uses a sliding window. Leave the SDK store
// and the settings inherited by independent worker sessions untouched.
export function botSessionSettings(settings: SettingsManager) {
  return new Proxy(settings, {
    get(target, property) {
      if (property === 'getCompactionEnabled') return () => false
      if (property === 'getCompactionSettings') return (model: Parameters<SettingsManager['getCompactionSettings']>[0]) =>
        ({ ...target.getCompactionSettings(model), enabled: false })
      const value = Reflect.get(target, property, target)
      return typeof value === 'function' ? value.bind(target) : value
    }
  })
}

type Message = ContextEvent['messages'][number]
const visible = (m: Message) => m.role !== 'system' && m.role !== 'compactionSummary' && m.role !== 'branchSummary'

// A user message opens one turn. Intermediate tool calls, results and the
// final answer travel together. Always keep the current turn in full.
export function windowStart<T>(items: T[], messageOf: (item: T) => Message | undefined,
  { contextTurns, contextTokens } = defaultBotWindow, incoming?: Message) {
  let tokens = incoming ? estimateTokens(incoming) : 0
  let turns = incoming ? 1 : 0
  let start = items.length
  for (let i = items.length - 1; i >= 0 && turns < contextTurns; i--) {
    const message = messageOf(items[i]!)
    if (!message || !visible(message)) continue
    tokens += estimateTokens(message)
    if (turns && tokens > contextTokens) break
    if (message.role === 'user') {
      turns++
      start = i
    }
  }
  return turns ? start : 0
}

export function botContext(messages: Message[], settings = defaultBotWindow) {
  const system = getCurrentSystemMessage(messages)
  const recent: Message[] = messages.slice(windowStart(messages, m => m, settings)).filter(visible)
  if (system) recent.unshift(system)
  return recent
}
