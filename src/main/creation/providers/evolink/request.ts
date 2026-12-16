import type { Asset, GenerationInput } from '../../../../shared/creation'
import { mapRequest, type Mapping } from '../mapping'
import { resolveEvoModel } from './catalog'
import type { Route } from './profile'

const common = { model: 'model', prompt: 'prompt', seed: 'seed', resolution: 'resolution' }
const mapping: Mapping = {
  image: { command: '/images/generations', fields: { ...common, ratio: 'size', size: 'size', quality: 'quality' },
    references: { image: 'image_urls' } },
  video: { command: '/videos/generations', fields: { ...common, ratio: 'aspect_ratio', duration: 'duration', generateAudio: 'generate_audio' },
    references: { image: 'image_urls', video: 'video_urls', audio: 'audio_urls' } }
}

function referenceNames(spec: Route, prompt: string) {
  const tags = spec.wire?.tags
  if (!tags) return prompt
  return prompt.replace(/@(image|video|audio)([1-9]\d*)\b/g, (_, type: string, n: string) => {
    if (tags === 'english') return type[0].toUpperCase() + type.slice(1) + ' ' + n
    return tags === 'omni' ? `<<<${type}_${n}>>>` : `@${type}_${n}`
  })
}

// Resolve against the installed route, not a possibly older modelSpec in a saved project.
// No upload is needed to check the complete option and reference combination.
export function evoRequest(input: GenerationInput, assets: Asset[], root: string) {
  const request = { ...input }
  const { fields, command, references } = mapRequest(mapping, request, assets, root)
  const spec = resolveEvoModel(request, references.map(ref => ref.asset))
  const wire = spec.wire
  if (request.resolution) {
    fields[wire?.resolution ?? 'quality'] = request.resolution
    if (!wire?.resolution) delete fields.resolution
  }
  if (wire?.audio && request.generateAudio != null) {
    fields.sound = request.generateAudio ? 'on' : 'off'
    delete fields.generate_audio
  }
  const params: Record<string, string> = {}
  for (const [key, value] of Object.entries(request.options ?? {})) {
    if (key === 'speed' || key === 'thinking_level' || key === 'shot_type') params[key] = value
    else if (key === 'n') fields.n = Number(value)
    else fields[key] = value === 'true' ? true : value === 'false' ? false : value
  }
  const body = (media: Record<string, string[]>) => {
    const payload: Record<string, unknown> = { ...fields, ...media }
    if (Object.keys(params).length) payload.model_params = params
    const images = media.image_urls ?? []
    if (wire?.images) {
      delete payload.image_urls
      if (wire.images === 'prompt') {
        payload.prompt = [...images, request.prompt, ...(request.ratio ? ['--ar ' + request.ratio] : [])].join(' ')
        delete payload.size
      } else {
        payload.image_start = images[0]
        if (images[1]) payload.image_end = images[1]
        if (wire.images === 'wanFrames') payload.generation_mode = images[1] ? 'first_last_frame' : 'first_frame'
      }
    }
    if (wire?.video && media.video_urls) {
      payload.video_url = media.video_urls[0]
      delete payload.video_urls
    }
    if (wire?.soundTrack && media.audio_urls) {
      payload.audio_url = media.audio_urls[0]
      delete payload.audio_urls
    }
    if (wire?.generationType) payload.generation_type = images.length ? 'FIRST&LAST' : 'TEXT'
    if (request.kind === 'video') payload.prompt = referenceNames(spec, request.prompt)
    return payload
  }
  return { command, references, body }
}
