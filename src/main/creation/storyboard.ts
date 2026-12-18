import type { CreationProject, Director, EntityRef, GenerationInput, Keyframe, Shot, Track } from '../../shared/creation'
import { subject } from './lanes'
import { videoRatio } from './providers/evolink/catalog'
import { inheritedRatio } from './providers/options'
import { assetMentions, mentions, resolveEntity } from './entities'
import { framesToSeconds, modelDurations, secondsToFrames, shotPlan } from './timeline'

type FrameSpan = { start: number; duration: number; assetId?: string }

/** Hold submitted pictures until the next picture or cut, including empty spans in the reference video. */
export function storyboardFrames(track: Track): FrameSpan[] {
  const spans: FrameSpan[] = []
  for (const shot of shotPlan(track)) {
    const { end } = shot
    const pictures = shot.frames.filter(frame => frame.submit)
    const first = pictures[0]
    const blankEnd = first ? (shot.extendFirst ? shot.start : first.at) : end
    if (blankEnd > shot.start) spans.push({ start: shot.start, duration: blankEnd - shot.start })
    pictures.forEach((frame, index) => {
      const start = index === 0 && shot.extendFirst ? shot.start : frame.at
      const duration = (pictures[index + 1]?.at ?? end) - start
      if (duration > 0) spans.push({ start, duration, assetId: frame.assetId })
    })
  }
  return spans
}

function aspectRatio(width: number, height: number): string {
  let a = width, b = height
  while (b) [a, b] = [b, a % b]
  return `${width / a}:${height / a}`
}

/** Compile one generation clip into one request. Only the final project resolver expands visual descriptions and media. */
export function compileTrack(project: CreationProject, sequenceId: string, trackId: string): GenerationInput {
  const sequence = project.sequences.find(item => item.id === sequenceId)
  if (!sequence) throw new Error('找不到视频')
  const track = subject(sequence, trackId)
  if (!track || (track.kind !== 'aiVideo' && track.kind !== 'aiAudio')) throw new Error('请选择视频或音频生成片段')

  const video = track.kind === 'aiVideo'
  const provider: GenerationInput['provider'] = video ? track.provider ?? 'jimeng-novel' : 'local'
  const mode = track.mode ?? (video ? 'references' : 'music')
  const time = (frame: number) => {
    const seconds = framesToSeconds(sequence, frame)
    return `${video ? Math.round(seconds) : Number(seconds.toFixed(6))}s`
  }
  const refs = new Map<string, { ref: EntityRef; name: string; voice?: string }>()
  const entityRef = (ref: EntityRef) => {
    const key = JSON.stringify([ref.entityId, ref.variantId])
    const cached = refs.get(key)
    if (cached) return cached
    const { name, voice } = resolveEntity(project, ref)
    const item = { ref: { ...ref }, name, voice }
    refs.set(key, item)
    return item
  }
  const assets = new Map(project.assets.map(asset => [asset.id, asset.kind]))
  const selected = new Map<string, string>()
  const counts = { image: 0, video: 0, audio: 0 }
  const reference = (assetId: string) => {
    const previous = selected.get(assetId)
    if (previous) return previous
    const kind = assets.get(assetId) ?? 'image'
    const label = kind === 'audio' ? '参考音频' : kind === 'video' ? '参考视频' : '参考图'
    const index = ++counts[kind]
    const title = mode === 'animatic' ? '参考视频画面' : provider === 'evolink' ? `@${kind}${index}` : `${label} ${index}`
    selected.set(assetId, title)
    return title
  }
  const director = track.director ?? { prompt: '' }
  const describe = (layer: Director | Keyframe, shot?: Shot) => {
    const { prompt, entities = [], fields = {}, assetIds = [] } = layer
    const parts = [prompt, ...Object.entries(fields).filter(([, value]) => video || value.trim())
      .map(([name, value]) => `${name}：${value}`)]
    for (const [i, text] of parts.entries()) {
      parts[i] = assetMentions(project, text, item => {
        if (mode !== 'animatic') return reference(item.id)
        const extras = [...new Set(track.director?.animaticAssetIds)]
        const index = extras.filter(id => assets.get(id) === item.kind).indexOf(item.id)
        if (index < 0) throw new Error(`请在预演视频的另附原件中选择「${item.name}」`)
        const n = index + (item.kind === 'video' ? 2 : 1)
        return provider === 'evolink' ? `@${item.kind}${n}` : `另附素材 ${extras.indexOf(item.id) + 1}`
      })
    }
    // Resolve each name against the nearest cast before joining the shots.
    if (video) {
      const parents = [shot?.entities, director.entities]
      for (const [i, text] of parts.entries()) {
        parts[i] = mentions(project, { prompt: text, entities, parents, materialTags: provider === 'evolink' }, entityRef, ref => `@${entityRef(ref).name}`)
      }
    }
    for (const ref of entities) {
      const tag = `@${entityRef(ref).name}`
      if (!parts.some(part => part.includes(tag))) parts.push(tag)
    }
    // An animatic uploads only the rendered, opted-in frame spans. Keep other selections for references mode.
    const frame = 'assetId' in layer ? layer : undefined
    const materials = new Set(frame?.submit ? [frame.assetId] : [])
    if (mode === 'references') for (const id of assetIds) if (id !== frame?.assetId) materials.add(id)
    return [...Array.from(materials, reference), ...parts].filter(Boolean).join('；')
  }
  const lines = [`片段 [${time(track.duration)}，${track.duration} 帧]：${describe(director)}`]
  const base = () => ({
    provider, mode, sequenceId, trackId,
    duration: modelDurations(track)
      ?.find(seconds => secondsToFrames(sequence, seconds) === track.duration) ?? framesToSeconds(sequence, track.duration),
    prompt: lines.join('\n'), entities: Array.from(refs.values(), item => item.ref), assetIds: [...selected.keys()]
  })
  if (video) {
    shotPlan(track).forEach((shot, index) => {
      const start = time(shot.start), end = time(shot.end)
      const span = start === end ? start : `${start}–${end}`
      lines.push(`镜头 ${index + 1} [${span}]：${describe(shot)}`)
      for (const frame of shot.frames) {
        const notes = describe(frame, shot)
        if (notes) lines.push(`  关键帧 [${time(frame.at)}]：${notes}`)
      }
    })
    const aspect = aspectRatio(sequence.width, sequence.height)
    const ratio = track.ratio ?? (provider === 'evolink' ? videoRatio(track.model, aspect, track.resolution)
      : inheritedRatio(track.modelSpec?.ratios, aspect))
    return { ...base(), kind: 'video', model: track.model, ratio,
      resolution: track.resolution, seed: track.seed, generateAudio: track.generateAudio, options: track.options }
  }

  // Resolve speaker tags in their own cue. The shared TTS projection strips tags without appending
  // descriptions or selecting media. Music / SFX retain their original cue text and use voice hints.
  const speakerTags = (text: string, entities: EntityRef[] = []) => {
    if (text.includes('@')) {
      // A sole pinned track look disambiguates the bare name. An explicitly named different speaker takes its place.
      const fallback = !entities.length && director.entities?.length === 1 ? director.entities : undefined
      const mentioned = [...entities]
      text = mentions(project, { mode: 'tts', prompt: assetMentions(project, text, () => ''), entities: fallback ?? entities }, ref => mentioned.push(ref))
      entities = mentioned
    }
    return { text: text.trim(), entities }
  }
  const voicesOf = (entities: EntityRef[]) => entities.flatMap(ref => entityRef(ref).voice || [])
  const speech = ({ prompt, entities, fields }: Director) => {
    const line = speakerTags(prompt, entities)
    // Only casting fields can assign a TTS speaker. Mentions in acting notes stay on the local sheet.
    const casting = mode === 'tts' ? [fields?.配音者, fields?.角色].find(value => value?.includes('@'))
      : Object.values(fields ?? {}).join('\n')
    const extra = casting?.includes('@') ? speakerTags(casting, entities).entities : []
    const spoken = voicesOf(line.entities)
    const cast = voicesOf(extra)
    const voices = mode === 'tts' && cast.length ? cast : [...spoken, ...cast]
    return { text: line.text, voices: [...new Set(voices)] }
  }
  const voices = new Set<string>()
  const script: string[] = []
  const speaker = speech(director)
  const label = mode === 'tts' ? '台词' : mode === 'sfx' ? '音效' : '音乐'
  const cues = (track.cues ?? []).filter(cue => cue.at >= 0 && cue.at < track.duration).sort((a, b) => a.at - b.at)
  for (const cue of cues) {
    const end = cue.duration === undefined ? '' : `–${time(Math.min(track.duration, cue.at + cue.duration))}`
    const direction = { prompt: cue.text, entities: cue.entity ? [cue.entity] : [], fields: cue.fields }
    const notes = describe(direction)
    const line = speech(direction)
    const override = cue.voice?.trim() || (cue.entity && entityRef(cue.entity).voice)
    const effective = override ? [override] : line.voices.length ? line.voices : speaker.voices
    if (mode === 'tts' && line.text) {
      script.push(line.text)
      for (const name of effective) voices.add(name)
    }
    const noteOnly = mode === 'tts' && !line.text
    const detail = [notes, !noteOnly && effective.length ? `音色：${effective.join('、')}` : ''].filter(Boolean).join('；')
    lines.push(`${noteOnly ? '备注' : label} [${time(cue.at)}${end}]：${detail}`)
  }
  // A saved music model stays on the track when switching modes. SFX is a local draft only.
  if (mode === 'sfx') return { ...base(), kind: 'audio' }
  if (mode !== 'tts') return { ...base(), kind: 'audio', model: track.model }
  // TTS reads the prompt verbatim. Keep the timing and stage directions only on the local cue sheet.
  if (!track.cues?.length) {
    script.push(speaker.text)
    for (const name of speaker.voices) voices.add(name)
  }
  if (voices.size > 1) throw new Error('每段配音只支持一种音色，请统一音色或将不同角色分成多个片段')
  const request = base()
  const [voice] = voices
  // The final resolver infers a voice from a sole reference. A silent marker must never cast the dialogue.
  if (!voice) request.entities = request.entities.filter(ref => !entityRef(ref).voice)
  return { ...request, kind: 'audio', prompt: script.join('\n'), cueSheet: request.prompt, voice }
}
