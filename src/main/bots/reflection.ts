import { join } from 'node:path'
import type { BotChannel, Fact, Stage } from '../../shared/bots'
import { writeAtomicJson } from '../atomic-json-file'
import { botReflectionMemorySignature } from './cognition-reflection-schedule'
import { BOT_COGNITION_REFLECTION_RESPONSIBILITIES as prompts } from './prompts'
import { readJson } from './repository'

interface Mood { emotion: string | null; state: string | null }
interface Reflection { strategy: string | null; recent: string[]; lastReviewAt: number | null; lastMessageAt: number | null }
interface Trait { summary: string; sources: Pick<Fact, 'id' | 'revision'>[] }
interface Proposal { summary: string; sourceIds: string[] }
interface Review extends Partial<Mood> { strategy?: string; selfTrait?: Proposal; interlocutor?: Proposal; message?: string }

export function structured<T>(text: string): T | undefined {
  try { return JSON.parse(text.replace(/^```(?:json)?\s*|\s*```$/g, '')) } catch { return undefined }
}

export function botState(root: string, call: BotChannel) {
  const file = (name: string) => join(root, name + '.json')
  const emotion = () => readJson<Mood | null>(file('emotion-state'), null)
  const traits = async () => (await readJson<{ traits: Trait[] }>(file('personality'), { traits: [] })).traits
  const personality = async () => (await traits()).map(t => t.summary)
  const reflection = () => readJson<Reflection>(file('reflection'), { strategy: null, recent: [], lastReviewAt: null, lastMessageAt: null })
  const saveMood = async (change: Partial<Mood>) => {
    const old = await emotion()
    await writeAtomicJson(file('emotion-state'), { emotion: change.emotion ?? old?.emotion ?? null,
      state: change.state ?? old?.state ?? null, updatedAt: Date.now() })
  }

  async function review(stage: (role: Stage, prompt: string, input: object) => Promise<string>,
    allowMessage: boolean, publish: (text: string) => void, idle: () => boolean) {
    const memories = await call({ action: 'reflect' }) as Fact[]
    if (!memories.length) return
    const state = await reflection(), signature = botReflectionMemorySignature(memories)
    if (state.recent.includes(signature)) return
    const understanding = await stage('understanding', prompts.understanding, { memories, time: new Date(), strategy: state.strategy,
      traits: '可从至少两段不同经历提炼自身性格或对话者的行为倾向。给出摘要和来源 ID，缺少证据时省略。' })
    const decision = await stage('decision', prompts.decision, { understanding, state: await emotion(),
      personality: await personality(), lastMessageAt: state.lastMessageAt, allowMessage })
    const raw = await stage('action', prompts.action, { decision, allowMessage,
      outputFormat: '只落实决策提出的项目。返回 JSON 对象，可选字符串 strategy、emotion、state、message。自身性格 selfTrait、对话者倾向 interlocutor 各用 {summary, sourceIds}，列出引用的记忆 ID。' })
    const change = structured<Review>(raw)
    if (!change || !idle()) return
    if (change.emotion || change.state) await saveMood(change)
    for (const proposal of [change.selfTrait, change.interlocutor]) {
      if (!proposal?.summary) continue
      const sources = memories.filter(m => proposal.sourceIds.includes(m.id)).map(({ id, revision }) => ({ id, revision }))
      if (sources.length < 2) continue
      const { summary } = proposal
      if (proposal === change.interlocutor) {
        await call({ action: 'note', summary, sources })
      } else {
        const existing = await traits()
        const prior = existing.find(t => t.summary === summary ||
          t.sources.length === sources.length && t.sources.every(a => sources.some(b => a.id === b.id)))
        if (prior) Object.assign(prior, { summary, sources })
        else if (existing.length < 8) existing.push({ summary, sources })
        await writeAtomicJson(file('personality'), { traits: existing })
      }
    }
    if (change.message && allowMessage && idle()) {
      publish(change.message)
      state.lastMessageAt = Date.now()
    }
    await writeAtomicJson(file('reflection'), { ...state, strategy: change.strategy ?? state.strategy,
      recent: [...state.recent, signature].slice(-16), lastReviewAt: Date.now() })
  }
  return { emotion, personality, reflection, saveMood, review }
}
