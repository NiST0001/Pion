import { expect, it, vi } from 'vitest'
import { createCreationPeople } from '../../../../src/host/native/business/creation-people'
import { createNativeP4Destinations } from '../../../../src/host/native/business/destinations'

it('matches the calling session to its registered worktree even when files share a title and SDK ID', async () => {
  const cwd = '/project', branch = '/linked/topic'
  const captureNativeProjects = vi.fn(async (guard: () => void) => ({ guard,
    projects: [{ cwd, name: '短片', addedAt: 1, lastUsedAt: 1 }] }))
  const destinations = createNativeP4Destinations({ projects: { captureNativeProjects },
    listWorktrees: async () => [{ cwd, name: 'main', isMain: true }, { cwd: branch, name: 'topic', isMain: false }] })
  const session = { id: 'same-id', name: '分镜', preview: '草稿' }
  const sessions = vi.fn(async (root: string) => root === cwd
    ? [{ ...session, path: '/sessions/a.jsonl' }, { ...session, path: '/sessions/copy.jsonl' }]
    : [{ ...session, path: '/sessions/b.jsonl' }])
  const bots = { list: vi.fn(async () => []), botIdForSession: () => undefined }
  const ports = { bots, destinations: () => destinations.list(() => {}), sessions }
  const { people, actor } = createCreationPeople(ports)
  const source = { cwd, sessionId: session.id, sessionPath: '/sessions/a.jsonl' }
  const caller = actor(source)
  expect(captureNativeProjects).not.toHaveBeenCalled()
  expect(sessions).not.toHaveBeenCalled()
  expect(bots.list).not.toHaveBeenCalled()

  const rows = await people()
  expect(rows.map(row => row.name)).toEqual(['短片 · 分镜', '短片 · 分镜', '短片 · topic · 分镜'])
  expect(new Set(rows.map(row => row.id)).size).toBe(3)
  expect(rows[0]).toMatchObject({ kind: 'session', id: caller.id })
  expect(rows[2].id).toBe(actor({ ...source, cwd: branch, sessionPath: '/sessions/b.jsonl' }).id)
  expect(actor({ ...source, sessionId: 'replacement' }).id).not.toBe(caller.id)
  expect(actor({ ...source, cwd: branch }).id).not.toBe(caller.id)
  expect(() => actor({ cwd })).toThrow('会话')
  session.name = '改名'
  expect((await createCreationPeople(ports).people())[0]).toMatchObject({ id: caller.id, name: '短片 · 改名' })
})

it('uses the owning bot ID without scanning or exposing the bot session twice', async () => {
  const source = { cwd: '/shared', sessionPath: '/bot/session.jsonl' }
  const bots = {
    botIdForSession: (path: string) => path === source.sessionPath ? 'b' : undefined,
    list: vi.fn(async () => ['a', 'b', 'c'].map(botId => ({ botId, name: '同名',
      status: botId === 'c' ? 'archived' : 'active', mode: 'direct' } as const)))
  }
  const { people, actor } = createCreationPeople({ bots, destinations: async () => [{ cwd: source.cwd, title: '项目' }],
    sessions: async () => [{ path: source.sessionPath, id: 'sid', preview: '智能体' },
      { path: '/other.jsonl', id: 'sid', preview: '同名' }] })
  expect(actor(source)).toMatchObject({ kind: 'bot', id: 'b' })
  expect(bots.list).not.toHaveBeenCalled()
  expect(await people()).toEqual([
    { kind: 'session', id: actor({ cwd: source.cwd, sessionPath: '/other.jsonl', sessionId: 'sid' }).id, name: '项目 · 同名' },
    { kind: 'bot', id: 'a', name: '同名' }, { kind: 'bot', id: 'b', name: '同名' }
  ])
  expect(bots.list).toHaveBeenCalledOnce()
})
