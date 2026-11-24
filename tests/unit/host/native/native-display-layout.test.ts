import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { NativeDisplaySettingsStore } from '../../../../src/host/native/system/display-settings'
import { defaultDockLayout } from '../../../../src/shared/native-layout-migration'
import { projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'

const owned = async () => {}
const live = () => {}
const visibility = { projects: true, chat: true, review: true, terminal: false, gitCommitTree: true }
const expected = ({ layout, visibility }: Awaited<ReturnType<NativeDisplaySettingsStore['read']>>) => ({ layout, visibility })

it('accepts only canonical layout edits without rewriting the expected snapshot', () => {
  const layout = defaultDockLayout()
  const next = { layout, visibility }
  const parse = (params: unknown) => parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'display.layout.set', params }))
  for (const expected of [{ layout: null, visibility: {} }, { layout, visibility: { review: false } }]) {
    expect(parse({ expected, next }).params).toEqual({ expected, next })
  }
  const expected = { layout: null, visibility: {} }
  for (const params of [
    { expected: null, next },
    { expected: { ...expected, layout: { version: 3, root: { type: 'panel', panel: 'chat' } } }, next },
    { expected: { ...expected, visibility: { terminal: 'false' } }, next },
    { expected, next: { ...next, visibility: { ...visibility, chat: false } } },
    { expected, next: { ...next, layout: { ...layout, extra: true } } }
  ]) expect(() => parse(params)).toThrow(/Invalid agent parameters/)
})

it('adopts a migrated tree without writing, then persists explicit hidden leaves and resize across a fresh store', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pion-layout-'))
  try {
    const file = join(dir, 'pion-native-display.json')
    const old = { version: 1, slots: { projects: 'left', chat: 'center', review: 'right', terminal: 'bottom' } }
    const { display } = projectRendererDisplay({ version: 1, origin: 'synthetic', entries: [
      { key: 'pion:dock-layout-v1', version: 1, kind: 'layout', value: JSON.stringify(old) },
    ] })
    const original = JSON.stringify({ ...display, custom: { keep: true } })
    await writeFile(file, original)
    const store = new NativeDisplaySettingsStore(file)
    const source = await store.read('{}', owned)
    expect(await readFile(file, 'utf8')).toBe(original)
    const root = source.layout!.root
    expect(root.type).toBe('split')
    if (root.type !== 'split') throw new Error('missing split')
    const next = { layout: { version: 3 as const, root: { ...root, ratio: 0.53 } }, visibility }
    await expect(store.setLayout({ expected: expected(source), next }, owned, live)).resolves.toEqual({ version: 1, ...next })
    await store.shutdown()
    const restarted = new NativeDisplaySettingsStore(file)
    expect(expected(await restarted.read('{}', owned))).toEqual(next)
    const saved = JSON.parse(await readFile(file, 'utf8'))
    expect(saved.sourceSnapshot).toEqual(display.sourceSnapshot)
    expect(saved.layout).toEqual(display.layout)
    expect(saved.custom).toEqual({ keep: true })
    await restarted.shutdown()
  } finally { await rm(dir, { recursive: true, force: true }) }
})

it('does not publish defaults on absence or overwrite malformed or replaced sources', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pion-layout-'))
  try {
    const file = join(dir, 'pion-native-display.json')
    const store = new NativeDisplaySettingsStore(file)
    const absent = await store.read('{}', owned)
    expect(absent.state).toBe('absent')
    await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
    const params = { expected: expected(absent), next: { layout: defaultDockLayout(), visibility } }
    await writeFile(file, 'bad')
    await expect(store.setLayout(params, owned, live)).rejects.toThrow()
    await expect(store.read('{}', owned)).rejects.toThrow()
    await expect(store.setLayout(params, owned, live)).rejects.toThrow()
    expect(await readFile(file, 'utf8')).toBe('bad')
    await store.shutdown()
  } finally { await rm(dir, { recursive: true, force: true }) }
})
