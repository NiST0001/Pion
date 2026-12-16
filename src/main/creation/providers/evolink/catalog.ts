import type { Asset, GenerationInput, VisualModelSpec } from '../../../../shared/creation'
import type { VisualKind } from '../mapping'
import { checkOptions, inheritedRatio } from '../options'
import { gptImages } from './families/gpt-image'
import { nanoBanana } from './families/nano-banana'
import { midjourney } from './families/midjourney'
import { images } from './families/images'
import { seedance } from './families/seedance'
import { happyWan, wan, wanImages } from './families/wan'
import { klingModels } from './families/kling'
import { videos } from './families/video'
import type { Route } from './profile'

const image = [...images, ...gptImages, ...nanoBanana, ...midjourney, ...wanImages]
const video = [...seedance, ...wan, ...happyWan, ...klingModels, ...videos]
const visible = ({ wire, check, ...spec }: Route): VisualModelSpec => spec
export const evoModels: Record<VisualKind, VisualModelSpec[]> = { image: image.map(visible), video: video.map(visible) }
const routes = new Map([...image, ...video].map(route => [route.model, route]))

export function evoRoute(kind: GenerationInput['kind'], model?: string) {
  const route = model && routes.get(model)
  if (!route || (route.mode === 'image' ? 'image' : 'video') !== kind) throw new Error('请选择 EvoLink 目录中对应类型的模型')
  return route
}

// Only inherit timeline geometry where this specific route can accept it.
export function videoRatio(model: string | undefined, ratio: string, resolution?: string) {
  const spec = model && routes.get(model)
  if (!spec) return ratio
  if (spec.conflicts?.some(([k, a, other, b]) => k === 'resolution' && a === resolution && other === 'ratio' && b === ratio)) return
  return inheritedRatio(spec.ratios, ratio)
}

export function resolveEvoModel(input: GenerationInput, assets: Asset[]) {
  const spec = evoRoute(input.kind, input.model)
  checkOptions(input, spec, assets)
  spec.check?.(input, assets)
  return spec
}
