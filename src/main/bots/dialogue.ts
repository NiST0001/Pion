import { contentText } from '@earendil-works/pi-ai'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { BotTurnEntry } from '../../shared/bots'

export function dialogueEntry(entry: SessionEntry): BotTurnEntry | undefined {
  if (entry.type !== 'message') return
  const { role } = entry.message
  if (role === 'user' || role === 'assistant') {
    return { id: entry.id, parentId: entry.parentId, role, text: contentText(entry.message.content),
      ...(role === 'assistant' && entry.message.stopReason === 'error' ? { error: 'assistant-error' as const } : {}) }
  }
}
