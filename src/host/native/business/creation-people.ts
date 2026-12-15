import { createHash } from 'node:crypto'
import { resolve } from 'node:path'
import type { BotCollection } from '../../../main/bots/collection'
import type { CreationActor } from '../../../shared/creation'
import type { SessionMeta } from '../../../shared/types'

interface PeopleSources {
  bots: Pick<BotCollection, 'list' | 'botIdForSession'>
  destinations(): Promise<{ cwd: string; title: string }[]>
  sessions(cwd: string): Promise<Pick<SessionMeta, 'path' | 'id' | 'name' | 'preview'>[]>
}

// A copied JSONL may share a header ID. Keep its local binding in the grant
// identity without putting absolute paths in the project edit history.
function sessionActor(cwd: string, path: string, sessionId: string, name: string): CreationActor {
  const key = JSON.stringify([resolve(cwd), resolve(path), sessionId])
  return { kind: 'session', id: createHash('sha256').update(key).digest('hex'), name }
}

export function createCreationPeople({ bots, destinations, sessions }: PeopleSources) {
  return {
    async people(): Promise<CreationActor[]> {
      const roots = await destinations()
      const groups = await Promise.all(roots.map(async ({ cwd, title }) => {
        const rows: CreationActor[] = []
        for (const { path, id, name, preview } of await sessions(cwd)) {
          if (bots.botIdForSession(path)) continue
          const label = name || (preview !== '(no messages)' && preview) || '未命名会话'
          rows.push(sessionActor(cwd, path, id, `${title} · ${label}`))
        }
        return rows
      }))
      const people = groups.flat()
      for (const { botId, name, status } of await bots.list()) {
        if (status === 'active') people.push({ kind: 'bot', id: botId, name })
      }
      return people
    },
    actor({ cwd, sessionPath, sessionId }: { cwd: string; sessionPath?: string; sessionId?: string }): CreationActor {
      if (sessionPath) {
        const botId = bots.botIdForSession(sessionPath)
        if (botId) return { kind: 'bot', id: botId, name: botId }
        if (sessionId) return sessionActor(cwd, sessionPath, sessionId, sessionId)
      }
      throw new Error('请先选择已保存的会话或智能体')
    }
  }
}
