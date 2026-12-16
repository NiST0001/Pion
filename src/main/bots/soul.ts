import { createHash, randomUUID } from 'node:crypto'
import { writeFile } from 'node:fs/promises'
import { extract, type Meter } from '../memory/extract'
import type { OrdinaryMemory } from '../memory/ordinary'
import { digest } from './postgres-schema'
import type { BotRepository } from './repository'

// Ordinary Bot only. The fixed profile and UTC day belong to SOUL, independent
// of the configured collector and its local-day history cursor.
export async function distillSoul(repo: BotRepository, memory: OrdinaryMemory, agentDir: string, meter: Meter[]) {
  const policy = await repo.soulPolicy(), day = Math.floor(Date.now() / 86_400_000)
  if (!policy.enabled || (policy.lastDay ?? -1) >= day) return
  const bot = await repo.read()
  if (bot.status !== 'active' || !bot.embedding) return
  const memories = await memory.general(bot)
  if (!memories.length) return
  const source = digest({ projection: 'agent-personality-conversation-style-v1', memories })
  if (policy.lastSource === source) return

  const workId = randomUUID(), callId = randomUUID()
  const work = { ...policy, lastDay: day, lastSource: source, workId, state: 'running' }
  await repo.saveSoulPolicy(work)
  const usage: Meter[] = []
  try {
    const result = await extract(agentDir, {
      provider: 'openai-codex', model: 'gpt-6-luna', thinking: 'max', tools: [], toolChoice: 'none',
      system: 'Write concise Markdown for SOUL.md in the language of the memories. Describe only the Agent’s stable tone, expression habits and preferred style of interaction supported by the facts. Omit user profiles, tasks, permissions and knowledge inventories.',
      messages: [{ role: 'user', text: JSON.stringify({ nativeBotMemories: memories }) }]
    }, usage)
    if (result.stopReason !== 'stop' || !result.text.trim()) throw new Error('SOUL 提炼未返回正文')
    const body = `<!-- Oneiron: derived from Hindsight facts; Agent personality and conversation style, not task responsibilities or permissions. -->\n\n${result.text}\n`
    const hash = createHash('sha256').update(body).digest('hex')
    const references = memories.map(({ id, etag }) => ({ id, etag }))
    await writeFile(repo.paths.soul, body)
    await repo.saveSoulPolicy({ ...work, state: 'ready', document: { hash, references, source, jobId: workId, callId } })
  } catch (error) {
    await repo.saveSoulPolicy({ ...work, state: 'failed' })
    throw error
  } finally {
    for (const item of usage) meter.push({ ...item, kind: 'bot_soul' })
  }
}
