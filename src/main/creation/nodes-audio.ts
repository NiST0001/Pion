import { randomUUID } from 'node:crypto'
import { mkdir, rm } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import type { CreationGuard, OpenProject } from '../../shared/creation'
import { importRendered } from './assets'
import { canvasFolder } from './folders'
import { findNode, nodeInputs } from './nodes'
import { renderSound } from './render'

export async function renderNodeAudio(open: OpenProject, id: unknown, concatenate: boolean, guard: CreationGuard) {
  const node = findNode(open.project, id)
  if (node.kind !== 'audio' || !node.inputs.length) throw new Error('请先连接音频或有声视频')
  let length = 0
  const clips = nodeInputs(open.project, node).map((a, i) => {
    if (a.kind === 'image' || a.audioStreams === 0 || !a.duration) throw new Error(`请检查「${a.name}」的音轨和时长`)
    const start = concatenate ? length : 0
    const duration = Math.round(a.duration * 48000)
    length = Math.max(length, start + duration)
    return { id: String(i), assetId: a.id, start, duration, offset: 0 }
  })
  const file = join(dirname(open.entry.file), 'Cache', `${randomUUID()}.wav`)
  await mkdir(dirname(file), { recursive: true })
  try {
    await renderSound(open, clips, length, file)
    guard()
    const action = clips.length === 1 ? '提取音频' : concatenate ? '拼接' : '混音'
    const result = await importRendered(open, file, canvasFolder(node.canvasId), `${action} · ${open.project.assets.length + 1}`)
    node.assetId = result.id
    // Local renders are project edits, not provider jobs. Keep earlier takes when the pin changes.
    node.audioOutputs ??= []
    node.audioOutputs.push({ assetId: result.id, createdAt: result.updatedAt })
  } finally {
    await rm(file, { force: true })
  }
}
