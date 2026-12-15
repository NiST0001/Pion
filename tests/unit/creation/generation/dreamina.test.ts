import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { dreaminaCapabilities, dreaminaIdentity, dreaminaModels, runDreamina, type DreaminaRunner } from '../../../../src/main/creation/dreamina'
import { providerCapabilities } from '../../../../src/main/creation/providers'
import type { GenerationInput, GenerationJob, OpenProject } from '../../../../src/shared/creation'

// Minimal public schema v1 fixture. Every operation, including capability discovery,
// uses the injected process boundary; the test suite never opens a Dreamina profile.
const command = (name: string, flags: string, modes?: string) => ({
  name, flags: flags.split(' ').map(name => ({ name, constraints: name === 'mode' ? modes : undefined }))
})
const node = 'project-id node-id'
const base = `${node} update-id title mode prompt model`
const schema = { command: 'dreamina-canvas', subcommands: [
  { name: 'auth', subcommands: [{ name: 'status' }] },
  { name: 'canvas', subcommands: [command('create', 'project-id')] },
  { name: 'model', subcommands: [command('list', 'type'), command('find', 'type')] },
  { name: 'voice', subcommands: [command('list', 'offset count model')] },
  { name: 'node', subcommands: [
    { name: 'create', subcommands: [command('image', `${base} ratio resolution count ref`, 't2i|i2i (image)'),
      command('video', `${base} ratio resolution count duration ref`, 't2v|first_last_frame|m2v (video)'),
      command('audio', `${base} duration voice-name`, 'tts|music (audio)')] },
    command('show', node), command('quote', node), command('confirm', `${node} credit-ceiling`), command('run', `${node} submit-id credit-token`)
  ] },
  { name: 'operation', subcommands: [command('status', 'project-id')] },
  { name: 'resource', subcommands: [command('upload', 'project-id file resource-id type'), command('get', 'project-id'), command('download', 'project-id output')] }
] }
const id = '793eb06a-eadb-4667-acee-44c136996529'
const project: OpenProject = {
  entry: { id, name: '测试工程', file: '/fixture/project.oneironproj', openedAt: 1 },
  project: {
    version: 1, id, name: '测试工程', revision: 1, updatedAt: 1, entities: [], types: [], sequences: [], jobs: [],
    assets: ['first', 'second'].map(id => ({ id, name: id, path: `assets/${id}.png`, kind: 'image', tags: [], folder: '', updatedAt: 1 }))
  }
}
function draft(input: Partial<GenerationInput> = {}): GenerationJob {
  return { id: 'job-one', createdAt: 1, status: 'draft', remote: dreaminaIdentity(id, 'job-one'),
    input: { provider: 'dreamina', kind: 'image', prompt: '测试文字', assetIds: [], ...input } }
}
const ok = (data: unknown) => ({ exitCode: 0, stdout: JSON.stringify({ ok: true, schemaVersion: '1', data }) })
const value = (args: string[], flag: string) => args[args.indexOf(`--${flag}`) + 1]
const model = (name: string) => ({
  items: [{ model: 'fixture', aliases: ['画笔'], modes: [{ name, flags: [
    { flag: '--ratio', values: ['16:9', '1:1'] }, { flag: '--duration', min: 1, max: 15, step: 1 },
    { flag: '--resolution', values: ['1080p'] }, ...(!['music', 'tts'].includes(name) ? [{ flag: '--count', values: [1] }] : [])
  ], references: ['i2i', 'm2v'].includes(name) ? { min: 1, max: 3, types: [{ mediaType: 'image', min: 1, max: 3 }] } : undefined }] }]
})
function fixture(mode = 't2i', catalog: unknown = model(mode)) {
  const calls: string[][] = []
  const options = { credits: 42, draftVersion: 3, operation: 'running', media: 'image', loseResponse: false }
  const runner: DreaminaRunner = async args => {
    calls.push(args)
    const key = args.slice(0, 2).join(' ')
    if (args[0] === 'version') return ok({ version: '1.0.2', distribution: 'cn' })
    if (args[0] === 'schema') return ok(schema)
    if (key === 'auth status') return ok({ loggedIn: true })
    if (key === 'model list' || key === 'model find') return ok(catalog)
    if (key === 'voice list') {
      const first = value(args, 'offset') === '0'
      return ok({ models: { speaker: { items: [{ voiceName: first ? '音色甲' : '音色乙' }], hasMore: first, nextOffset: 17 } } })
    }
    if (key === 'canvas create') return ok({ project: { projectId: id, webUrl: 'https://example.invalid/canvas' } })
    if (key === 'resource upload') return ok({ resourceId: value(args, 'resource-id'), mediaType: value(args, 'type') })
    if (key === 'node create') return ok({ node: { nodeId: value(args, 'node-id') }, mutation: { savedDraftVersion: 3 } })
    if (key === 'node quote') return ok({ items: [{ nodeId: value(args, 'node-id'), maxCredits: options.credits }], totalMaxCredits: options.credits, draftVersion: options.draftVersion })
    if (key === 'node confirm') return ok({ creditConfirmationToken: 'ephemeral', creditCeiling: options.credits })
    if (key === 'node run') {
      if (options.loseResponse) throw new Error('lost: ephemeral')
      return ok({ items: [{ nodeId: value(args, 'node-id'), submitId: value(args, 'submit-id'), state: 'ACCEPTED' }] })
    }
    if (key === 'operation status') return ok({ operationRef: args[2], state: options.operation, resources: [{ resourceId: id, state: 'succeeded' }] })
    if (key === 'resource get') return ok({ resourceId: args[2], type: options.media, status: 'success' })
    if (key === 'resource download') {
      const path = join(value(args, 'output'), 'original.png')
      await writeFile(path, 'fixture')
      return ok({ path, size: 7, resourceId: args[2], sha256: 'test-digest' })
    }
    throw new Error(`Unexpected CLI call: ${key}`)
  }
  return { runner, calls, options, commands: () => calls.map(args => args.slice(0, 2).join(' ')) }
}

describe('即梦画布 CLI 离线协议', () => {
  it('defaults to local discovery without using an account or advertising unverified media downloads', async () => {
    const { runner, calls } = fixture()
    expect(await dreaminaCapabilities(runner)).toMatchObject({
      available: true, version: '1.0.2', modes: { image: ['t2i', 'i2i'], video: ['t2v', 'm2v'], audio: ['music', 'tts'] },
      upload: true, quote: true, status: true, download: ['image']
    })
    expect(calls.map(args => args[0])).toEqual(['version', 'schema'])
    expect(await dreaminaCapabilities(async () => ({ stdout: 'invalid', exitCode: 1 }))).toMatchObject({ available: false })
    const limited: DreaminaRunner = args => args[0] === 'schema'
      ? Promise.resolve(ok({ ...schema, subcommands: schema.subcommands.filter(cmd => cmd.name !== 'resource') })) : runner(args)
    expect(await dreaminaCapabilities(limited)).toMatchObject({ available: false, upload: false, download: [] })
  })

  it('reports local Codex options and only complete Dreamina routes without account or model requests', async () => {
    const { runner, calls } = fixture()
    const providers = await providerCapabilities(runner)
    expect(providers.codex).toMatchObject({ defaultModel: 'gpt-image-2', qualities: ['auto', 'low', 'medium', 'high'],
      size: { default: 'auto', step: 16, maxEdge: 4096, maxPixels: 16_000_000, maxRatio: 3 },
      references: { maxCount: 5, formats: ['PNG', 'JPEG'] }, output: 'PNG', count: 1 })
    expect(providers.codex.models.filter(item => item.experimental).map(item => item.id))
      .toEqual(['gpt-image-2.5-flare', 'gpt-image-2.5-sunburst'])
    expect(providers.dreamina).toMatchObject({ version: '1.0.2', distribution: 'cn',
      parameters: { video: ['ratio', 'resolution', 'duration', 'count'] } })
    expect(calls.map(args => args[0])).toEqual(['version', 'schema'])
    const partial = await providerCapabilities(async args => {
      if (args[0] !== 'schema') return runner(args)
      return ok({ ...schema, subcommands: schema.subcommands.map(cmd => cmd.name === 'resource'
        ? { ...cmd, subcommands: cmd.subcommands.filter(child => child.name === 'get') } : cmd) })
    })
    expect(partial.dreamina).toMatchObject({ available: true, modes: { image: [], video: ['t2v'], audio: ['music', 'tts'] },
      download: [], upload: false })
    const missing = await providerCapabilities(async () => ({ stdout: 'invalid', exitCode: 1 }))
    expect(missing.dreamina).toMatchObject({ available: false, error: expect.any(String) })
    expect(missing.codex).toEqual(providers.codex)
  })

  it('reads only the requested account catalog and keeps each supported mode’s own timing, size and references', async () => {
    const references = { min: 1, max: 6, requireAnyOfTypes: ['image', 'video'], types: [
      { mediaType: 'image', min: 0, max: 5 }, { mediaType: 'video', min: 0, max: 1 }
    ] }
    const { runner, calls } = fixture('t2v', { items: [{ model: 'canonical', aliases: ['别名'], modes: [
      { name: 't2v', flags: [{ flag: 'duration', values: ['15', 5, 5] }, { flag: '--resolution', values: ['720p', '1080p'] }] },
      { name: 'm2v', flags: [{ flag: '--duration', min: 4, max: 15, step: 3 }], references: { ...references, extra: 'private' } },
      { name: 'first_last_frame', flags: [] }
    ] }] })
    expect(await dreaminaModels('video', runner)).toEqual({ kind: 'video', models: [
      { model: 'canonical', mode: 't2v', durations: [5, 15], resolutions: ['720p', '1080p'] },
      { model: 'canonical', mode: 'm2v', durations: [4, 7, 10, 13], references }
    ] })
    expect(calls.map(args => args.slice(0, -3))).toEqual([['version'], ['schema'], ['auth', 'status'], ['model', 'list', '--type', 'video']])
    expect(calls.every(args => args.at(-1) === '--non-interactive')).toBe(true)
  })

  it('keeps fractional music steps usable, omits unspecified choices, and distinguishes empty from missing materials', async () => {
    const { runner, calls } = fixture('music', { items: [
      { model: 'notes', modes: [{ name: 'music', flags: [{ flag: '--duration', min: 0.1, max: 0.3, step: 0.1 }] }, { name: 'tts' }] },
      { model: 'tempo', modes: [{ name: 'music', flags: [{ flag: '--duration', min: 5, max: 90 }] }] }
    ] })
    expect(await dreaminaModels('audio', runner)).toEqual({ kind: 'audio', models: [
      { model: 'notes', mode: 'music', durations: [0.1, 0.2, 0.3] }, { model: 'tempo', mode: 'music' }
    ] })
    const music = draft({ kind: 'audio', mode: 'music', model: 'notes', duration: 0.3 })
    expect((await runDreamina(project, music, 'confirm', runner)).status).toBe('quoted')
    expect(value(calls.find(args => args[2] === 'audio')!, 'duration')).toBe('0.3')
    const references = { min: 0, max: 0, types: [] }
    const image = fixture('t2i', { items: [{ model: 'ink', modes: [{ name: 't2i', references }] }] })
    expect(await dreaminaModels('image', image.runner)).toEqual({ kind: 'image', models: [{ model: 'ink', mode: 't2i', references }] })
  })

  it('stops on a signed-out account or retired window before the catalog read, without starting login', async () => {
    const { runner, calls } = fixture()
    await expect(dreaminaModels('video', async args => {
      const reply = await runner(args)
      return args[0] === 'auth' ? ok({ loggedIn: false }) : reply
    })).rejects.toThrow('登录')
    expect(calls.map(args => args[0])).toEqual(['version', 'schema', 'auth'])
    calls.length = 0
    await expect(dreaminaModels('video', runner, () => {
      if (calls.at(-1)?.[0] === 'auth') throw new Error('已关闭')
    })).rejects.toThrow('已关闭')
    expect(calls.map(args => args[0])).toEqual(['version', 'schema', 'auth'])
  })

  it('saves one ordered multi-shot video, separates upload/quote from confirmation and re-quotes a changed ceiling', async () => {
    const { runner, calls, commands, options } = fixture('m2v')
    const job = draft({ kind: 'video', ratio: '16:9', duration: 15, mode: 'references', prompt: '镜头 1 [0s–6s]\n镜头 2 [6s–15s]', assetIds: ['second', 'first'] })
    const priced = await runDreamina(project, job, 'confirm', runner)
    expect(priced.status).toBe('quoted')
    expect(priced.quote).toContain('42 积分')
    expect(priced.quote).toContain('导出')
    expect(commands()).not.toContain('node confirm')
    expect(commands()).not.toContain('node run')
    const uploads = calls.filter(args => args[1] === 'upload')
    expect(uploads.map(args => value(args, 'file'))).toEqual(['/fixture/assets/second.png', '/fixture/assets/first.png'])
    const save = calls.find(args => args[0] === 'node' && args[1] === 'create')!
    expect(save.slice(0, 3)).toEqual(['node', 'create', 'video'])
    expect(value(save, 'duration')).toBe('15')
    expect(value(save, 'prompt')).toBe(job.input.prompt)
    expect(value(save, 'mode')).toBe('m2v')
    expect(save.flatMap((arg, i) => arg === '--ref' ? [save[i + 1]] : [])).toEqual(uploads.map(args => `res:${value(args, 'resource-id')}`))
    options.credits = 55
    const changed = await runDreamina(project, { ...job, ...priced }, 'confirm', runner)
    expect(changed.status).toBe('quoted')
    expect(changed.quote).toContain('55 积分')
    expect(commands()).not.toContain('node confirm')
    const sent = await runDreamina(project, { ...job, ...changed }, 'confirm', runner)
    expect(sent.status).toBe('submitted')
    expect(value(calls.find(args => args[1] === 'confirm')!, 'credit-ceiling')).toBe('55')
    expect(value(calls.at(-1)!, 'submit-id')).toBe(priced.remote?.submitId)
    expect(value(calls.at(-1)!, 'credit-token')).toBe('ephemeral')
    expect(JSON.stringify(sent)).not.toContain('ephemeral')
    expect(calls.every(args => args.includes('--non-interactive') && !args.includes('--yes') && !args.includes('--run'))).toBe(true)
    options.operation = 'succeeded'
    const mismatch = await runDreamina(project, { ...job, ...sent }, 'status', runner)
    expect(mismatch.status).toBe('unknown')
    expect(mismatch.remote?.resourceId).toBeUndefined()
    options.media = 'video'
    const ready = await runDreamina(project, { ...job, ...sent }, 'status', runner)
    expect(ready).toMatchObject({ status: 'submitted', remote: { resourceId: id, mode: 'm2v' } })
    expect(ready.file).toBeUndefined()
    expect(ready.error).toContain('导出')
    options.operation = 'pending'
    expect((await runDreamina(project, { ...job, ...ready }, 'status', runner)).status).toBe('unknown')
    expect(commands()).not.toContain('resource download')
  })

  it('maps the exact alias, parameters and single output to the saved request and keeps the canonical model on confirmation', async () => {
    const { runner, calls, commands } = fixture('t2v')
    const job = draft({ kind: 'video', model: '画笔', ratio: '16:9', resolution: '1080p', duration: 12 })
    const priced = { ...job, ...await runDreamina(project, job, 'confirm', runner) }
    expect(calls.find(args => args[1] === 'find')?.slice(0, 5)).toEqual(['model', 'find', '画笔', '--type', 'video'])
    const save = calls.find(args => args[2] === 'video')!
    expect(['mode', 'model', 'ratio', 'resolution', 'duration', 'count'].map(key => value(save, key)))
      .toEqual(['t2v', 'fixture', '16:9', '1080p', '12', '1'])
    expect(priced.quote).toContain('画笔 → fixture')
    const changed = await runDreamina(project, { ...priced, input: { ...job.input, prompt: '不同的文字' } }, 'confirm', runner)
    expect(changed.status).toBe('draft')
    expect(commands()).not.toContain('node confirm')
    const sent = await runDreamina(project, { ...priced, input: { ...job.input, model: priced.remote?.model } }, 'confirm', runner)
    expect(sent.status).toBe('submitted')
    expect(commands().filter(key => key === 'model find')).toHaveLength(1)
  })

  it('never adopts a different draft version on price alone, from the first quote through later clicks', async () => {
    const { runner, commands, options } = fixture()
    const job = draft()
    const priced = { ...job, ...await runDreamina(project, job, 'confirm', runner) }
    options.draftVersion++
    for (const original of [job, priced]) {
      const stale = { ...original, ...await runDreamina(project, original, 'confirm', runner) }
      expect(stale).toMatchObject({ status: 'draft', remote: { draftVersion: '3', submitId: job.remote?.submitId } })
      expect(stale.remote?.ceiling).toBeUndefined()
      const retried = await runDreamina(project, stale, 'confirm', runner)
      expect(retried.status).toBe('draft')
      expect(retried.quote).toBeUndefined()
    }
    expect(commands()).not.toContain('node confirm')
    expect(commands()).not.toContain('node run')
  })

  it('distinguishes edits to another node from changes to the saved prompt and rechecks the confirmation version', async () => {
    const { runner, commands, options } = fixture()
    const job = draft()
    const generation = { model: 'fixture', mode: 't2i', prompt: job.input.prompt }
    const saved = { nodeId: job.remote?.nodeId, generation }
    const readback: DreaminaRunner = async args => {
      if (args[0] === 'node' && args[1] === 'create') return ok({ node: saved, mutation: { savedDraftVersion: 3 } })
      if (args[1] === 'show') return ok({ items: [{ state: 'FOUND', node: saved }] })
      if (args[1] === 'confirm') return ok({ draftVersion: 5, creditCeiling: 42, creditConfirmationToken: 'ephemeral' })
      return runner(args)
    }
    const priced = { ...job, ...await runDreamina(project, job, 'confirm', readback) }
    options.draftVersion++
    const renewed = { ...job, ...await runDreamina(project, priced, 'confirm', readback) }
    expect(renewed).toMatchObject({ status: 'quoted', remote: { draftVersion: '4' } })
    const changed = await runDreamina(project, renewed, 'confirm', readback)
    expect(changed.status).toBe('draft')
    expect(JSON.stringify(changed)).not.toContain('ephemeral')
    options.draftVersion++
    generation.prompt = '修改了原节点'
    const stale = await runDreamina(project, { ...job, ...changed }, 'confirm', readback)
    expect(stale.status).toBe('draft')
    expect(stale.remote?.draftVersion).toBe('4')
    expect(commands()).not.toContain('node run')
    expect((await runDreamina(project, job, 'confirm', readback)).error).toContain('描述')
  })

  it('drops a ceiling-only token if the draft changes during confirmation', async () => {
    const { runner, options, commands } = fixture()
    const job = draft()
    const priced = await runDreamina(project, job, 'confirm', runner)
    const changed = await runDreamina(project, { ...job, ...priced }, 'confirm', args => {
      if (args[1] === 'confirm') options.draftVersion++
      return runner(args)
    })
    expect(changed).toMatchObject({ status: 'draft', remote: { draftVersion: '3' } })
    expect(JSON.stringify(changed)).not.toContain('ephemeral')
    expect(commands()).not.toContain('node run')
  })

  it('requires the original submit ID, ignores unsubmitted status reads and only downloads the reviewed resource', async () => {
    const { runner, calls, options, commands } = fixture()
    const job = draft()
    expect((await runDreamina(project, { ...job, remote: undefined }, 'confirm', runner)).error).toContain('标识')
    await runDreamina(project, job, 'status', runner)
    expect(calls).toHaveLength(0)
    const priced = { ...job, ...await runDreamina(project, job, 'confirm', runner) }
    expect(priced.remote?.submitId).toBe(job.remote?.submitId)
    expect(priced.remote?.model).toBe('fixture')
    calls.length = 0
    await runDreamina(project, priced, 'status', runner)
    expect(calls).toHaveLength(0)
    const sent = { ...job, status: 'submitted' as const }
    options.operation = 'succeeded'
    expect((await runDreamina(project, sent, 'confirm', runner)).remote?.resourceId).toBe(id)
    const changed = await runDreamina(project, { ...sent, remote: { ...sent.remote, resourceId: 'old' } }, 'confirm', runner)
    expect(changed.status).toBe('unknown')
    expect(commands()).not.toContain('resource download')
    expect(commands()).not.toContain('node run')
  })

  it('uses paginated voice names for TTS, never a model or a duration; music uses both', async () => {
    const { runner, calls } = fixture('music')
    const speech = draft({ kind: 'audio', mode: 'tts', voice: '音色乙', duration: 15 })
    const quote = await runDreamina(project, speech, 'confirm', runner)
    expect(quote.status).toBe('quoted')
    expect(quote.quote).toContain('时长由即梦决定')
    expect(calls.find(args => args.includes('--model'))).toEqual(expect.arrayContaining(['--offset', '17', '--model', 'speaker']))
    const audio = calls.find(args => args[2] === 'audio')!
    expect(value(audio, 'voice-name')).toBe('音色乙')
    expect(audio).not.toContain('--model')
    expect(audio).not.toContain('--duration')
    calls.length = 0
    const music = draft({ kind: 'audio', mode: 'music', model: 'fixture', duration: 12 })
    expect((await runDreamina(project, music, 'confirm', runner)).status).toBe('quoted')
    const create = calls.find(args => args[2] === 'audio')!
    expect(value(create, 'model')).toBe('fixture')
    expect(value(create, 'duration')).toBe('12')
    expect(create).not.toContain('--voice-name')
  })

  it('stops before upload when an effect, a requested model or an exact duration is unavailable', async () => {
    const { runner, commands } = fixture('t2v')
    for (const job of [draft({ kind: 'audio', mode: 'sfx' }), draft({ kind: 'video', model: 'alias' }), draft({ kind: 'video', duration: 15.5 })]) {
      expect((await runDreamina(project, job, 'confirm', runner)).error).toBeTruthy()
    }
    expect(commands()).not.toContain('canvas create')
    expect(commands()).not.toContain('node create')
  })

  it('does not invent a quote from a partial estimate and reuses the saved draft on retry', async () => {
    const job = draft()
    const { runner, commands } = fixture()
    const incomplete: DreaminaRunner = args => args[1] === 'quote'
      ? Promise.resolve(ok({ items: [{ nodeId: value(args, 'node-id'), error: { serviceCode: 2 } }], totalMaxCredits: 0 }))
      : runner(args)
    const unpriced = await runDreamina(project, job, 'confirm', incomplete)
    expect(unpriced.status).toBe('draft')
    expect(unpriced.quote).toBeUndefined()
    const priced = await runDreamina(project, { ...job, ...unpriced }, 'confirm', runner)
    expect(priced.status).toBe('quoted')
    expect(priced.remote?.nodeId).toBe(unpriced.remote?.nodeId)
    expect(commands().filter(x => x === 'node create')).toHaveLength(1)
    expect(commands()).not.toContain('node run')
  })

  it('recovers an accepted item from an interrupted CLI response and never equates an empty resource list with delivery', async () => {
    const { runner, commands } = fixture()
    const job = draft()
    const priced = await runDreamina(project, job, 'confirm', runner)
    const interrupted: DreaminaRunner = async args => {
      if (args[1] === 'run') return { exitCode: 20, stdout: JSON.stringify({ schemaVersion: '1', ok: false,
        error: { class: 'operation_incomplete', requiredAction: 'resume' },
        partialData: { items: [{ state: 'ACCEPTED', nodeId: value(args, 'node-id'), submitId: value(args, 'submit-id') }] }
      }) }
      if (args[0] === 'operation') return ok({ operationRef: args[2], state: 'succeeded', resources: [] })
      return runner(args)
    }
    const sent = await runDreamina(project, { ...job, ...priced }, 'confirm', interrupted)
    expect(sent.status).toBe('submitted')
    const uncertain = await runDreamina(project, { ...job, ...sent }, 'status', interrupted)
    expect(uncertain.status).toBe('unknown')
    expect(uncertain.remote?.submitId).toBe(priced.remote?.submitId)
    expect(commands().filter(x => x === 'node confirm')).toHaveLength(1)
    expect(commands()).not.toContain('resource download')
  })

  it('keeps a possible charge query-only, even for exit 10 followed by an absent submission', async () => {
    const { runner } = fixture()
    const job = draft()
    let runs = 0
    const interrupted: DreaminaRunner = async args => {
      if (args[1] === 'run') {
        runs++
        return { exitCode: 10, stdout: JSON.stringify({ ok: false, schemaVersion: '1',
          error: { localStorage: { submissionPhase: 'after_submit' } } }) }
      }
      if (args[0] === 'operation') {
        expect(args[2]).toBe(job.remote?.submitId)
        return ok({ operationRef: args[2], state: 'succeeded', submission: { state: 'absent' }, resources: [{ resourceId: id, state: 'succeeded' }] })
      }
      return runner(args)
    }
    const priced = await runDreamina(project, job, 'confirm', interrupted)
    const sent = await runDreamina(project, { ...job, ...priced }, 'confirm', interrupted)
    expect(sent).toMatchObject({ status: 'unknown', remote: { ceiling: '42' } })
    const check = await runDreamina(project, { ...job, ...sent }, 'status', interrupted)
    expect(check).toMatchObject({ status: 'unknown', remote: { submitId: job.remote?.submitId } })
    await runDreamina(project, { ...job, ...check }, 'confirm', interrupted)
    expect(runs).toBe(1)
  })

  it('keeps the same submission after a lost response, reads status without writing and collects a verified local file only on confirmation', async () => {
    const { runner, calls, commands, options } = fixture()
    const job = draft()
    const priced = await runDreamina(project, job, 'confirm', runner)
    options.loseResponse = true
    const sent = await runDreamina(project, { ...job, ...priced }, 'confirm', runner)
    expect(sent.status).toBe('unknown')
    expect(JSON.stringify(sent)).not.toContain('ephemeral')
    calls.length = 0
    const pending = await runDreamina(project, { ...job, ...sent }, 'status', runner)
    expect(pending.status).toBe('submitted')
    expect(calls.at(-1)?.slice(0, 5)).toEqual(['operation', 'status', priced.remote?.submitId, '--project-id', id])
    options.operation = 'succeeded'
    const ready = await runDreamina(project, { ...job, ...pending }, 'status', runner)
    expect(ready.remote?.resourceId).toBe(id)
    expect(ready.file).toBeUndefined()
    expect(commands()).not.toContain('resource download')
    const dir = await mkdtemp(join(tmpdir(), 'creation-dreamina-'))
    try {
      const open = { ...project, entry: { ...project.entry, file: join(dir, 'project.oneironproj') } }
      const result = await runDreamina(open, { ...job, ...ready }, 'confirm', runner)
      expect(result.status).toBe('done')
      expect(result.file).toMatch(/^\/.*\/original.png$/)
      expect(result.remote?.sha256).toBe('test-digest')
      expect(commands()).not.toContain('node run')
      expect(commands()).not.toContain('node confirm')
    } finally { await rm(dir, { recursive: true, force: true }) }
  })
})
