import { randomUUID } from 'node:crypto'
import { assetFolders } from './folders'
import { sources, subject } from './lanes'
import { trackMarks } from './timeline'
import type {
  Asset, CreationEntity, CreationProject, EntityField, EntityLook, EntityRef, EntityType, GenerationInput, MediaKind
} from '../../shared/creation'

// Stable template IDs; each project gets its own editable definitions.
export function builtinTypes(): EntityType[] {
  return [
    { id: 'character', name: '角色', fields: [
      { name: '年龄', kind: 'number' }, { name: '外貌', kind: 'longText' }, { name: '服装', kind: 'text' },
      { name: '性格', kind: 'text' }, { name: '三视图', kind: 'image' }, { name: '声音样本', kind: 'audio' }
    ] },
    { id: 'prop', name: '道具', fields: [
      { name: '材质', kind: 'text' }, { name: '颜色', kind: 'color' }, { name: '用途', kind: 'text' }
    ] },
    { id: 'scene', name: '场景', fields: [
      { name: '地点', kind: 'text' }, { name: '时间', kind: 'text' }, { name: '光线', kind: 'longText' },
      { name: '环境音', kind: 'audio' }
    ] },
    { id: 'style', name: '风格', fields: [
      { name: '画风', kind: 'longText' }, { name: '主色', kind: 'color' }, { name: '运镜参考', kind: 'video' }
    ] }
  ]
}

function required(value: unknown, label: string): string {
  if (typeof value !== 'string' || !value.trim()) throw new Error(`请填写${label}`)
  return value.trim()
}

function identity(source: { id?: string; name?: string }) {
  return { id: source.id ? required(source.id, 'ID') : randomUUID(), name: required(source.name, '名称') }
}

function template(source: EntityType): EntityType {
  const names = new Set<string>()
  const fields = source.fields.map(({ name, kind, options }): EntityField => {
    name = required(name, '字段名称')
    if (names.has(name)) throw new Error(`字段重名：${name}`)
    names.add(name)
    if (kind === 'choice') {
      if (!options?.length) throw new Error(`请填写「${name}」的选项`)
      return { name, kind, options: [...new Set(options.map(option => required(option, '选项')))] }
    }
    if (!['text', 'longText', 'number', 'color', 'image', 'video', 'audio'].includes(kind)) {
      throw new Error(`未知字段类型：${kind}`)
    }
    return { name, kind }
  })
  return { ...identity(source), fields }
}

function entityType(project: CreationProject, id: string): EntityType {
  const type = project.types.find(type => type.id === id)
  if (!type) throw new Error(`找不到实体类型：${id}`)
  return type
}

function assetsById(project: CreationProject) {
  return new Map(project.assets.map(asset => [asset.id, asset]))
}

function asset(assets: Map<string, Asset>, id: string, kind?: MediaKind): Asset {
  const item = assets.get(id)
  if (!item) throw new Error(`找不到素材：${id}`)
  if (kind && item.kind !== kind) throw new Error(`素材「${item.name}」需要是 ${kind} 类型`)
  return item
}

function readLook(source: Partial<EntityLook>, type: EntityType, assets: Map<string, Asset>): Partial<EntityLook> {
  const look: Partial<EntityLook> = {}
  if (source.description != null) {
    if (typeof source.description !== 'string') throw new Error('请填写实体描述文字')
    look.description = source.description
  }
  if (source.voice != null) look.voice = source.voice.trim()
  if (source.coverId != null) look.coverId = source.coverId && asset(assets, source.coverId, 'image').id
  if (source.assetIds != null) look.assetIds = [...new Set(source.assetIds.map(id => asset(assets, id).id))]
  if (source.values != null) {
    look.values = Object.fromEntries(Object.entries(source.values).map(([name, value]) => {
      const field = type.fields.find(field => field.name === name)
      if (!field) throw new Error(`「${type.name}」没有字段「${name}」`)
      if (field.kind === 'number' ? !Number.isFinite(value) : typeof value !== 'string') {
        throw new Error(`字段「${name}」的值类型有误`)
      }
      if (typeof value === 'string' && value) {
        if (field.kind === 'choice' && !field.options?.includes(value)) throw new Error(`「${name}」没有选项「${value}」`)
        if (field.kind === 'image' || field.kind === 'audio' || field.kind === 'video') asset(assets, value, field.kind)
      }
      return [name, value]
    }))
  }
  return look
}

// Only live edits depend on the definitions. Already prepared jobs keep their own expanded input.
function checkTimelineRefs(project: CreationProject, entityId: string, remainingVariants?: Set<string>): void {
  for (const sequence of project.sequences) {
    for (const track of sources(sequence)) {
      const { shots, frames, cues } = trackMarks(track)
      const refs = [track.director, ...shots, ...frames].flatMap(item => item?.entities ?? [])
      for (const cue of cues) if (cue.entity) refs.push(cue.entity)
      if (refs.some(ref => ref.entityId === entityId && (!remainingVariants ||
        (ref.variantId !== undefined && !remainingVariants.has(ref.variantId))))) {
        throw new Error(`「${sequence.name}」的「${track.name}」仍在引用该实体或变体`)
      }
    }
  }
}

function save<T extends { id: string }>(items: T[], item: T): void {
  const index = items.findIndex(other => other.id === item.id)
  if (index < 0) items.push(item)
  else items[index] = item
}

export function applyEntityEdit(project: CreationProject, op: string, args: Record<string, unknown>): void {
  if (op === 'entities.remove') {
    const index = project.entities.findIndex(entity => entity.id === args.id)
    if (index < 0) throw new Error('找不到要删除的实体')
    checkTimelineRefs(project, project.entities[index].id)
    project.entities.splice(index, 1)
    return
  }
  const assets = assetsById(project)
  if (op === 'types.save') {
    const type = template(args.type as EntityType)
    for (const entity of project.entities) {
      if (entity.typeId !== type.id) continue
      readLook(entity, type, assets)
      for (const variant of entity.variants) readLook(variant, type, assets)
    }
    save(project.types, type)
    return
  }
  if (op !== 'entities.save') throw new Error(`未知实体操作：${op}`)
  const source = args.entity as CreationEntity
  const type = entityType(project, source.typeId)
  const ids = new Set<string>()
  const variants = (source.variants ?? []).map(variant => {
    const key = identity(variant)
    if (ids.has(key.id)) throw new Error(`变体 ID 重复：${key.id}`)
    ids.add(key.id)
    return { ...key, ...readLook(variant, type, assets) }
  })
  const entity: CreationEntity = {
    ...identity(source), typeId: type.id, description: '', values: {}, assetIds: [],
    ...readLook(source, type, assets), variants, updatedAt: Date.now()
  }
  const previous = project.entities.find(item => item.id === entity.id)
  const links = new Set(source.links ?? previous?.links)
  if (links.size) {
    const folders = assetFolders(project)
    for (const id of links) if (!folders.has(id)) throw new Error('请选择当前工程的目录')
    entity.links = [...links]
  }
  if (previous?.variants.some(variant => !ids.has(variant.id))) checkTimelineRefs(project, entity.id, ids)
  save(project.entities, entity)
}

function resolveLook(project: CreationProject, ref: EntityRef, assets: Map<string, Asset>) {
  const entity = project.entities.find(entity => entity.id === ref.entityId)
  if (!entity) throw new Error(`找不到实体：${ref.entityId}`)
  const variant = entity.variants.find(variant => variant.id === ref.variantId)
  if (ref.variantId !== undefined && !variant) throw new Error(`「${entity.name}」没有该变体：${ref.variantId}`)
  const type = entityType(project, entity.typeId)
  const merged = { ...entity, ...variant, values: { ...entity.values, ...variant?.values } }
  // The main reference belongs to its media selection. A variant can replace the entire selection.
  if (variant?.assetIds && !variant.coverId && merged.coverId && !variant.assetIds.includes(merged.coverId)) {
    delete merged.coverId
  }
  const look: EntityLook & { name: string } = {
    name: variant ? `${entity.name}·${variant.name}` : entity.name,
    description: '', values: {}, assetIds: [], ...readLook(merged, type, assets)
  }
  return { type, look }
}

export function resolveEntity(project: CreationProject, ref: EntityRef): EntityLook & { name: string } {
  return resolveLook(project, ref, assetsById(project)).look
}

// The title is for the editor. Resolve the ID even after a rename.
export function assetMentions(project: CreationProject, text: string, render: (item: Asset, title: string) => string): string {
  return text.replace(/@【([^【】\n]*)#([^#【】\s]+)】/gu, (_, title: string, key: string) => {
    const items = project.assets.filter(a => a.id.startsWith(key))
    if (items.length !== 1) throw new Error(`请重新选择素材「${title}」`)
    return render(items[0], title)
  })
}

// Picker tokens carry project-local identity. Their displayed title may predate a rename.
export function entityTokens(project: CreationProject, text: string, render: (ref: EntityRef, title: string) => string) {
  return text.replace(/@〔([^〔〕\n]*)#([^#〔〕/\s]+)(?:\/([^#〔〕/\s]+))?〕/gu,
    (_, title: string, key: string, variant?: string) => {
      const pick = <T extends { id: string }>(items: T[], prefix: string) => {
        const matches = items.filter(item => item.id.startsWith(prefix))
        if (matches.length !== 1) throw new Error(`请重新选择实体「${title}」`)
        return matches[0]
      }
      const entity = pick(project.entities, key)
      return render({ entityId: entity.id, ...(variant && { variantId: pick(entity.variants, variant).id }) }, title)
    })
}

// Match the longest known label so a Chinese verb can immediately follow a mention.
export function mentions(project: CreationProject,
  input: Pick<GenerationInput, 'prompt' | 'entities' | 'mode' | 'trackId'> & { parents?: (EntityRef[] | undefined)[]; materialTags?: boolean },
  add: (ref: EntityRef, inherited: boolean) => void, tag?: (ref: EntityRef) => string): string {
  if (!input.prompt.includes('@')) return input.prompt
  const labels: { name: string; ref: EntityRef }[] = project.entities.flatMap(entity => [
    { name: entity.name, ref: { entityId: entity.id } },
    ...entity.variants.map(variant => ({ name: `${entity.name}·${variant.name}`,
      ref: { entityId: entity.id, variantId: variant.id } }))
  ])
  let prompt = '', cursor = 0
  for (const match of input.prompt.matchAll(/(?<![\w@])@(?=[^\s@])/g)) {
    if (match.index < cursor) continue
    const start = match.index + 1
    if (input.prompt[start] === '〔') {
      const end = input.prompt.indexOf('〕', start)
      const token = input.prompt.slice(match.index, end + 1)
      const resolved = entityTokens(project, token, ref => {
        add(ref, false)
        return tag ? tag(ref) : input.mode === 'tts' ? '' : resolveEntity(project, ref).name
      })
      if (!token || resolved === token) throw new Error('请重新选择实体')
      prompt += input.prompt.slice(cursor, match.index) + resolved
      cursor = end + 1
      continue
    }
    // Provider material tags are numbered within each media type, independently of cast names.
    if (input.materialTags && /^(?:image|video|audio)_?[1-9]\d*\b/.test(input.prompt.slice(start))) continue
    const matches = labels.filter(({ name }) => input.prompt.startsWith(name, start) &&
      !(/\w$/.test(name) && /\w/.test(input.prompt.charAt(start + name.length))))
    const length = matches.reduce((max, { name }) => Math.max(max, name.length), 0)
    if (!length || input.prompt[start + length] === '·') {
      throw new Error(`找不到实体或变体：${input.prompt.slice(start).split(/[\s，。！？,!?@]/u, 1)[0]}`)
    }
    const exact = matches.filter(({ name }) => name.length === length)
    const scope = [input.entities, ...input.parents ?? []].find(group =>
      group?.some(id => exact.some(({ ref }) => id.entityId === ref.entityId)))
    const pinned = exact.filter(({ ref }) => scope?.some(id => id.entityId === ref.entityId && id.variantId === ref.variantId))
    prompt += input.prompt.slice(cursor, match.index)
    cursor = start + length
    // Compiled directions have already contributed their IDs. Two shots may use the same label for different looks.
    if (input.trackId && pinned.length && input.mode !== 'tts') {
      prompt += exact[0].name
      continue
    }
    const byEntity = exact.filter(({ ref }) => scope?.some(id => id.entityId === ref.entityId))
    const choices = pinned.length ? pinned : byEntity.length ? byEntity : exact
    if (choices.length > 1) throw new Error(`「${choices[0].name}」重名，请用实体和变体 ID 指定`)
    const { name, ref } = choices[0]
    // A single selected look also binds the bare name, without adding the base images a second time.
    const selected = scope?.filter(id => id.entityId === ref.entityId)
    const look = ref.variantId === undefined && selected?.length === 1 ? selected[0] : ref
    add(look, ref.variantId === undefined && scope !== undefined && scope !== input.entities)
    prompt += tag ? tag(look) : input.mode === 'tts' ? '' : name
  }
  return prompt + input.prompt.slice(cursor)
}

export function resolveGenerationInput(project: CreationProject, input: GenerationInput): GenerationInput {
  const assets = assetsById(project)
  const refs = new Map<string, EntityRef>()
  const add = (ref: EntityRef) => refs.set(JSON.stringify([ref.entityId, ref.variantId]), { ...ref })
  input.entities?.forEach(add)
  const descriptions: string[] = []
  const chosen = new Set(input.assetIds.map(id => asset(assets, id, input.kind === 'image' ? 'image' : undefined).id))
  const materialTags = input.provider === 'evolink' && input.kind === 'video'
  const material = (item: Asset) => {
    asset(assets, item.id, input.kind === 'image' ? 'image' : undefined)
    chosen.add(item.id)
    if (input.mode === 'tts') return ''
    const index = [...chosen].filter(id => assets.get(id)?.kind === item.kind).indexOf(item.id) + 1
      + Number(input.mode === 'animatic' && item.kind === 'video')
    return materialTags ? `@${item.kind}${index}` : `${item.kind === 'image' ? '参考图' : item.kind === 'audio' ? '参考音频' : '参考视频'} ${index}`
  }
  const prompt = mentions(project, { ...input, prompt: assetMentions(project, input.prompt, material), materialTags }, add)
  // Exclude preview-only frames before numbering automatic references.
  const local = new Set<string>()
  if (input.trackId && input.kind === 'video') {
    const sequence = project.sequences.find(s => s.id === input.sequenceId)
    const track = sequence && subject(sequence, input.trackId)
    if (track) for (const frame of track.frames ?? []) {
      if (!frame.submit && frame.at >= 0 && frame.at < track.duration && !chosen.has(frame.assetId)) local.add(frame.assetId)
    }
  }
  const voices = new Set<string>()
  for (const ref of refs.values()) {
    const { type, look } = resolveLook(project, ref, assets)
    if (look.voice) voices.add(look.voice)
    if (input.mode === 'tts') continue
    const parts: string[] = []
    const media = new Map<string, string[]>()
    const accepts = (item: Asset) => !local.has(item.id) &&
      (input.kind === 'video' || (input.kind === 'image' && item.kind === 'image'))
    const attach = (id: string, role: string) => {
      if (!accepts(asset(assets, id))) return
      const roles = media.get(id) ?? []
      if (role) roles.push(role)
      media.set(id, roles)
    }
    if (look.coverId) attach(look.coverId, '主图')
    for (const id of look.assetIds) attach(id, '')
    for (const { name, kind } of type.fields) {
      if (!Object.hasOwn(look.values, name)) continue
      const value = look.values[name]
      if (value === '') continue
      if (kind === 'image' || kind === 'audio' || kind === 'video') attach(String(value), name)
      else parts.push(`${name}：${value}`)
    }
    const bindings = Array.from(media, ([id, roles]) => {
      const item = asset(assets, id)
      const purpose = item.kind === 'audio' ? '音色参考' : item.kind === 'image' ? '外观参考' : '动态参考'
      return `${roles.join('、') || purpose}：${material(item)}`
    })
    const expand = (text: string) => assetMentions(project, text, item =>
      accepts(item) ? material(item) : local.has(item.id) ? '仅本机预演' : item.name)
    const lines = [`【${type.name}】${look.name}`]
    if (look.description.trim()) lines.push(`描述：${expand(look.description.trim())}`)
    if (parts.length) lines.push(parts.map(expand).join('；'))
    if (look.voice && input.kind === 'video') lines.push(`音色：${look.voice}`)
    if (bindings.length) lines.push(bindings.join('；'))
    descriptions.push(lines.join('\n'))
  }
  const voice = input.voice || (voices.size === 1 ? [...voices][0] : undefined)
  const details = descriptions.join('\n\n')
  const text = input.mode === 'tts' ? prompt.trim() : prompt
  return {
    ...input, prompt: details && !text.startsWith(details) ? [details, text].filter(Boolean).join('\n\n') : text,
    assetIds: [...chosen], ...(refs.size || input.entities ? { entities: [...refs.values()] } : {}),
    ...(voice ? { voice } : {})
  }
}
