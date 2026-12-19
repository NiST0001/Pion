import type { Asset, CreationProject, GenerationJob } from '../../shared/creation'

// Each original has one primary directory; links only add library entries.
// Managed folders follow the owning object, even for names containing '/' or repeated titles.
export const defaultCanvas = { id: 'default', name: '画布 1' }
export const videoFolder = (id: string) => `video:${id}`
export const canvasFolder = (id = defaultCanvas.id) => `canvas:${id}`
const ordinary = (name: string) => `folder:${name}`
export const primary = (a: Asset) => a.folderId ?? ordinary(a.folder)

export function assetFolders(project: CreationProject) {
  const folders = new Map([['image', '图像']])
  for (const video of project.sequences) folders.set(videoFolder(video.id), `视频/${video.name}`)
  for (const canvas of project.nodeCanvases ?? [defaultCanvas]) folders.set(canvasFolder(canvas.id), `画布/${canvas.name}`)
  const names = new Set(['', ...(project.libraryFolders ?? [])])
  for (const a of project.assets) {
    if (!a.folderId) names.add(a.folder)
    for (const link of a.links ?? []) if (link.startsWith('folder:')) names.add(link.slice(7))
  }
  for (const name of [...names].sort()) folders.set(ordinary(name), name)
  return folders
}

// Keep display titles intact when translating generated names and imported packages to disk.
export function diskName(name: string) {
  if (process.platform !== 'win32') return name
  return name.replace(/[<>:"|?*\x00-\x1f]/g, '_').replace(/[. ]+$/, '_')
    .replace(/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?=\.|$)/i, '_$1')
}

export function diskKey(name: string) {
  return process.platform === 'win32' || process.platform === 'darwin' ? name.normalize().toLowerCase() : name
}

// One mapping for disk writes, project edits and the library breadcrumb.
export function assetDirectories(project: CreationProject) {
  const paths = new Map<string, string>()
  const used = new Set<string>()
  const component = (name: string) => diskName(name.replace(/[\\/<>:"|?*\x00-\x1f]/g, '_').trim().replace(/^\.{1,2}$/, '_') || '_')
  for (const [id, title] of assetFolders(project)) {
    const base = id === 'image' ? 'assets/图像'
      : id.startsWith('video:') ? 'assets/视频/' + component(title.slice('视频/'.length))
      : id.startsWith('canvas:') ? 'assets/画布/' + component(title.slice('画布/'.length))
      : title ? 'assets/文件夹/' + component(title) : 'assets'
    let path = base
    for (let n = 2; used.has(diskKey(path)); n++) path = `${base} (${n})`
    used.add(diskKey(path))
    paths.set(id, path)
  }
  return paths
}

export function createAssetFolder(project: CreationProject, name: string) {
  name = name.trim()
  if (!name) throw new Error('请填写文件夹名称')
  if ([...assetFolders(project).values()].includes(name)) throw new Error('已有同名素材文件夹')
  const folders = project.libraryFolders ??= []
  folders.push(name)
}

export function assetDestination(project: CreationProject, id: unknown, name?: unknown) {
  const folders = assetFolders(project)
  if (typeof id === 'string') {
    const path = folders.get(id)
    if (path === undefined) throw new Error('请重新选择素材目录')
    return { id, path }
  }
  const path = typeof name === 'string' ? name.trim() : ''
  const matches = [...folders].filter(([, value]) => value === path)
  if (matches.length > 1) throw new Error('有同名目录，请按目录选择目标')
  return { id: matches[0]?.[0] ?? ordinary(path), path }
}

function links(asset: Asset, ids: string[]) {
  if (ids.length) asset.links = ids
  else delete asset.links
}

export function linkAsset(asset: Asset, id: string, remove = false) {
  if (remove) links(asset, (asset.links ?? []).filter(item => item !== id))
  else if (primary(asset) !== id && !asset.links?.includes(id)) (asset.links ??= []).push(id)
}

export function placeAsset(asset: Asset, { id, path }: { id: string; path: string }) {
  asset.folder = path
  if (id.startsWith('folder:')) delete asset.folderId
  else asset.folderId = id
  if (asset.links) linkAsset(asset, id, true)
}

// Rebase and history restoration can remove a canvas that has received new results.
// Retire only that directory. Keep the asset and every other destination.
export function reconcileFolders(project: CreationProject) {
  const folders = assetFolders(project)
  project.entities = project.entities.map(entity => {
    if (!entity.links) return entity
    const links = entity.links.filter(key => folders.has(key))
    if (links.length === entity.links.length) return entity
    const copy = { ...entity }
    if (links.length) copy.links = links
    else delete copy.links
    return copy
  })
  project.assets = project.assets.map(asset => {
    const home = primary(asset)
    const id = folders.has(home) ? home : ordinary('')
    const path = folders.get(id)!
    const kept = asset.links?.filter(key => key !== id && folders.has(key))
    if (id === home && asset.folder === path && kept?.length === asset.links?.length) return asset
    const copy = { ...asset }
    placeAsset(copy, { id, path })
    links(copy, kept ?? [])
    return copy
  })
}

export function resultFolder(project: CreationProject, job: GenerationJob) {
  if (job.nodeId) {
    const node = project.nodes?.find(n => n.id === job.nodeId)
    return job.canvasId || node ? canvasFolder(job.canvasId ?? node?.canvasId) : undefined
  }
  if (job.input.sequenceId) return videoFolder(job.input.sequenceId)
  return job.input.kind === 'image' ? 'image' : undefined
}

export function codexPath(project: CreationProject, job: GenerationJob) {
  const dir = assetDirectories(project).get(resultFolder(project, job) ?? '') ?? 'assets'
  return `${dir}/${job.id}.png`
}

// A single-asset transfer carries no source canvas or unrelated video into the destination.
export function transferFolders(asset: Asset, videos: Map<string, { id: string }>) {
  const remap = (key: string) => {
    if (key.startsWith('canvas:')) return
    if (!key.startsWith('video:')) return key
    const target = videos.get(key.slice(6))
    return target && videoFolder(target.id)
  }
  if (asset.folderId) {
    const id = remap(asset.folderId)
    if (id) asset.folderId = id
    else placeAsset(asset, { id: ordinary(''), path: '' })
  }
  if (asset.links) links(asset, asset.links.flatMap(key => remap(key) ?? []))
}
