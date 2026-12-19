import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { copyFile, link, mkdir, readdir, realpath, rmdir, stat, unlink } from 'node:fs/promises'
import { basename, dirname, extname, join } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import type { Asset, Clip, CreationEntity, CreationProject, Director, EntityRef, EntityType, GenerationJob, OpenProject, Sequence, Track } from '../../shared/creation'
import { assetMentions, entityTokens, mentions } from './entities'
import { assetDestination, assetDirectories, createAssetFolder, folderBranch, diskKey, diskName, linkAsset, placeAsset, primary, transferFolders } from './folders'
import { sources, subject } from './lanes'
import { trackMarks } from './timeline'

function strings(value: unknown): string[] {
  if (!Array.isArray(value) || !value.every(item => typeof item === 'string')) throw new Error('请提供有效的列表')
  return value
}

function byId<T extends { id: string }>(items: T[]) {
  const index = new Map(items.map(item => [item.id, item]))
  function get(id: string): T {
    const item = index.get(id)
    if (!item) throw new Error(`找不到工程资源：${id}`)
    return item
  }
  return { index, get }
}

async function assetRoot(entry: OpenProject['entry'], paths: string[]) {
  const root = await realpath(dirname(entry.file))
  for (const path of paths) {
    if (!path.startsWith('assets/') || path.split('/').some(part => !part || part === '.' || part === '..' || part.includes('\\'))) {
      throw new Error('请选择工程 assets 目录内的素材文件')
    }
  }
  for (const dir of new Set(paths.map(dirname))) {
    const directory = join(root, dir)
    if (await realpath(directory) !== directory) throw new Error('请选择工程 assets 目录内的素材文件')
  }
  return root
}

// Delete registered originals and pinned uploads, leaving unrelated files in imported directories alone.
export async function removeProjectMedia({ entry, project }: OpenProject) {
  const media = [...project.assets, ...project.jobs.flatMap(job => job.references ?? [])]
  const paths = new Set(media.map(a => a.path).filter(path => path.startsWith('assets/')))
  for (const path of paths) {
    try {
      const root = await assetRoot(entry, [path])
      await unlink(join(root, path))
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
    }
  }
  const dirs = new Set([...assetDirectories(project).values(), ...Array.from(paths, dirname)])
  for (const dir of [...dirs]) {
    for (let parent = dirname(dir); parent.startsWith('assets/'); parent = dirname(parent)) dirs.add(parent)
  }
  for (const dir of [...dirs].sort().reverse()) await rmdir(join(dirname(entry.file), dir)).catch(() => {})
}

// Only unlink entries in this project's own assets tree. A package may
// contain multiple library entries sharing one physical original.
export async function deleteAssets({ entry, project }: OpenProject, ids: unknown) {
  const selected = strings(ids).map(byId(project.assets).get)
  const root = await assetRoot(entry, selected.map(a => a.path))
  const paths = new Set(selected.map(a => a.path))
  const removed = new Set<string>()
  const errors: string[] = []
  for (const path of paths) {
    try { await unlink(join(root, path)) }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') {
        errors.push(String(error))
        continue
      }
    }
    removed.add(path)
  }
  if (!removed.size) throw new Error(errors.join('；') || '请选择素材')
  const deleted = project.deletedAssets ??= []
  project.assets = project.assets.filter(asset => {
    if (!removed.has(asset.path)) return true
    const { id, name, path, jobId } = asset
    deleted.push({ id, name, path, jobId })
    return false
  })
  return errors.length ? '部分文件删除失败：' + errors.join('；') : undefined
}

type Copy = (file: string, folder?: string, title?: string) => Promise<string>

// Each import and relink gets new storage. Older revisions can still resolve their original files.
async function withCopies<T>(root: string, work: (copy: Copy) => Promise<T>): Promise<T> {
  const created: string[] = []
  const folders = new Set<string>()
  await mkdir(root, { recursive: true })
  root = await realpath(root)
  try {
    return await work(async (file, folder = 'assets', title) => {
      if (!folders.has(folder)) {
        await ensureDirectory(root, folder)
        folders.add(folder)
      }
      const ext = extname(file)
      const stem = folder === 'Cache' ? randomUUID() : title ?? basename(file, ext)
      for (let i = 1; ; i++) {
        const path = `${folder}/${stem}${i === 1 ? '' : ` (${i})`}${ext}`
        const destination = join(root, path)
        try { await copyFile(file, destination, constants.COPYFILE_EXCL) }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code === 'EEXIST') continue
          throw error
        }
        created.push(destination)
        return path
      }
    })
  } catch (error) {
    await Promise.allSettled(created.map(file => unlink(file)))
    throw error
  }
}

export type ItemProgress = (completed: number, total: number) => void

// Count finished items, not elapsed time. Publication or failure belongs to the final reply.
export function reportItem(progress: ItemProgress | undefined, index: number, total: number) {
  if (progress && total > 1 && Math.floor(index * 100 / total) !== Math.floor((index - 1) * 100 / total)) {
    progress(index, total)
  }
}

export function* mediaBatch<T>(items: T[], progress?: ItemProgress) {
  for (const [index, item] of items.entries()) {
    reportItem(progress, index, items.length)
    yield item
  }
}

async function stageMedia(open: OpenProject, paths: string[], previous?: Asset, folder?: ReturnType<typeof assetDestination>, progress?: ItemProgress, entityKind?: string, title?: string): Promise<Asset[]> {
  const { describeMedia } = await import('./media')
  const root = dirname(open.entry.file)
  const destination = folder?.id ?? previous?.folderId ?? (previous?.folder ? `folder:${previous.folder}` : undefined)
  const directory = destination && assetDirectories(open.project).get(destination)
  return withCopies(root, async copy => {
    const added: Asset[] = []
    for (const file of mediaBatch(paths, progress)) {
      const path = await copy(file, directory, title)
      const media = await describeMedia(root, path)
      if (previous && previous.kind !== media.kind) throw new Error('重连素材须与原素材类型一致')
      if (entityKind === 'audio' && media.kind !== 'audio') throw new Error('请选择音频文件')
      if (entityKind === 'image' && media.kind !== 'image') throw new Error('请选择图片文件')
      if (entityKind === 'video' && media.kind !== 'video') throw new Error('请选择视频文件')
      if ((folder?.id === 'image' || folder?.id === 'output:image') && media.kind !== 'image') throw new Error('图像目录只接收图片')
      const asset: Asset = {
        ...media, path, previewKey: randomUUID(), id: previous?.id ?? randomUUID(), name: basename(path),
        tags: previous ? [...previous.tags] : [], folder: previous?.folder ?? '', updatedAt: Date.now()
      }
      if (previous?.folderId) asset.folderId = previous.folderId
      if (previous?.links) asset.links = [...previous.links]
      if (folder) placeAsset(asset, folder)
      added.push(asset)
    }
    return added
  })
}

export async function importRendered(open: OpenProject, file: string, folderId: string, title: string) {
  const [asset] = await stageMedia(open, [file], undefined, assetDestination(open.project, folderId),
    undefined, undefined, diskName(title.replace(/[/\\]/g, '_')))
  open.project.assets.push(asset)
  return asset
}

export async function importAssets(open: OpenProject, paths: string[], folderId?: string, progress?: ItemProgress, entityKind?: string): Promise<Asset[]> {
  const folder = folderId === undefined ? undefined : assetDestination(open.project, folderId)
  const added = await stageMedia(open, paths, undefined, folder, progress, entityKind)
  open.project.assets.push(...added)
  return added
}

export function original({ thumbnail, waveform, waveforms, ...asset }: Asset): Asset { return asset }

// A level n Hald CLUT lays out (n²)³ RGB samples in an n³ × n³ square.
export function isHaldLut(asset: Asset): boolean {
  if (asset.kind !== 'image' || extname(asset.path).toLowerCase() !== '.png' || !asset.width || asset.width !== asset.height) return false
  const level = Math.round(Math.cbrt(asset.width))
  return level >= 2 && level <= 16 && level ** 3 === asset.width
}

export function activeLutId(clip: Clip): string | undefined {
  return clip.grade?.enabled === false ? undefined : clip.grade?.lutId
}

// Remap explicit inline references only, never bare IDs in prose.
function inlineMedia(project: CreationProject, ref: (id: string) => string) {
  return (text: string) => assetMentions(project, text, (item, title) => `@【${title}#${ref(item.id).slice(0, 8)}】`)
}

function entityMedia(project: CreationProject, entity: CreationEntity, type: EntityType | undefined, ref: (id: string) => string) {
  const inline = inlineMedia(project, ref)
  for (const look of [entity, ...entity.variants]) {
    if (look.description) look.description = inline(look.description)
    if (look.coverId) look.coverId = ref(look.coverId)
    if (look.assetIds) look.assetIds = look.assetIds.map(ref)
    for (const field of type?.fields ?? []) {
      const value = look.values?.[field.name]
      if (field.kind === 'longText' && look.values && typeof value === 'string') look.values[field.name] = inline(value)
      if (field.kind !== 'image' && field.kind !== 'video' && field.kind !== 'audio') continue
      if (look.values && typeof value === 'string' && value) look.values[field.name] = ref(value)
    }
  }
}

function sequenceMedia(project: CreationProject, sequence: Sequence, ref: (id: string) => string, keepTakes = false) {
  const inline = inlineMedia(project, ref)
  function fields(values?: Director['fields']) {
    if (values) for (const [key, value] of Object.entries(values)) values[key] = inline(value)
  }
  for (const template of sequence.directorTemplates ?? []) fields(template.fields)
  if (sequence.coverId) sequence.coverId = ref(sequence.coverId)
  const all = sources(sequence)
  const pictures = keepTakes && new Set(all.filter(t => t.kind === 'aiVideo').map(t => t.id))
  for (const track of all) {
    if (!keepTakes) {
      if (track.versions) track.versions = track.versions.map(ref)
      if (track.selectedId) track.selectedId = ref(track.selectedId)
    }
    for (const clip of track.clips) {
      if (pictures && track.kind === 'audio' && clip.link && pictures.has(clip.link)) continue
      clip.assetId = ref(clip.assetId)
      if (clip.grade?.lutId) clip.grade = { ...clip.grade, lutId: ref(clip.grade.lutId) }
    }
    if (track.director?.animaticAssetIds) track.director.animaticAssetIds = track.director.animaticAssetIds.map(ref)
    const { frames, shots, cues } = trackMarks(track)
    for (const cue of cues) { cue.text = inline(cue.text); fields(cue.fields) }
    for (const frame of frames) frame.assetId = ref(frame.assetId)
    for (const direction of [track.director, ...shots, ...frames]) {
      if (!direction) continue
      direction.prompt = inline(direction.prompt)
      fields(direction.fields)
      if (direction.assetIds) direction.assetIds = direction.assetIds.map(ref)
    }
  }
}

async function relink(open: OpenProject, index: number, file: string) {
  const { assets, jobs, sequences, entities, types } = open.project
  const previous = assets[index]
  const { id, path } = previous
  const online = await stat(join(dirname(open.entry.file), path)).then(info => info.isFile(), error => {
    if (error.code !== 'ENOENT') throw error
    return false
  })
  const [replacement] = await stageMedia(open, [file], previous)
  const producer = jobs.find(job => job.status === 'done' && (job.outputId === id || job.outputIds?.includes(id) || (!job.outputId && job.id === previous.jobId)))
  if (!online) {
    // An explicit repair restores this original, not other snapshots sharing its logical ID.
    if (producer && !producer.outputId) producer.outputId = id
    if (producer || previous.jobId) replacement.jobId = producer?.id ?? previous.jobId
    assets[index] = replacement
    const restored = (ref: Asset) => ref.id === id && ref.path === path
    for (const job of jobs) {
      if (job.references?.some(restored)) {
        job.references = job.references.map(ref => restored(ref) ? { ...ref, path: replacement.path } : ref)
      }
    }
    return
  }
  const take = previous.jobId || producer || open.project.nodes?.some(node => node.audioOutputs?.some(t => t.assetId === id))
    || sequences.some(seq => sources(seq).some(t => t.selectedId === id || t.versions?.includes(id)))
  if (take) {
    // Keep the original ID with the receipt, prepared inputs, versions and their paired sound.
    // The replacement is an independent library item used by the editable references only.
    replacement.id = randomUUID()
    delete replacement.links
    assets.push(replacement)
    const replace = (key: string) => key === id ? replacement.id : key
    const definitions = byId(types).index
    for (const entity of entities) entityMedia(open.project, entity, definitions.get(entity.typeId), replace)
    for (const sequence of sequences) sequenceMedia(open.project, sequence, replace, true)
    for (const node of open.project.nodes ?? []) node.prompt = inlineMedia(open.project, replace)(node.prompt)
    return
  }
  // Older jobs only recorded IDs. Pin their last known originals before the first relink.
  const legacy = jobs.filter(job => !job.references?.length && job.input.assetIds.includes(id))
  if (legacy.length) {
    const library = byId(assets).index
    for (const job of legacy) {
      const refs = job.input.assetIds.map(key => library.get(key))
      if (refs.every(asset => asset !== undefined)) job.references = refs.map(original)
    }
  }
  assets[index] = replacement
}

export type AssetRename = { id: string; from: string; to: string }

async function ensureDirectory(root: string, folder: string) {
  let directory = root
  for (const part of folder.split('/')) {
    directory = join(directory, part)
    await mkdir(directory, { recursive: true })
    if (await realpath(directory) !== directory) throw new Error('请选择工程内的素材目录')
  }
}

export async function createDirectories(root: string, paths: Iterable<string>) {
  root = await realpath(root)
  for (const folder of paths) await ensureDirectory(root, folder)
}

function updatePaths(project: CreationProject, changes: Map<string, string>) {
  const update = (asset: Asset) => {
    const to = changes.get(asset.path)
    if (!to) return
    asset.previewKey ??= asset.path
    if (asset.thumbnail === asset.path) asset.thumbnail = to
    asset.path = to
    asset.name = basename(to)
  }
  project.assets.forEach(update)
  for (const job of project.jobs) job.references?.forEach(update)
}

export function availableName(name: string, used: Set<string>) {
  name = diskName(name)
  const ext = extname(name), stem = basename(name, ext)
  let next = name
  for (let i = 2; used.has(diskKey(next)); i++) next = `${stem} (${i})${ext}`
  used.add(diskKey(next))
  return next
}

// Plan directory changes in the same history step as explicit file renames.
export async function syncAssetTree(current: OpenProject, project: CreationProject, moves: AssetRename[],
  publish: () => Promise<void>) {
  const root = dirname(current.entry.file)
  const before = assetDirectories(current.project), after = assetDirectories(project)
  const oldDirs = new Set(before.values()), dirs = new Set(after.values())
  const added = [...dirs].filter(dir => !oldDirs.has(dir))
  const removed = [...oldDirs].filter(dir => !dirs.has(dir))
  const prior = new Map(current.project.assets.map(a => [a.id, a]))
  const changes = new Set<string>()
  const names = new Map<string, Set<string>>()
  const pending = new Set(moves.map(m => m.to))
  const cleanup = async (paths: string[]) => {
    // Only retire empty directories. Untracked files stay in place.
    for (const dir of paths.sort().reverse()) await rmdir(join(root, dir)).catch(() => {})
  }
  try {
    if (added.length) await createDirectories(root, added)
    for (const asset of project.assets) {
      const dir = after.get(primary(asset))!
      if (!asset.path.startsWith('assets/') || dirname(asset.path) === dir || changes.has(asset.path)) continue
      const old = prior.get(asset.id)
      if (old && before.get(primary(old)) === dir && old.path === asset.path) continue
      let used = names.get(dir)
      if (!used) {
        await createDirectories(root, [dir])
        used = new Set((await readdir(join(root, dir))).map(diskKey))
        for (const to of pending) if (dirname(to) === dir) used.add(diskKey(basename(to)))
        names.set(dir, used)
      }
      const to = dir + '/' + availableName(basename(asset.path), used)
      moves.push({ id: asset.id, from: asset.path, to })
      changes.add(asset.path)
    }
    if (moves.length) updatePaths(project, new Map(moves.map(m => [m.from, m.to])))
    await publish()
  } catch (error) {
    await cleanup(added)
    throw error
  }
  await cleanup(removed)
}

// Publish without replacing a different original. Reverse completed moves if the
// project entry fails to publish, including during undo and redo.
export async function withAssetRenames(entry: OpenProject['entry'], moves: AssetRename[], publish?: () => Promise<void>) {
  if (!moves.length) return publish?.()
  const root = await assetRoot(entry, moves.flatMap(m => [m.from, m.to]))
  async function move(from: string, to: string) {
    const source = join(root, from), target = join(root, to)
    try { await link(source, target) }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'EEXIST') throw new Error(`已有同名文件：${basename(to)}`)
      throw error
    }
    try { await unlink(source) }
    catch (error) { await unlink(target); throw error }
  }
  const completed: AssetRename[] = []
  try {
    for (const item of moves) {
      await move(item.from, item.to)
      completed.push(item)
    }
    await publish?.()
  } catch (error) {
    for (const { from, to } of completed.reverse()) await move(to, from)
    throw error
  }
}

async function renameOriginal({ entry, project }: OpenProject, asset: Asset, name: string, pending?: AssetRename[]) {
  if (!name || name === '.' || name === '..' || /[/\\]/.test(name)) throw new Error('请填写文件名，不含目录')
  const from = asset.path
  if (!extname(name)) name += extname(from)
  const to = `${dirname(from)}/${name}`
  if (from === to) return
  const move = { id: asset.id, from, to }
  if (pending) pending.push(move)
  else await withAssetRenames(entry, [move])
  updatePaths(project, new Map([[from, to]]))
}

async function copyFolder({ project, entry }: OpenProject, source: string, parent: string) {
  const { layout, branch, item } = folderBranch(project, source)
  if (branch.has(parent)) throw new Error('请选择文件夹以外的目标目录')
  const names = new Set([...layout.directories.values()].map(diskKey))
  let title = item.name
  for (let n = 2; names.has(diskKey(layout.directories.get(parent) + '/' + title)); n++) title = item.name + ' (' + n + ')'
  const folders = new Map<string, string>()
  for (const node of layout.tree) {
    if (node.shortcut || !branch.has(node.id)) continue
    const target = node.id === source ? parent : folders.get(node.parent)!
    folders.set(node.id, createAssetFolder(project, node.id === source ? title : node.name, target))
  }
  for (const link of [...(project.folderLinks ?? [])]) {
    const target = folders.get(link.parent)
    if (target) project.folderLinks!.push({ parent: target, id: folders.get(link.id) ?? link.id })
  }
  const root = dirname(entry.file)
  const directories = assetDirectories(project)
  await withCopies(root, async copy => {
    for (const original of [...project.assets]) {
      const folder = folders.get(primary(original))
      let asset = original
      if (folder) {
        const path = await copy(join(root, original.path), directories.get(folder))
        asset = { ...original, id: randomUUID(), previewKey: randomUUID(), path, name: basename(path), updatedAt: Date.now() }
        delete asset.links
        placeAsset(asset, assetDestination(project, folder))
        project.assets.push(asset)
      }
      for (const id of original.links ?? []) {
        const target = folders.get(id)
        if (target) linkAsset(asset, target)
      }
    }
  })
}

export async function applyAssetEdit(open: OpenProject, op: string, args: Record<string, unknown>, progress?: ItemProgress,
  pending?: AssetRename[]): Promise<void> {
  const { assets } = open.project
  switch (op) {
    case 'assets.import':
      await importAssets(open, strings(args.paths), typeof args.folderId === 'string' ? args.folderId : undefined,
        progress, typeof args.entityKind === 'string' ? args.entityKind : undefined)
      return
    case 'assets.copy': {
      if (typeof args.sourceFolder === 'string') return copyFolder(open, args.sourceFolder, String(args.folderId))
      const selected = strings(args.ids).map(byId(assets).get)
      const root = dirname(open.entry.file)
      const added = await importAssets(open, selected.map(a => join(root, a.path)), args.folderId as string, progress)
      added.forEach((asset, i) => { asset.tags = [...selected[i].tags] })
      return
    }
    case 'assets.move':
    case 'assets.update': {
      if (typeof args.tag === 'string') {
        const tag = args.tag.trim()
        const action = args.tagAction
        const global = action === 'rename' || action === 'delete'
        if (!global && action !== 'add' && action !== 'remove') throw new Error('请选择标签操作')
        const next = action === 'rename' && typeof args.newTag === 'string' ? args.newTag.trim() : ''
        if (!tag || action === 'rename' && !next) throw new Error('请填写标签名称')
        const library = new Set([...(open.project.libraryTags ?? []), ...assets.flatMap(asset => asset.tags)])
        if (global) library.delete(tag)
        if (next) library.add(next)
        if (action === 'add') library.add(tag)
        const colors = new Map(Object.entries(open.project.tagColors ?? {}))
        const old = colors.get(tag)
        if (global) colors.delete(tag)
        const destination = next || tag
        if (action === 'add' || next) {
          const color = args.tagColor ?? colors.get(destination) ?? old
          if (typeof color === 'string' && /^#[0-9a-f]{6}$/i.test(color)) colors.set(destination, color.toUpperCase())
        }
        const targets = global ? assets : strings(args.ids).map(byId(assets).get)
        const updatedAt = Date.now()
        for (const asset of targets) {
          if (action === 'add') {
            if (asset.tags.includes(tag)) continue
            asset.tags = [...asset.tags, tag]
          } else {
            if (!asset.tags.includes(tag)) continue
            asset.tags = [...new Set(asset.tags.map(value => value === tag ? next : value).filter(Boolean))]
          }
          asset.updatedAt = updatedAt
        }
        open.project.libraryTags = [...library]
        if (colors.size) open.project.tagColors = Object.fromEntries(colors)
        else delete open.project.tagColors
        return
      }
      const selected = strings(args.ids).map(byId(assets).get)
      const folder = args.folderId !== undefined || typeof args.folder === 'string'
        ? assetDestination(open.project, args.folderId, args.folder) : undefined
      const link = args.link ?? args.unlink
      if (link !== undefined) assetDestination(open.project, link)
      if ([folder?.id, args.link].some(key => key === 'image' || key === 'output:image') && selected.some(a => a.kind !== 'image')) {
        throw new Error('图像目录只接收图片')
      }
      const tags = args.tags === undefined ? undefined : [...new Set(strings(args.tags).map(tag => tag.trim()).filter(Boolean))]
      if (typeof args.name === 'string') {
        if (selected.length !== 1) throw new Error('请一次重命名一个文件')
        await renameOriginal(open, selected[0], args.name.trim(), pending)
      }
      const updatedAt = Date.now()
      for (const asset of selected) {
        if (op === 'assets.move' && folder && typeof args.from === 'string' && asset.links?.includes(args.from)) {
          // Moving a linked entry leaves the original in its own directory.
          linkAsset(asset, args.from, true)
          linkAsset(asset, folder.id)
        } else if (folder) placeAsset(asset, folder)
        if (typeof link === 'string') linkAsset(asset, link, args.unlink !== undefined)
        if (tags) asset.tags = [...tags]
        if (folder || tags || args.name !== undefined) asset.updatedAt = updatedAt
      }
      return
    }
    case 'assets.relink': {
      const index = assets.findIndex(item => item.id === args.id)
      if (index < 0 || typeof args.path !== 'string') throw new Error('请选择素材和重连文件')
      return relink(open, index, args.path)
    }
    default: throw new Error(`未知素材操作：${op}`)
  }
}

// Copies carry finished recipes only. Moving the original directory keeps its jobs and service identities intact.
export function copyContents(project: CreationProject, renewJobIds = true): CreationProject {
  const entities = byId(project.entities).index
  const sequences = byId(project.sequences).index
  const assets = new Map(project.assets.map(asset => [asset.id, { ...asset }]))
  const outputs = new Map<string, string>()
  for (const asset of project.assets) if (asset.jobId) outputs.set(asset.jobId, asset.id)
  const receipts = new Map<string, GenerationJob>()
  const jobs = project.jobs.filter(job => job.status === 'done').map((job): GenerationJob => {
    const { id, createdAt, status, outputId = outputs.get(id), references } = job
    // Expanded text and originals outlive their editable entities, variants and tracks.
    const input = { ...job.input }
    if (input.entities) input.entities = input.entities.filter(ref => {
      const entity = entities.get(ref.entityId)
      return entity && (!ref.variantId || entity.variants.some(variant => variant.id === ref.variantId))
    })
    const sequence = input.sequenceId && sequences.get(input.sequenceId)
    if (!sequence) delete input.sequenceId
    if (!sequence || !subject(sequence, input.trackId)) delete input.trackId
    // Providers consume originals in input order, by ID, even if the snapshot rows were reordered.
    const copy: GenerationJob = { id: renewJobIds ? randomUUID() : id, createdAt, status, outputId, input }
    if (job.nodeId) copy.nodeId = job.nodeId
    if (job.canvasId) copy.canvasId = job.canvasId
    if (job.outputIds) copy.outputIds = [...job.outputIds]
    if (job.draft) copy.draft = structuredClone(job.draft)
    if (references?.length) copy.references = input.assetIds.map(byId(references).get).map(original)
    receipts.set(id, copy)
    return copy
  })
  // Undo may retire a library row. Prefer the snapshot carrying the receipt over a later relink of the same ID.
  for (const job of jobs) for (const ref of job.references ?? []) {
    const receipt = ref.jobId && receipts.get(ref.jobId)
    const current = assets.get(ref.id)
    if (!receipt || (current && current.path !== ref.path)) continue
    receipt.outputId ??= ref.id
    if (!current) assets.set(ref.id, { ...ref })
  }
  const producers = new Map(jobs.flatMap(job => (job.outputIds ?? [job.outputId]).map(id => [id, job.id] as const)))
  function producer(asset: Asset) {
    const current = assets.get(asset.id)
    const id = current && current.path !== asset.path ? asset.jobId && receipts.get(asset.jobId)?.id : producers.get(asset.id)
    if (id) asset.jobId = id
    else delete asset.jobId
  }
  for (const asset of assets.values()) producer(asset)
  for (const job of jobs) for (const ref of job.references ?? []) {
    producer(ref)
    if (!assets.has(ref.id)) assets.set(ref.id, { ...ref })
  }
  return { ...project, assets: [...assets.values()], jobs }
}

export async function transferAssets(source: OpenProject, target: OpenProject, args: Record<string, unknown>, progress?: ItemProgress): Promise<void> {
  // Reserve each ID before following its edges: output -> job -> sequence -> version -> output.
  const pending: (() => void)[] = []
  function collect<T extends { id: string }>(items: T[], visit?: (copy: T) => void) {
    const { index, get } = byId(items)
    const copies = new Map<string, T>()
    function take(id: string): T {
      const existing = copies.get(id)
      if (existing) return existing
      const copy = structuredClone(get(id))
      copy.id = randomUUID()
      copies.set(id, copy)
      if (visit) pending.push(() => visit(copy))
      return copy
    }
    return { index, get, copies, ref: (id: string): string => take(id).id }
  }

  // Track and variant IDs only have meaning within their own sequence or entity.
  const children = new Map<string, string>()
  function child(parent: string, id: string): string {
    const key = `${parent}:${id}`
    if (!children.has(key)) children.set(key, randomUUID())
    return children.get(key)!
  }

  // collect() allocates the new IDs after selecting the requested dependency graph.
  const project = copyContents(source.project, false)
  function producer(asset: Asset) {
    if (asset.jobId && jobs.index.has(asset.jobId)) asset.jobId = jobs.ref(asset.jobId)
    else delete asset.jobId
  }
  const assets = collect(project.assets, producer)
  const types = collect(project.types)
  const typeIds = new Map<string, string>()
  const entities = collect(project.entities, entity => {
    delete entity.links
    const type = types.get(entity.typeId)
    if (!typeIds.has(type.id)) {
      const same = target.project.types.find(item => item.name === type.name && isDeepStrictEqual(item.fields, type.fields))
      typeIds.set(type.id, same?.id ?? types.ref(type.id))
    }
    entity.typeId = typeIds.get(type.id)!
    entityMedia(project, entity, type, assets.ref)
    for (const variant of entity.variants) variant.id = child(entity.id, variant.id)
  })
  function entityRef(ref: EntityRef): EntityRef {
    const entityId = entities.ref(ref.entityId)
    return { entityId, ...(ref.variantId && { variantId: child(entityId, ref.variantId) }) }
  }
  // Uncompiled directions can mention a look by name only. Keep the original text and use the same
  // resolver as generation to bind the copied IDs, including when the destination already has a namesake.
  const remapCast = (text: string) => entityTokens(project, text, (ref, title) => {
    const { entityId, variantId } = entityRef(ref)
    return `@〔${title}#${entityId.slice(0, 8)}${variantId ? '/' + variantId.slice(0, 8) : ''}〕`
  })
  function remapFields(fields?: Director['fields']) {
    if (fields) for (const key of Object.keys(fields)) fields[key] = remapCast(fields[key])
  }
  type Cast = Director['entities']
  function references(text: string, fields: Director['fields'], refs?: Cast, parents: Cast[] = [], materialTags = false) {
    const prompt = [text, ...Object.values(fields ?? {})].join('\n').replace(/@【[^【】\n]*】/gu, ' ')
    const local = [...refs ?? []]
    mentions(project, { prompt, entities: refs, parents, materialTags }, (ref, inherited) => {
      // Bare names follow later casting changes. Explicit variants stay pinned.
      if (!inherited && !local.some(r => r.entityId === ref.entityId && r.variantId === ref.variantId)) local.push(ref)
    })
    return local.length || refs ? local.map(entityRef) : undefined
  }
  function director(track: Track, item?: Director, ...parents: Cast[]) {
    if (!item) return
    const refs = references(item.prompt, item.fields, item.entities, parents, track.provider === 'evolink')
    if (refs) item.entities = refs
    item.prompt = remapCast(item.prompt)
    remapFields(item.fields)
  }
  const sequences = collect(project.sequences, sequence => {
    sequenceMedia(project, sequence, assets.ref)
    for (const caption of sequence.captions ?? []) caption.id = randomUUID()
    for (const composition of sequence.compositions ?? []) {
      composition.id = randomUUID()
      for (const angle of composition.angles) {
        angle.id = child(composition.id, angle.id)
        angle.sequenceId = sequences.ref(angle.sequenceId)
      }
      for (const cut of composition.cuts) cut.angleId = child(composition.id, cut.angleId)
      if (composition.audioId) composition.audioId = child(composition.id, composition.audioId)
    }
    for (const template of sequence.directorTemplates ?? []) {
      references('', template.fields)
      remapFields(template.fields)
    }
    for (const track of sources(sequence)) {
      track.id = child(sequence.id, track.id)
      if (track.linkedTrackId) track.linkedTrackId = child(sequence.id, track.linkedTrackId)
      for (const clip of track.clips) {
        clip.id = randomUUID()
        // A soundtrack link may point at an AI track or a group shared by ordinary clips.
        if (clip.link) clip.link = child(sequence.id, clip.link)
      }
      const { shots, frames, cues } = trackMarks(track)
      // Resolve children before replacing the source IDs of their parents. The visible
      // opening can start inside the trimmed head; its actual cut owns that boundary.
      const cast = track.director?.entities
      let next = 0, shotCast: Cast
      for (const frame of frames) {
        while (next < shots.length) {
          const shot = shots[next]
          if ((shot.start === 0 ? track.headTrim?.opening ?? 0 : shot.start) > frame.at) break
          shotCast = shot.entities
          next++
        }
        frame.id = randomUUID()
        director(track, frame, shotCast, cast)
      }
      for (const shot of shots) {
        shot.id = randomUUID()
        director(track, shot, cast)
      }
      for (const cue of cues) {
        cue.id = randomUUID()
        const refs = references(cue.text, cue.fields, cue.entity ? [cue.entity] : undefined, [cast?.length === 1 ? cast : undefined])
        if (refs && (cue.entity || refs.length === 1)) cue.entity = refs[0]
        cue.text = remapCast(cue.text)
        remapFields(cue.fields)
      }
      director(track, track.director)
    }
  })
  const jobs = collect(project.jobs, job => {
    // An individual result transfer carries no canvas from the source project.
    delete job.nodeId
    delete job.canvasId
    const { input } = job
    if (job.outputId) job.outputId = assets.ref(job.outputId)
    if (job.outputIds) job.outputIds = job.outputIds.map(assets.ref)
    input.assetIds = input.assetIds.map(assets.ref)
    if (job.draft) {
      job.draft.assetIds = job.draft.assetIds.map(assets.ref)
      job.draft.prompt = remapCast(inlineMedia(project, assets.ref)(job.draft.prompt))
    }
    for (const ref of job.references ?? []) {
      ref.id = assets.ref(ref.id)
      producer(ref)
    }
    if (input.entities) input.entities = input.entities.map(entityRef)
    if (input.sequenceId) {
      input.sequenceId = sequences.ref(input.sequenceId)
      if (input.trackId) input.trackId = child(input.sequenceId, input.trackId)
    }
  })

  strings(args.assetIds ?? []).forEach(assets.ref)
  strings(args.entityIds ?? []).forEach(entities.ref)
  strings(args.sequenceIds ?? []).forEach(sequences.ref)
  for (const id of strings(args.jobIds ?? [])) if (jobs.index.get(id)?.outputId) jobs.ref(id)
  for (const visit of pending) visit()

  const root = dirname(source.entry.file)
  await withCopies(dirname(target.entry.file), async copy => {
    // One logical ID can have several frozen originals; multiple jobs can share one file.
    const paths = new Map<string, string>()
    const directories = assetDirectories({ ...target.project,
      sequences: [...target.project.sequences, ...sequences.copies.values()],
      assets: [...target.project.assets, ...assets.copies.values()] })
    async function copyOriginal({ path, folderId, folder }: Asset) {
      if (!paths.has(path)) paths.set(path, await copy(join(root, path), directories.get(folderId ?? `folder:${folder}`)))
      return paths.get(path)!
    }
    let completed = 0
    for (const asset of assets.copies.values()) {
      reportItem(progress, completed++, assets.copies.size)
      transferFolders(asset, sequences.copies, child)
      const path = await copyOriginal(asset)
      if (asset.thumbnail === asset.path) asset.thumbnail = path
      else if (asset.thumbnail) {
        try { asset.thumbnail = await copy(join(root, asset.thumbnail), 'Cache') }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
          delete asset.thumbnail
        }
      }
      asset.path = path
      asset.name = basename(path)
      asset.previewKey = randomUUID()
    }
    for (const job of jobs.copies.values()) {
      for (const ref of job.references ?? []) {
        transferFolders(ref, sequences.copies, child)
        ref.path = await copyOriginal(ref)
        ref.name = basename(ref.path)
      }
    }
  })
  target.project.assets.push(...assets.copies.values())
  target.project.types.push(...types.copies.values())
  target.project.entities.push(...entities.copies.values())
  target.project.sequences.push(...sequences.copies.values())
  target.project.jobs.push(...jobs.copies.values())
}
