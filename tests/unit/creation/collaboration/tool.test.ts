import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { duplexPair } from 'node:stream'
import { validateToolArguments, type JsonObject } from '@earendil-works/pi-ai'
import type { ExtensionToolContext } from '@earendil-works/pi-coding-agent'
import { expect, it, vi } from 'vitest'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../../../src/host/policy-pipe'
import { createCreationTool } from '../../../../src/main/agent/creation-tool'
import { createCapabilityPolicy } from '../../../../src/main/agent/capability-policy'
import { createPionNativeLoadoutBoundary } from '../../../../src/main/agent/native-extensions'
import { DEFAULT_CAPABILITY_PREFERENCES } from '../../../../src/shared/capability-settings'
import {
  permissionExecutionCategories, RUN_CHECKPOINT_MARKER, TOOL_PERMISSION_MARKER,
  toolPermissionExtensionSource, ToolPermissionStore
} from '../../../../src/main/tool-permissions'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'
import type { CreationCommand, CreationProject } from '../../../../src/shared/creation'

it('uses the existing tool preferences and SDK exclusions for creation', () => {
  const tool = createCreationTool(vi.fn())
  const initialize = (enabled: boolean, defaultTools?: string[]) => createCapabilityPolicy({
    preferences: { ...DEFAULT_CAPABILITY_PREFERENCES, overrides: { 'tool:oneiron_creation': enabled } },
    cwd: '/fixture', runtimeId: 'runtime', defaultTools, loadout: createPionNativeLoadoutBoundary(defaultTools),
    items: [], notices: [], getSessionPath: () => undefined, getSubagentsEnabled: () => false, getMcpItems: () => []
  }).initialize([tool], defaultTools, () => [])
  expect(initialize(true).tools).toContain('+oneiron_creation')
  expect(initialize(false).excludeTools).toContain('oneiron_creation')
  expect(initialize(true, ['*', '-oneiron_creation']).tools).not.toContain('oneiron_creation')
  expect(initialize(true, ['*', '-pion_creation']).tools).not.toContain('oneiron_creation')
})

async function fixture() {
  const cwd = await mkdtemp(join(tmpdir(), 'oneiron-creation-tool-'))
  const store = new ToolPermissionStore(() => cwd)
  const [server, client] = duplexPair()
  // Mirror a closed socket on the peer of the in-memory duplex pair.
  server.once('close', () => client.destroy())
  const call = vi.fn(async ({ op, args }: CreationCommand): Promise<unknown> => op === 'home'
    ? { entries: ['p', 'p2'].map(id => ({ id, name: '短片', file: `/private/${id}` })) }
    : { grants: [{ id: 'private' }], project: { id: args.projectId, name: '短片', revision: 4, types: [], sequences: [],
      entities: [{ id: 'a', name: '旅人' }, { id: 'b', name: '旅人' }],
      assets: [{ id: args.projectId === 'p' ? 'sky' : 'sky2', name: '天空', thumbnail: '/private/preview' }],
      jobs: [{ id: 'draft', status: 'draft', origin: 'private', remote: { token: 'private' }, references: [{ path: 'private' }] }] } })
  let enabled = true
  const owner = attachPolicyOwnerPipe(server, { cwd, store, assertCurrent() {}, questions: async () => ({ timeoutMinutes: null }),
    authorize: async () => () => {}, creation: { enabled: () => enabled, call } })
  const { channel, ready } = connectPermissionRuntimeChannel(client)
  await Promise.all([owner.ready, ready])
  const api = channel.creation!
  const tool = createCreationTool(api.call)
  let serial = 0
  function begin(toolCallId: string, op: string) {
    return channel.beginExecution({ cwd, toolCallId, toolName: tool.name, categories: permissionExecutionCategories(tool.name, { op }, cwd) })
  }
  async function run(args: JsonObject) {
    const id = `call-${++serial}`
    const input = validateToolArguments(tool, { type: 'toolCall', name: tool.name, id, arguments: args })
    const { leaseId } = await begin(id, input.op)
    try {
      const result = await tool.execute(id, input, undefined, undefined, {} as ExtensionToolContext)
      const part = result.content[0]
      if (part.type !== 'text') throw new Error('Expected project data')
      return JSON.parse(part.text)
    } finally { await channel.endExecution(leaseId) }
  }
  return { cwd, store, owner, channel, call, api, begin, run, toggle: () => { enabled = !enabled }, async close() {
    if (!client.destroyed) await channel.shutdown()
    await owner.confirmProcessExit(); await store.shutdown()
    server.destroy(); client.destroy()
    await rm(cwd, { recursive: true, force: true })
  } }
}

it('resolves authorized projects and their contents by exact name or ID without merging namesakes', async () => {
  const h = await fixture()
  try {
    expect(await h.run({ op: 'home' })).toEqual({ entries: [{ id: 'p', name: '短片' }, { id: 'p2', name: '短片' }] })
    for (const [op, reply] of [['providers', { providers: { codex: { count: 1 } } }],
      ['proxies.list', { proxies: { bytes: 7 } }], ['mix.analyze', { analysis: { integratedLufs: -14 } }],
      ['frames.analyze', { analysisFrames: { frame: 0, motion: [] } }]] as const) {
      h.call.mockResolvedValueOnce(reply)
      expect(await h.run({ op, args: { projectId: 'p', revision: 4 } })).toEqual(reply)
    }
    const project = (key: string) => h.run({ op: 'home', select: { collection: 'projects', key } })
    await expect(project('短片')).rejects.toThrow('重名，请指定 ID：p、p2')
    await expect(project('片')).rejects.toThrow('找不到')
    expect(await project('p2')).toEqual({ entries: [{ id: 'p2', name: '短片' }] })
    expect(await h.run({ op: 'open', args: { projectId: 'p2' }, select: { collection: 'assets', key: '天空' } })).toMatchObject({
      id: 'p2', assets: [{ id: 'sky2' }]
    })
    const open = { op: 'open', args: { projectId: 'p' } }
    expect(await h.run({ ...open, select: { collection: 'assets', key: '天空' } })).toEqual({
      id: 'p', name: '短片', revision: 4, assets: [{ id: 'sky', name: '天空' }]
    })
    await expect(h.run({ ...open, select: { collection: 'entities', key: '旅人' } })).rejects.toThrow('重名')
    expect((await h.run({ ...open, select: { collection: 'entities', key: 'b' } })).entities).toEqual([{ id: 'b', name: '旅人' }])
  } finally { await h.close() }
})

it('returns only the requested same-frame PNG metadata or online model catalogue over FD3', async () => {
  const h = await fixture()
  try {
    const extra = { grants: [{ id: 'private' }], project: { id: 'private' }, pipeline: ['private'], providers: { private: true } }
    for (const target of ['trackId', 'compositionId']) {
      const args = { projectId: 'p', revision: 4, sequenceId: 's', frame: 0, [target]: 'take' }
      const comparison = { ...args, items: [
        { id: 'a', name: '全景', file: join(h.cwd, 'Cache', 'Compare', 'a.png') },
        { id: 'b', name: '近景', error: '素材离线' }
      ] }
      h.call.mockResolvedValueOnce({ ...extra, comparison })
      const command = { op: 'compare', args }
      expect(await h.run(command)).toEqual({ comparison })
      expect(h.call).toHaveBeenLastCalledWith(command)
    }
    const modelCatalog = { kind: 'video', models: [{ model: 'test', mode: 'm2v', durations: [1.5, 3], resolutions: ['720p'] }] }
    h.call.mockResolvedValueOnce({ ...extra, modelCatalog })
    const models = { op: 'providers.models', args: { projectId: 'p', revision: 4, kind: 'video' } }
    expect(await h.run(models)).toEqual({ modelCatalog })
    expect(h.call).toHaveBeenLastCalledWith(models)
    h.call.mockResolvedValueOnce({ error: '请检查工程授权' })
    await expect(h.run({ op: 'compare', args: { projectId: 'other', revision: 1, sequenceId: 's', frame: 1, trackId: 't' } })).rejects.toThrow('授权')
    for (const op of ['compare', 'providers.models']) {
      await expect(h.run({ op: 'batch', args: { projectId: 'p', revision: 4, edits: [{ op, args: {} }] } })).rejects.toThrow('批量编辑')
    }
    expect(h.call).toHaveBeenCalledTimes(4)
  } finally { await h.close() }
})

it('keeps proxy status alongside the new project revision after relinking', async () => {
  const h = await fixture()
  try {
    const proxies = { projectId: 'p', revision: 5, bytes: 0, items: [{ id: 'a', offline: false, ready: false, bytes: 0 }] }
    const project = { id: 'p', revision: 5, name: '短片', types: [], sequences: [], entities: [], assets: [{ id: 'a' }], jobs: [] }
    h.call.mockResolvedValueOnce({ project, proxies, grants: ['private'] })
    const args = { projectId: 'p', revision: 4, links: [{ id: 'a', path: join(h.cwd, 'video.mov') }] }
    expect(await h.run({ op: 'proxies.relink', args })).toEqual({ ...project, proxies })
  } finally { await h.close() }
})

it('passes rename, pack and an ordered single-project batch through one lease each', async () => {
  const h = await fixture()
  try {
    const projectId = 'p'
    const rename = { op: 'rename', args: { projectId, revision: 4, name: '序章' } }
    const pack = { op: 'pack', args: { projectId, revision: 5, file: join(h.cwd, '序章.oneironpack') } }
    const batch: JsonObject = { op: 'batch', args: { projectId, revision: 5, edits: [
      { op: 'types.save', args: { type: { id: 'cast', name: '角色', fields: [] } } },
      { op: 'entities.save', args: { entity: { name: '演员', typeId: 'cast' } } },
      { op: 'entities.remove', args: { id: 'b' } },
      { op: 'assets.update', args: { ids: ['sky'], tags: ['场景'] } },
      { op: 'sequences.save', args: { sequence: { id: 's', name: '开场', tracks: [] } } },
      { op: 'timeline.edit', args: { sequenceId: 's', edits: [
        { op: 'track.add', args: { id: 't', kind: 'aiVideo', duration: 360, snap: false } },
        { op: 'shot.set', args: { trackId: 't', start: 60, prompt: '日出', extendFirst: true } },
        { op: 'frame.set', args: { trackId: 't', at: 120, assetId: 'sky', submit: false } }
      ] } }
    ] } }
    for (const command of [rename, pack, batch]) await h.run(command)
    expect(h.call.mock.calls).toEqual([[rename], [pack], [batch]])
  } finally { await h.close() }
})

it('round-trips signed precision edits and fractional media metadata through FD3 and the timeline editor', async () => {
  const h = await fixture()
  try {
    const project: CreationProject = { version: 1, id: 'p', name: '短片', revision: 4, updatedAt: 0,
      types: [], entities: [], sequences: [], jobs: [], assets: [{ id: 'film', name: '原片', kind: 'video',
        path: 'assets/film.mp4', tags: [], folder: '', updatedAt: 0, duration: 10.5, fps: 29.97, waveform: [1], waveforms: [[1], [0]] }] }
    const clips = ['left', 'c', 'right'].map((id, i) => ({ id, assetId: 'film', start: 30 * i, duration: 30, offset: 10 }))
    applyTimelineEdit(project, 'sequences.save', { sequence: { id: 's', tracks: [{ id: 'v', kind: 'video', clips }] } })
    h.call.mockImplementationOnce(async ({ op, args }) => {
      applyTimelineEdit(project, op, args)
      return { project }
    })
    const edits = ['clip.ripple', 'clip.roll', 'clip.slip', 'clip.slide'].map(op => ({ op, args: { trackId: 'v', clipId: 'c', delta: -2 } }))
    const result = await h.run({ op: 'timeline.edit', args: { projectId: 'p', revision: 4, sequenceId: 's', edits } })
    expect(result.assets[0]).toMatchObject({ duration: 10.5, fps: 29.97 })
    expect(result.assets[0]).not.toHaveProperty('waveform')
    expect(result.assets[0]).not.toHaveProperty('waveforms')
    expect(result.sequences[0].tracks[0].clips[1]).toMatchObject({ start: 28, duration: 26, offset: 8 })
  } finally { await h.close() }
})

it('prepares image, video and audio drafts without exposing service handles or private snapshots', async () => {
  const h = await fixture()
  try {
    const draft: JsonObject = { op: 'generate.prepare', args: { projectId: 'p', revision: 5, inputs: [
      { kind: 'image', provider: 'codex', prompt: '@旅人', entities: [{ entityId: 'a' }], assetIds: ['sky'] },
      { kind: 'video', provider: 'jimeng-novel', sequenceId: 's', trackId: 't', prompt: '', assetIds: [] },
      { kind: 'audio', provider: 'local', sequenceId: 's', trackId: 'a', prompt: '', assetIds: [] }
    ] } }
    const result = await h.run(draft)
    expect(h.call).toHaveBeenLastCalledWith(draft)
    expect(result.jobs).toEqual([{ id: 'draft', status: 'draft' }])
    expect(JSON.stringify(result)).not.toContain('private')
  } finally { await h.close() }
})

it('enforces the live module switch, execution lease, owner identity, plan mode and project policy on the same FD3 pipe', async () => {
  const h = await fixture()
  const home = { op: 'home', args: {} }
  try {
    await expect(h.api.call('missing', home)).rejects.toThrow()
    const lease = await h.begin('call', 'home')
    for (const op of ['configure', 'people', 'grants.set', 'create', 'import', 'relocate', 'unpack', 'live', 'pipeline', 'recording.take',
      'generate.upload', 'generate.confirm', 'generate.cancel', 'generate.attach']) {
      await expect(h.run({ op })).rejects.toThrow()
      await expect(h.api.call('call', { op, args: {} })).rejects.toThrow()
      await expect(h.run({ op: 'batch', args: { projectId: 'p', revision: 4, edits: [{ op, args: {} }] } })).rejects.toThrow('批量编辑')
    }
    await expect(h.api.call('call', { op: 'home', args: { botId: 'other' } })).rejects.toThrow()
    h.toggle()
    expect(await h.api.enabled()).toBe(false)
    await expect(h.api.call('call', home)).rejects.toThrow()
    await h.channel.endExecution(lease.leaseId)
    h.toggle()
    expect(await h.api.enabled()).toBe(true)
    await expect(h.api.call('call', home)).rejects.toThrow()
    await h.store.setPolicy(h.cwd, { write: 'deny' })
    for (const op of ['rename', 'pack', 'batch', 'render', 'generate.prepare']) await expect(h.begin(op, op)).rejects.toThrow()
    await h.store.setPolicy(h.cwd, { write: 'allow', network: 'deny' })
    await expect(h.begin('status', 'generate.status')).rejects.toThrow()
    await expect(h.begin('catalogue', 'providers.models')).rejects.toThrow()
    await h.channel.publishNativeMode!({ cwd: h.cwd, sessionId: 's', sessionPath: join(h.cwd, 's.jsonl'), mode: 'plan', runtimeId: 'r', revision: 1 })
    await expect(h.run(home)).rejects.toThrow()
    expect(h.call).not.toHaveBeenCalled()
    await h.channel.publishNativeMode!(null)
    await h.run(home)
    expect(h.call).toHaveBeenCalledExactlyOnceWith(home)
  } finally { await h.close() }
})

it('checks pack output like render and checkpoints local edits but not lookups in the emitted gate', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-creation-gate-'))
  try {
    const source = `const process = {env:{}};\n${toolPermissionExtensionSource()}\nexport {gate}`
    const { gate } = await import(/* @vite-ignore */ `data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
    const select = vi.fn(async (title: string) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-once')
    const ctx = { cwd: join(root, 'workspace'), hasUI: true, ui: { select }, sessionManager: { getSessionFile: () => undefined } }
    const read = ['read', 'external'], write = ['write', ...read]
    for (const [op, categories] of Object.entries({
      home: read, open: read, providers: read, compare: read, 'providers.models': ['network', ...read],
      rename: write, pack: write, batch: write, render: write, 'generate.prepare': write, 'generate.status': ['network', 'read', 'write', 'external']
    })) {
      select.mockClear()
      const file = join(root, 'out.oneironpack')
      await gate({ toolName: 'oneiron_creation', input: { op, args: { projectId: 'p', file } } }, ctx)
      const titles = select.mock.calls.map(([title]) => title)
      expect(titles.includes(RUN_CHECKPOINT_MARKER)).toBe(categories.includes('write'))
      const prompt = JSON.parse(titles.at(-1)!.slice(TOOL_PERMISSION_MARKER.length))
      expect(prompt.policyCategories).toEqual(categories)
      if (op === 'pack' || op === 'render') expect(prompt).toMatchObject({ risks: ['outside-workspace'], canRemember: false })
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('consumes one command per execution and retires late results while keeping the active lease until settlement', async () => {
  const h = await fixture()
  let finish!: (value: unknown) => void
  const pending = new Promise(resolve => { finish = resolve })
  try {
    const home = { op: 'home', args: {} }
    const { leaseId } = await h.begin('once', 'home')
    await h.api.call('once', home)
    await expect(h.api.call('once', home)).rejects.toThrow()
    await h.channel.endExecution(leaseId)
    h.call.mockImplementationOnce(() => pending)
    const late = h.run(home)
    await vi.waitFor(() => expect(h.call).toHaveBeenCalledTimes(2))
    h.owner.retire()
    await expect(h.begin('retired', 'home')).rejects.toThrow()
    const closed = vi.fn()
    const shutdown = h.store.shutdown().then(closed)
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(closed).not.toHaveBeenCalled()
    finish({ entries: [] })
    await expect(late).rejects.toThrow()
    await shutdown
    expect(h.call).toHaveBeenCalledTimes(2)
  } finally { finish({}); await h.close() }
})
