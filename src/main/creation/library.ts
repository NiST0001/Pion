import { existsSync, readFileSync } from 'node:fs'
import { stat } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import type { Asset, OpenProject, ProjectEntry, Sequence } from '../../shared/creation'
import type { CreationProjects } from './projects'

type Recent = Pick<Asset, 'id' | 'name' | 'updatedAt' | 'thumbnail'> & {
  projectId: string; projectName: string; kind: 'image' | 'video' | 'entity'; revision?: number
}

// The preview follows the original across renames. Legacy assets use their initial path.
type Previews = Record<string, Pick<Asset, 'thumbnail' | 'waveform' | 'waveforms'>>
export const previewFile = (entry: ProjectEntry) => resolve(dirname(entry.file), 'Cache', 'previews.json')

export function readPreviews(entry: ProjectEntry): Previews {
  const file = previewFile(entry)
  if (!existsSync(file)) return {}
  try { return JSON.parse(readFileSync(file, 'utf8')) }
  catch { return {} }
}

// A package can have the original image but no preview cache. Only the display copy uses absolute paths.
export function projectView({ entry, project }: OpenProject, previews = readPreviews(entry)): OpenProject {
  const root = dirname(entry.file)
  const assets = project.assets.map(asset => {
    const cached = previews[asset.previewKey ?? asset.path]
    const preview = cached?.thumbnail || asset.thumbnail || (asset.kind === 'image' && asset.path)
    if (!preview && !cached?.waveform && !cached?.waveforms) return asset
    return { ...asset, ...(preview && { thumbnail: resolve(root, preview) }),
      ...(cached?.waveform && { waveform: cached.waveform }), ...(cached?.waveforms && { waveforms: cached.waveforms }) }
  })
  return { entry, project: { ...project, assets } }
}

function projectItems({ project }: OpenProject): Recent[] {
  const recent: Recent[] = []
  const add = (kind: Recent['kind'], { id, name, updatedAt }: Pick<Recent, 'id' | 'name' | 'updatedAt'>, thumbnail?: string) => {
    recent.push({ projectId: project.id, projectName: project.name, kind, id, name, updatedAt,
      ...(kind === 'video' && { revision: project.revision }), ...(thumbnail && { thumbnail }) })
  }
  const previews = new Map<string, string>()
  const preview = (id?: string) => id && previews.get(id)
  for (const asset of project.assets) {
    if (asset.thumbnail) previews.set(asset.id, asset.thumbnail)
    if (asset.kind === 'image' && (asset.folderId === 'image' || asset.folderId === 'output:image' || asset.links?.some(id => id === 'image' || id === 'output:image'))) add('image', asset, asset.thumbnail)
  }
  // Video cards open editable sequences, not video files or generation tasks.
  for (const sequence of project.sequences) {
    let cover = preview(sequence.coverId)
    for (const lane of sequence.tracks) {
      if (cover) break
      if (lane.hidden || lane.kind === 'audio' || lane.kind === 'aiAudio') continue
      for (const track of [lane, ...lane.generations ?? []]) {
        if (track.hidden) continue
        if (!track.preview) cover = preview(track.selectedId)
        cover ||= preview(track.frames?.[0]?.assetId) || preview(track.clips[0]?.assetId) || preview(track.versions?.at(-1))
        if (cover) break
      }
    }
    add('video', sequence, cover)
  }
  const fields = new Map(project.types.map(type => [type.id, type.fields.filter(field => field.kind === 'image')]))
  for (const entity of project.entities) {
    let cover: string | undefined
    for (const look of [entity, ...entity.variants]) {
      cover = preview(look.coverId) || preview(look.assetIds?.find(preview))
      if (cover) break
      for (const field of fields.get(entity.typeId) ?? []) {
        const value = look.values?.[field.name]
        if (typeof value === 'string') cover = preview(value)
        if (cover) break
      }
      if (cover) break
    }
    add('entity', entity, cover)
  }
  return recent
}

// A gallery visit owns just the local preview path. It neither opens the editor nor changes recency.
export async function hoverPreview(projects: CreationProjects, args: Record<string, unknown>): Promise<string | null> {
  const open = await projects.open(String(args.projectId))
  if (args.revision !== open.project.revision) return null
  const target = args.sequenceId === undefined
    ? open.project.assets.find(asset => asset.id === args.assetId && asset.kind === 'video')
    : open.project.sequences.find(sequence => sequence.id === args.sequenceId)
  if (!target) return null
  const { hoverMovie } = await import('./media')
  return hoverMovie(open, target)
}

// Keep only the cards, scoped to the owning workspace. The registry supplies fresh ordering and openedAt.
interface Gallery { file: string; stamp: string; name: string; items: Recent[] }
const galleries = new WeakMap<CreationProjects, Map<string, Gallery>>()

async function stamp(file: string): Promise<string> {
  const info = await stat(file, { bigint: true })
  return [info.dev, info.ino, info.size, info.mtimeNs, info.ctimeNs].join(':')
}

async function galleryStamp(entry: ProjectEntry) {
  const [document, previews] = await Promise.all([stamp(entry.file), stamp(previewFile(entry)).catch(() => '')])
  return { key: `${document}/${previews}`, previews }
}

// One read-only index per workspace. Scrolling a large project should not parse its
// entire document and history for every visible thumbnail.
const posterIndex = new WeakMap<CreationProjects, { stamp: string; open: OpenProject; videos: Map<string, Sequence> }>()

export async function sequencePoster(projects: CreationProjects, entry: ProjectEntry, revision: number, sequenceId: string) {
  const { key } = await galleryStamp(entry)
  let index = posterIndex.get(projects)
  if (index?.open.entry.file !== entry.file || index.stamp !== key) {
    const open = projectView(await projects.readEntry(entry))
    index = { open, stamp: key, videos: new Map(open.project.sequences.map(seq => [seq.id, seq])) }
    posterIndex.set(projects, index)
  }
  const sequence = index.videos.get(sequenceId)
  if (!sequence || index.open.project.id !== entry.id || index.open.project.revision !== revision) return null
  const { videoPoster } = await import('./media')
  return videoPoster(index.open, sequence)
}

export async function libraryHome(projects: CreationProjects): Promise<{ entries: ProjectEntry[]; recent: unknown[]; notice?: string }> {
  const entries = await projects.list()
  const previous = galleries.get(projects)
  const current = new Map<string, Gallery>()
  const recent: Recent[] = []
  const missing: string[] = []
  // Reading the gallery never touches openedAt. GPUI applies recentLimit only to the project picker.
  for (const [index, entry] of entries.entries()) {
    try {
      const { key, previews } = await galleryStamp(entry)
      let gallery = previous?.get(entry.id)
      if (gallery?.file !== entry.file || gallery.stamp !== key) {
        const open = await projects.readEntry(entry)
        const items = projectItems(projectView(open, previews ? readPreviews(entry) : {}))
        gallery = { file: entry.file, stamp: key, name: open.project.name, items }
      }
      current.set(entry.id, gallery)
      entries[index] = { ...entry, name: gallery.name }
      for (const item of gallery.items) recent.push(item)
    } catch {
      missing.push(entry.name)
    }
  }
  galleries.set(projects, current)
  recent.sort((a, b) => b.updatedAt - a.updatedAt)
  return { entries, recent, ...(missing.length && { notice: `工程缺失或无法读取：${missing.join('、')}。请检查文件或选择「管理 → 重定位」。` }) }
}
