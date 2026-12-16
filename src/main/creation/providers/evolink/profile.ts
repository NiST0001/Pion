import type { Asset, GenerationInput, VisualModelSpec } from '../../../../shared/creation'

// Bindings are private to the transport. The editor and the agent see the same public choices.
export interface Route extends VisualModelSpec {
  provider: 'evolink'; family: string; references: NonNullable<VisualModelSpec['references']>
  check?: (input: GenerationInput, assets: Asset[]) => void
  wire?: {
    resolution?: 'resolution'; audio?: 'sound'; images?: 'frames' | 'wanFrames' | 'prompt'
    tags?: 'english' | 'kling' | 'omni'; video?: 'video_url'; soundTrack?: 'audio_url'; generationType?: 'veo'
  }
}
type Choices = Partial<Omit<Route, 'provider' | 'family' | 'model' | 'name' | 'mode'>>
export const seconds = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i)
export const portrait = ['16:9', '9:16', '1:1']
export const standard = [...portrait, '4:3', '3:4']
export const wide = [...standard, '21:9']
export const adaptive = ['adaptive', ...wide]
export const still = ['auto', '1:1', '2:3', '3:2', '3:4', '4:3', '4:5', '5:4', '9:16', '16:9', '21:9']
export const full = [...still, '9:21']
export const panoramic = [...full, '1:2', '2:1', '1:3', '3:1']
export const hd = ['720p', '1080p']
export const sd = ['480p', ...hd]
export const uhd = [...sd, '4k']
export const videoFormat = { output_format: ['mp4', 'mov'] }
export const extend = { prompt_extend: ['true', 'false'] }
export const imageBatch = (max: number) => ({ n: Array.from({ length: max }, (_, i) => String(i + 1)) })

export const mediaSeconds = (assets: Asset[], kind: 'audio' | 'video') =>
  assets.reduce((sum, a) => a.kind === kind ? sum + (a.duration ?? 0) : sum, 0)

export function referenceSeconds(max: number): Route['check'] {
  return (_, assets) => {
    if (mediaSeconds(assets, 'video') > max || mediaSeconds(assets, 'audio') > max) {
      throw new Error(`该版本参考视频、音频分别至多 ${max} 秒`)
    }
  }
}

export function refs(image = 0, video = 0, audio = 0, min = 1, max = image + video + audio): Route['references'] {
  const types = Object.entries({ image, video, audio }).filter(([, n]) => n > 0)
    .map(([mediaType, limit]) => ({ mediaType, min: 0, max: limit }))
  if (types.length === 1) types[0].min = min
  return { min, max, types }
}

export function image(family: string, model: string, name: string, count: number, choices: Choices): Route {
  return { provider: 'evolink', family, model, name, mode: 'image', references: refs(count, 0, 0, 0), ...choices }
}

export function video(family: string, model: string, mode: 't2v' | 'i2v' | 'm2v' | 'video',
  durations: number[], resolutions: string[], ratios: string[], choices: Choices = {}): Route {
  return { provider: 'evolink', family, model, mode, durations, resolutions, ratios,
    references: mode === 'i2v' ? refs(2) : refs(0, 0, 0, 0), ...choices }
}
