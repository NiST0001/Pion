import {
  CODEX_IMAGE_MODEL_OPTIONS, CODEX_IMAGE_QUALITIES, CODEX_IMAGE_REQUEST_ALIAS, MAX_IMAGE_REFERENCES,
  MAX_IMAGE_REFERENCE_BYTES, MAX_IMAGE_REFERENCE_TOTAL_BYTES, MAX_IMAGE_REFERENCE_TOTAL_PIXELS,
  MAX_IMAGE_REQUEST_DIMENSION, MAX_IMAGE_REQUEST_PIXELS
} from '../../../shared/image-generation'
import { MAX_IMAGE_PROMPT_LENGTH } from '../../agent/codex-image-transport'
import type { Asset, CreationGuard, GenerationInput, GenerationJob, OpenProject, VisualModelSpec } from '../../../shared/creation'
import { jimengCapabilities, jimengModels, runJimeng } from './jimeng'
import { evoModels, resolveEvoModel } from './evolink/catalog'
import { runEvoLink } from './evolink'
import type { Result } from './mapping'
import { checkOptions } from './options'

// Request options only. This route never instantiates a model runtime or reads an account.
export async function providerCapabilities() {
  return {
    codex: {
      modes: { image: ['t2i', 'i2i'] }, output: 'PNG', count: 1, maxPromptLength: MAX_IMAGE_PROMPT_LENGTH,
      models: CODEX_IMAGE_MODEL_OPTIONS, defaultModel: CODEX_IMAGE_REQUEST_ALIAS,
      qualities: CODEX_IMAGE_QUALITIES, defaultQuality: 'auto',
      size: { default: 'auto', step: 16, maxEdge: MAX_IMAGE_REQUEST_DIMENSION, maxPixels: MAX_IMAGE_REQUEST_PIXELS, maxRatio: 3 },
      references: { formats: ['PNG', 'JPEG'], maxCount: MAX_IMAGE_REFERENCES, maxBytes: MAX_IMAGE_REFERENCE_BYTES,
        totalBytes: MAX_IMAGE_REFERENCE_TOTAL_BYTES, totalPixels: MAX_IMAGE_REFERENCE_TOTAL_PIXELS },
      notice: '仅支持文生图和参考图编辑，单张新 PNG。未接遮罩、输入保真度和远端进度查询。实际模型版本未报告，2.5 订阅兼容性待验。'
    },
    'jimeng-novel': await jimengCapabilities(),
    evolink: { configured: !!process.env.EVOLINK_API_KEY?.trim(), models: evoModels }
  }
}

export async function providerModels(provider: unknown, kind: unknown, guard: CreationGuard, model?: unknown) {
  if (kind !== 'image' && kind !== 'video') throw new Error('请选择图像或视频')
  if (provider === 'evolink') return { provider, kind, models: evoModels[kind] }
  if (provider === 'jimeng-novel' || provider == null) {
    return { provider: 'jimeng-novel', kind, models: await jimengModels(kind, guard, undefined, typeof model === 'string' ? model : undefined) }
  }
  throw new Error('请选择即梦短剧或 EvoLink')
}

export function prepareVisual(input: GenerationInput, assets: Asset[], selected?: VisualModelSpec) {
  const { kind, provider, model, duration, mode, seed, generateAudio, effort } = input
  if (kind !== 'image' && kind !== 'video' || provider !== 'jimeng-novel' && provider !== 'evolink') {
    throw new Error('请选择图像或视频生成服务')
  }
  if (!model?.trim()) throw new Error('请先选择或填写生成模型')
  if (provider === 'jimeng-novel' && (input.size || input.quality || Object.keys(input.options ?? {}).length)) {
    throw new Error('即梦短剧请使用当前模型的画面比例和分辨率')
  }
  if (kind === 'image' && (duration != null || generateAudio != null || mode && mode !== 'references')) {
    throw new Error('图像任务请移除视频参数')
  }
  if (kind === 'video') {
    if (mode && mode !== 'references' && mode !== 'animatic') throw new Error('请选择多素材参考或预演视频参考')
    if (mode === 'animatic' && assets[0]?.kind !== 'video') throw new Error('预演视频须作为首项参考素材')
    if (duration != null && (!Number.isInteger(duration) || duration <= 0)) throw new Error('请将视频时长调整为整数秒')
    if (generateAudio != null && typeof generateAudio !== 'boolean') throw new Error('同步音频请使用开关值')
  }
  if (provider === 'jimeng-novel' && seed != null && (kind !== 'video' || !Number.isSafeInteger(seed))) throw new Error('即梦短剧视频的随机种子请填整数')
  if (effort && (provider !== 'jimeng-novel' || kind !== 'image')) throw new Error('推理档位仅用于即梦短剧图像')
  if (provider === 'jimeng-novel' && selected?.provider === provider && selected.model === model && selected.mode === kind) {
    checkOptions(input, selected, assets)
  }
  if (provider === 'evolink') {
    const route = resolveEvoModel(input, assets)
    if (kind === 'video') return route.mode === 'video' ? (assets.length ? 'i2v' : 't2v') : route.mode
  }
  return kind === 'image' ? (assets.length ? 'i2i' : 't2i') : (assets.length ? 'm2v' : 't2v')
}

export function runVisual(open: OpenProject, job: GenerationJob, action: 'confirm' | 'status', guard: CreationGuard): Promise<Result> {
  if (job.input.provider === 'jimeng-novel') return runJimeng(open, job, action, guard)
  if (job.input.provider === 'evolink') return runEvoLink(open, job, action, guard)
  throw new Error('请选择即梦短剧或 EvoLink')
}
