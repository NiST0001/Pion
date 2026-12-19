import { dirname, join } from 'node:path'
import { expect, it } from 'vitest'
import { hasMediaTools, media, mediaRoot } from '../fixtures'
import { CreationWorkspace } from '../../../../src/main/creation/workspace'
import type { OpenProject } from '../../../../src/shared/creation'

it.runIf(hasMediaTools)('音频节点按线序拼接或同起点混音，提取视频第一路声音，结果可继续连接', async () => {
  const root = await mediaRoot('oneiron-node-audio-')
  const video = join(root, 'take.mkv'), audio = join(root, 'pad.wav')
  await media('-f', 'lavfi', '-i', 'color=s=16x16:r=10:d=0.5', '-f', 'lavfi', '-i', 'sine=440:d=0.5:r=48000',
    '-c:v', 'ffv1', '-c:a', 'pcm_s16le', video)
  await media('-f', 'lavfi', '-i', 'anullsrc=r=48000:d=0.25', audio)
  const workspace = new CreationWorkspace(join(root, 'profile'), root)
  let open: OpenProject
  async function run(op: string, args: Record<string, unknown> = {}) {
    const revision = open?.project.revision, projectId = open?.project.id
    open = await workspace.run({ op, args: { projectId, revision, ...args } }, () => {}) as OpenProject
  }
  await run('create', { directory: root, name: '录音' })
  await run('assets.import', { paths: [audio, video] })
  const [pad, scene] = open!.project.assets
  await run('nodes.edit', { edits: [
    { op: 'add', id: 'video', kind: 'video', x: 0, y: 0 }, { op: 'set', id: 'video', assetId: scene.id },
    { op: 'add', id: 'pad', kind: 'audio', x: 0, y: 200 }, { op: 'set', id: 'pad', assetId: pad.id },
    { op: 'add', id: 'mix', kind: 'audio', x: 300, y: 0 }, { op: 'connect', id: 'mix', from: 'pad' },
    { op: 'connect', id: 'mix', from: 'video' }
  ] })
  async function samples() {
    const output = open.project.assets.at(-1)!
    expect(output).toMatchObject({ kind: 'audio', id: open.project.nodes!.at(-1)!.assetId, folderId: `output:node:${open.project.nodes!.at(-1)!.id}` })
    const pcm = await media('-i', join(dirname(open.entry.file), output.path), '-ar', '8000', '-ac', '1', '-f', 's16le', '-')
    return [pcm.length / 2, pcm.subarray(320, 3200).some(Boolean), pcm.subarray(4800, 7200).some(Boolean)]
  }
  await run('nodes.audio', { nodeId: 'mix', join: true })
  expect(await samples()).toEqual([6000, false, true])
  await run('nodes.audio', { nodeId: 'mix', join: false })
  expect(await samples()).toEqual([4000, true, true])
  const outputs = open!.project.assets.slice(-2).map(a => ({ assetId: a.id, createdAt: a.updatedAt }))
  expect(open!.project.nodes!.at(-1)!.audioOutputs).toEqual(outputs)
  await run('nodes.edit', { edits: [{ op: 'add', kind: 'audio', id: 'next', x: 600, y: 0 },
    { op: 'connect', id: 'next', from: 'mix' }] })
  await run('nodes.audio', { nodeId: 'next' })
  expect(await samples()).toEqual([4000, true, true])
  await run('undo')
  expect(open!.project.nodes!.at(-1)!.assetId).toBeUndefined()
  expect(open!.project.jobs).toHaveLength(0)
  expect(open!.project.nodes!.at(-1)!.audioOutputs).toBeUndefined()
  expect(open!.project.nodes!.find(n => n.id === 'mix')?.audioOutputs).toEqual(outputs)
  await run('nodes.edit', { edits: [{ op: 'canvas.add', id: 'copy', name: '副本', from: 'default' }] })
  expect(open!.project.nodes!.filter(n => n.canvasId === 'copy').every(n => !n.audioOutputs)).toBe(true)
})
