import { mkdir, mkdtemp } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import type { Asset, GenerationInput, GenerationJob, MediaKind, OpenProject } from '../../../shared/creation'

export type VisualKind = 'image' | 'video'
type Field = 'model' | 'prompt' | 'ratio' | 'resolution' | 'duration' | 'seed' | 'generateAudio' | 'effort' | 'size' | 'quality'
export type Mapping = Record<VisualKind, {
  command: string
  fields: Partial<Record<Field, string>>
  references: Partial<Record<MediaKind, string>>
}>
export type Result = {
  status: 'draft' | 'submitted' | 'unknown' | 'failed'
  remote?: GenerationJob['remote']; error?: string; file?: string; files?: string[]
}

// A new receipt supersedes the last reading, including a missing percentage.
export function reportPercent(remote: Record<string, string>, value: unknown) {
  const n = typeof value === 'string' && /^\d+(?:\.\d+)?%?$/.test(value) ? parseFloat(value) : value
  if (typeof n === 'number' && n >= 0 && n <= 100) remote.progress = String(n)
  else delete remote.progress
}

// Bind only declared fields. A reference stays paired with its original and its position
// until the CLI emits a repeatable flag or the API groups uploaded URLs by media type.
export function mapRequest(mapping: Mapping, input: GenerationInput, assets: Asset[], root: string) {
  if (input.kind === 'audio') throw new Error('声音片段仅供本地编排')
  const route = mapping[input.kind]
  const fields: Record<string, string | number | boolean> = {}
  for (const [key, name] of Object.entries(route.fields)) {
    const value = input[key as Field]
    if (value != null && value !== '') fields[name] = value
  }
  const index = new Map(assets.map(item => [item.id, item]))
  const references = input.assetIds.map(id => {
    const asset = index.get(id)
    const name = asset && route.references[asset.kind]
    if (!asset || !name) throw new Error(`请核对参考素材：${id}`)
    return { name, file: resolve(root, asset.path), asset }
  })
  return { command: route.command, fields, references }
}

export async function downloadDirectory(open: OpenProject, provider: string) {
  const cache = join(dirname(open.entry.file), 'Cache')
  await mkdir(cache, { recursive: true })
  return mkdtemp(join(cache, `${provider}-`))
}
