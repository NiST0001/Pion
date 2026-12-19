import { randomUUID } from 'node:crypto'
import type { Asset, CreationProject, GenerationJob } from '../../shared/creation'

import { ai, sources } from './lanes'

// Each original has one primary directory; links only add library entries.
// Managed folders follow the owning object, even for names containing '/' or repeated titles.
export const defaultCanvas = { id: 'default', name: '画布 1' }
export const videoFolder = (id: string) => `video:${id}`
export const canvasFolder = (id = defaultCanvas.id) => `canvas:${id}`
const ordinary = (name: string) => `folder:${name}`
export const primary = (a: Asset) => a.folderId ?? ordinary(a.folder)

export const imageOutput = 'output:image'
export const nodeOutput = (id: string) => `output:node:${id}`
export const clipOutput = (sequence: string, id: string) => `output:video:${encodeURIComponent(sequence)}/${id}`

// Keep display titles intact when translating generated names and imported packages to disk.
export function diskName(name: string) {
  if (process.platform !== 'win32') return name
  return name.replace(/[<>:"|?*\x00-\x1f]/g, '_').replace(/[. ]+$/, '_')
    .replace(/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?=\.|$)/i, '_$1')
}

export function diskKey(name: string) {
  return process.platform === 'win32' || process.platform === 'darwin' ? name.normalize().toLowerCase() : name
}

// Shortcuts are navigation entries only; disk paths follow real parents.
export function assetLayout(project: CreationProject) {
  const folders = new Map<string, string>(), directories = new Map<string, string>()
  const tree: { id: string; parent: string; name: string; group: boolean; destination?: string; shortcut?: boolean }[] = []
  const used = new Set<string>()
  function add(parent: string, id: string, name: string, title?: string, destination?: string) {
    const component = diskName(name.replace(/[\\/<>:"|?*\x00-\x1f]/g, '_').trim().replace(/^\.{1,2}$/, '_') || '_')
    const base = (directories.get(parent) ?? 'assets') + '/' + component
    let path = base
    for (let n = 2; used.has(diskKey(path)); n++) path = base + ' (' + n + ')'
    used.add(diskKey(path))
    directories.set(id, path)
    if (title !== undefined) folders.set(id, title)
    tree.push({ id, parent, name: path.slice(path.lastIndexOf('/') + 1), group: title === undefined, destination })
  }
  function module(parent: string, key: string, name: string, title: string) {
    const group = 'group:' + key
    add(parent, group, name, undefined, key)
    add(group, key, '素材', title + '/素材')
    if (key === 'image') add(group, imageOutput, '输出', '图像/输出')
    else add(group, 'outputs:' + key, '输出')
  }
  module('', 'image', '图像', '图像')
  if (project.sequences.length) add('', 'video:', '视频')
  for (const video of project.sequences) {
    const key = videoFolder(video.id), title = '视频/' + video.name
    module('video:', key, video.name, title)
    for (const clip of sources(video).filter(ai)) {
      add('outputs:' + key, clipOutput(video.id, clip.id), clip.name, title + '/输出/' + clip.name)
    }
  }
  const canvases = project.nodeCanvases ?? [defaultCanvas]
  if (canvases.length) add('', 'canvas:', '画布')
  for (const canvas of canvases) module('canvas:', canvasFolder(canvas.id), canvas.name, '画布/' + canvas.name)
  const names = new Map(canvases.map(c => [c.id, c.name]))
  for (const entry of project.retainedOutputs ?? []) {
    if (names.has(entry.canvasId)) add('outputs:' + canvasFolder(entry.canvasId), entry.id, entry.name,
      '画布/' + names.get(entry.canvasId) + '/输出/' + entry.name)
  }
  const counts = new Map<string, number>()
  for (const node of project.nodes ?? []) {
    const canvas = node.canvasId ?? defaultCanvas.id
    const index = (counts.get(canvas) ?? 0) + 1
    counts.set(canvas, index)
    const name = node.name || String(index).padStart(2, '0') + '  ' + ({ image: '图像', video: '视频', audio: '音频' })[node.kind]
    add('outputs:' + canvasFolder(canvas), nodeOutput(node.id), name, '画布/' + names.get(canvas) + '/输出/' + name)
  }
  const ordinaryNames = new Set(project.libraryFolders)
  for (const a of project.assets) {
    if (!a.folderId && a.folder) ordinaryNames.add(a.folder)
    for (const link of a.links ?? []) if (link.startsWith('folder:') && link !== 'folder:') ordinaryNames.add(link.slice(7))
  }
  folders.set('folder:', '')
  directories.set('folder:', 'assets')
  const locations = new Map(project.folderLocations?.map(f => [f.id, f]))
  const pending = new Set([...ordinaryNames].sort().map(ordinary))
  for (const id of locations.keys()) pending.add(id)
  const attach = (id: string) => {
    if (!pending.delete(id)) return
    const location = locations.get(id)
    const parent = location?.parent ?? 'folder:'
    if (pending.has(parent)) attach(parent)
    const root = folders.has(parent) ? parent : 'folder:'
    const name = location?.name ?? id.slice(7)
    add(root === 'folder:' ? '' : root, id, name, '')
    folders.set(id, directories.get(id)!.slice('assets/'.length))
  }
  for (const id of pending) attach(id)
  for (const link of project.folderLinks ?? []) {
    if (!folders.has(link.id) || !folders.has(link.parent)) continue
    tree.push({ id: link.id, parent: link.parent === 'folder:' ? '' : link.parent,
      name: directories.get(link.id)!.split('/').pop()!, group: false, shortcut: true })
  }
  return { folders, directories, tree }
}

export const assetFolders = (project: CreationProject) => assetLayout(project).folders
export const assetDirectories = (project: CreationProject) => assetLayout(project).directories

function folderName(layout: ReturnType<typeof assetLayout>, parent: string, value: string, except?: string) {
  const name = value.trim()
  if (!name || name === '.' || name === '..' || /[\\/<>:"|?*\x00-\x1f]/.test(name)) throw new Error('请填写有效的文件夹名称')
  const target = layout.directories.get(parent) + '/' + diskName(name)
  if (!layout.folders.has(parent)) throw new Error('请重新选择目标目录')
  if ([...layout.directories].some(([id, path]) => id !== except && diskKey(path) === diskKey(target))) throw new Error('已有同名素材文件夹')
  return name
}

export function createAssetFolder(project: CreationProject, value: string, parent = 'folder:') {
  const layout = assetLayout(project)
  const name = folderName(layout, parent, value)
  const key = layout.folders.has(ordinary(name)) ? randomUUID() : name
  const folders = project.libraryFolders ??= []
  folders.push(key)
  const id = ordinary(key)
  if (parent !== 'folder:' || key !== name) {
    const locations = project.folderLocations ??= []
    locations.push({ id, parent, name })
  }
  return id
}

export function folderBranch(project: CreationProject, id: string) {
  const layout = assetLayout(project)
  const item = layout.tree.find(t => t.id === id && !t.shortcut)
  if (!item || !id.startsWith('folder:')) throw new Error('请重新选择自建文件夹')
  const branch = new Set([id])
  for (const f of layout.tree) if (!f.shortcut && branch.has(f.parent)) branch.add(f.id)
  return { layout, item, branch }
}

export function editFolder(project: CreationProject, args: Record<string, unknown>) {
  const id = String(args.id)
  const { layout, item, branch } = folderBranch(project, id)
  const original = item.parent || 'folder:'
  const parent = args.action === 'rename' ? original : String(args.parent)
  if (args.action === 'unlink') {
    project.folderLinks = project.folderLinks?.filter(l => l.id !== id || l.parent !== parent)
    return
  }
  if (!layout.folders.has(parent) || branch.has(parent)) throw new Error('请选择文件夹以外的目标目录')
  if (args.action === 'link') {
    const links = project.folderLinks ??= []
    if (parent !== original && !links.some(l => l.id === id && l.parent === parent)) links.push({ id, parent })
    return
  }
  if (args.action !== 'move' && args.action !== 'rename') throw new Error('请选择文件夹操作')
  const name = folderName(layout, parent, args.action === 'rename' ? String(args.name ?? '') : item.name, id)
  project.folderLocations = [...(project.folderLocations ?? []).filter(f => f.id !== id), { id, parent, name }]
  if (project.folderLinks) project.folderLinks = project.folderLinks.filter(l => l.id !== id || l.parent !== parent)
}

export function forgetFolders(project: CreationProject, branch: Set<string>) {
  project.libraryFolders = project.libraryFolders?.filter(name => !branch.has(ordinary(name)))
  project.folderLocations = project.folderLocations?.filter(f => !branch.has(f.id))
  project.folderLinks = project.folderLinks?.filter(l => !branch.has(l.id) && !branch.has(l.parent))
  for (const asset of project.assets) if (asset.links) links(asset, asset.links.filter(key => !branch.has(key)))
  for (const entity of project.entities) if (entity.links) entity.links = entity.links.filter(key => !branch.has(key))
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
  if (id === ordinary(path)) delete asset.folderId
  else asset.folderId = id
  if (asset.links) linkAsset(asset, id, true)
}

// Rebase and history restoration can remove a canvas that has received new results.
// Retire only that directory. Keep the asset and every other destination.
export function reconcileFolders(project: CreationProject) {
  const folders = assetFolders(project)
  if (project.folderLinks) project.folderLinks = project.folderLinks.filter(l => folders.has(l.parent) && folders.has(l.id))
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
    const kept = asset.links && [...new Set(asset.links.filter(key => key !== id && folders.has(key)))]
    if (id === home && asset.folder === path && kept?.length === asset.links?.length) return asset
    const copy = { ...asset }
    placeAsset(copy, { id, path })
    links(copy, kept ?? [])
    return copy
  })
}

export function resultFolder(job: GenerationJob) {
  if (job.nodeId) return nodeOutput(job.nodeId)
  if (job.input.sequenceId && job.input.trackId) return clipOutput(job.input.sequenceId, job.input.trackId)
  return job.input.kind === 'image' ? imageOutput : undefined
}

export function codexPath(project: CreationProject, job: GenerationJob) {
  const dir = assetDirectories(project).get(resultFolder(job) ?? '') ?? 'assets'
  return `${dir}/${job.id}.png`
}

// A single-asset transfer carries no source canvas or unrelated video into the destination.
export function transferFolders(asset: Asset, videos: Map<string, { id: string }>, child: (parent: string, id: string) => string) {
  const remap = (key: string) => {
    if (key.startsWith('canvas:') || key.startsWith('output:node:')) return
    if (key.startsWith('output:video:')) {
      const slash = key.indexOf('/')
      const target = videos.get(decodeURIComponent(key.slice('output:video:'.length, slash)))
      return target && clipOutput(target.id, child(target.id, key.slice(slash + 1)))
    }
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
