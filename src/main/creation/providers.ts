import {
  CODEX_IMAGE_MODEL_OPTIONS, CODEX_IMAGE_QUALITIES, CODEX_IMAGE_REQUEST_ALIAS, MAX_IMAGE_REFERENCES,
  MAX_IMAGE_REFERENCE_BYTES, MAX_IMAGE_REFERENCE_TOTAL_BYTES, MAX_IMAGE_REFERENCE_TOTAL_PIXELS,
  MAX_IMAGE_REQUEST_DIMENSION, MAX_IMAGE_REQUEST_PIXELS
} from '../../shared/image-generation'
import { MAX_IMAGE_PROMPT_LENGTH } from '../agent/codex-image-transport'
import { dreaminaCapabilities, type DreaminaRunner } from './dreamina'

// Request options only. This route never instantiates a model runtime or reads an account.
export async function providerCapabilities(run?: DreaminaRunner) {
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
    dreamina: await dreaminaCapabilities(run)
  }
}
