import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { copyFile, mkdir, stat, unlink } from 'node:fs/promises'
import { basename, dirname, extname, join } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import type { Asset, Clip, CreationEntity, CreationProject, Director, EntityRef, EntityType, GenerationJob, OpenProject, Sequence, Track } from '../../shared/creation'
import { mentions } from './entities'
import { assetDestination, linkAsset, placeAsset, transferFolders } from './folders'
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

type Copy = (file: string, folder?: 'assets' | 'Cache') => Promise<string>

// Each import and relink gets new storage. Older revisions can still resolve their original files.
async function withCopies<T>(root: string, work: (copy: Copy) => Promise<T>): Promise<T> {
  const created: string[] = []
  const folders = new Set<string>()
  try {
    return await work(async (file, folder = 'assets') => {
      if (!folders.has(folder)) {
        await mkdir(join(root, folder), { recursive: true })
        folders.add(folder)
      }
      const path = `${folder}/${randomUUID()}${extname(file)}`
      const destination = join(root, path)
      await copyFile(file, destination, constants.COPYFILE_EXCL)
      created.push(destination)
      return path
    })
  } catch (error) {
    await Promise.allSettled(created.map(file => unlink(file)))
    throw error
  }
}

async function stageMedia(open: OpenProject, paths: string[], previous?: Asset, folder?: ReturnType<typeof assetDestination>): Promise<Asset[]> {
  const { describeMedia } = await import('./media')
  const root = dirname(open.entry.file)
  return withCopies(root, async copy => {
    const added: Asset[] = []
    for (const file of paths) {
      const path = await copy(file)
      const media = await describeMedia(root, path)
      if (previous && previous.kind !== media.kind) throw new Error('重连素材须与原素材类型一致')
      if (folder?.id === 'image' && media.kind !== 'image') throw new Error('图像目录只接收图片')
      const asset: Asset = {
        ...media, path, id: previous?.id ?? randomUUID(), name: previous?.name ?? basename(file),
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

export async function importAssets(open: OpenProject, paths: string[], folderId?: string): Promise<Asset[]> {
  const folder = folderId === undefined ? undefined : assetDestination(open.project, folderId)
  const added = await stageMedia(open, paths, undefined, folder)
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

// Only typed media slots follow a new file. Free text can happen to contain an asset ID.
function entityMedia(entity: CreationEntity, type: EntityType | undefined, ref: (id: string) => string) {
  for (const look of [entity, ...entity.variants]) {
    if (look.coverId) look.coverId = ref(look.coverId)
    if (look.assetIds) look.assetIds = look.assetIds.map(ref)
    for (const field of type?.fields ?? []) {
      if (field.kind !== 'image' && field.kind !== 'video' && field.kind !== 'audio') continue
      const value = look.values?.[field.name]
      if (look.values && typeof value === 'string' && value) look.values[field.name] = ref(value)
    }
  }
}

function sequenceMedia(sequence: Sequence, ref: (id: string) => string, keepTakes = false) {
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
    const { frames, shots } = trackMarks(track)
    for (const frame of frames) frame.assetId = ref(frame.assetId)
    for (const direction of [track.director, ...shots, ...frames]) {
      if (direction?.assetIds) direction.assetIds = direction.assetIds.map(ref)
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
    replacement.name = basename(file)
    delete replacement.links
    assets.push(replacement)
    const replace = (key: string) => key === id ? replacement.id : key
    const definitions = byId(types).index
    for (const entity of entities) entityMedia(entity, definitions.get(entity.typeId), replace)
    for (const sequence of sequences) sequenceMedia(sequence, replace, true)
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

export async function applyAssetEdit(open: OpenProject, op: string, args: Record<string, unknown>): Promise<void> {
  const { assets } = open.project
  switch (op) {
    case 'assets.import':
      await importAssets(open, strings(args.paths), typeof args.folderId === 'string' ? args.folderId : undefined)
      return
    case 'assets.copy': {
      const selected = strings(args.ids).map(byId(assets).get)
      const root = dirname(open.entry.file)
      const added = await importAssets(open, selected.map(a => join(root, a.path)), args.folderId as string)
      added.forEach((asset, i) => {
        asset.name = selected[i].name
        asset.tags = [...selected[i].tags]
      })
      return
    }
    case 'assets.move':
    case 'assets.update': {
      const selected = strings(args.ids).map(byId(assets).get)
      const folder = args.folderId !== undefined || typeof args.folder === 'string'
        ? assetDestination(open.project, args.folderId, args.folder) : undefined
      const link = args.link ?? args.unlink
      if (link !== undefined) assetDestination(open.project, link)
      if ((folder?.id === 'image' || args.link === 'image') && selected.some(a => a.kind !== 'image')) {
        throw new Error('图像目录只接收图片')
      }
      const tags = args.tags === undefined ? undefined : [...new Set(strings(args.tags).map(tag => tag.trim()).filter(Boolean))]
      const updatedAt = Date.now()
      for (const asset of selected) {
        if (typeof args.name === 'string' && args.name.trim()) asset.name = args.name.trim()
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

export async function transferAssets(source: OpenProject, target: OpenProject, args: Record<string, unknown>): Promise<void> {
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
    if (asset.jobId) asset.jobId = jobs.ref(asset.jobId)
  }
  const assets = collect(project.assets, producer)
  const types = collect(project.types)
  const typeIds = new Map<string, string>()
  const entities = collect(project.entities, entity => {
    const type = types.get(entity.typeId)
    if (!typeIds.has(type.id)) {
      const same = target.project.types.find(item => item.name === type.name && isDeepStrictEqual(item.fields, type.fields))
      typeIds.set(type.id, same?.id ?? types.ref(type.id))
    }
    entity.typeId = typeIds.get(type.id)!
    entityMedia(entity, type, assets.ref)
    for (const variant of entity.variants) variant.id = child(entity.id, variant.id)
  })
  function entityRef(ref: EntityRef): EntityRef {
    const entityId = entities.ref(ref.entityId)
    return { entityId, ...(ref.variantId && { variantId: child(entityId, ref.variantId) }) }
  }
  // Uncompiled directions can mention a look by name only. Keep the original text and use the same
  // resolver as generation to bind the copied IDs, including when the destination already has a namesake.
  type Cast = Director['entities']
  function references(text: string, fields: Director['fields'], refs?: Cast, parents: Cast[] = [], materialTags = false) {
    const prompt = [text, ...Object.values(fields ?? {})].join('\n')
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
  }
  const sequences = collect(project.sequences, sequence => {
    sequenceMedia(sequence, assets.ref)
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
    for (const template of sequence.directorTemplates ?? []) references('', template.fields)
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
    if (job.draft) job.draft.assetIds = job.draft.assetIds.map(assets.ref)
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
    async function copyOriginal(path: string) {
      if (!paths.has(path)) paths.set(path, await copy(join(root, path)))
      return paths.get(path)!
    }
    for (const asset of assets.copies.values()) {
      transferFolders(asset, sequences.copies)
      const path = await copyOriginal(asset.path)
      if (asset.thumbnail === asset.path) asset.thumbnail = path
      else if (asset.thumbnail) {
        try { asset.thumbnail = await copy(join(root, asset.thumbnail), 'Cache') }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
          delete asset.thumbnail
        }
      }
      asset.path = path
    }
    for (const job of jobs.copies.values()) {
      for (const ref of job.references ?? []) {
        transferFolders(ref, sequences.copies)
        ref.path = await copyOriginal(ref.path)
      }
    }
  })
  target.project.assets.push(...assets.copies.values())
  target.project.types.push(...types.copies.values())
  target.project.entities.push(...entities.copies.values())
  target.project.sequences.push(...sequences.copies.values())
  target.project.jobs.push(...jobs.copies.values())
}
