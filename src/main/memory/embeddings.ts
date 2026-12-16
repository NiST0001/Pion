import type { Embedding } from '../../shared/bots'
import { digest } from '../bots/postgres-schema'
import { providerVectors } from './provider-embeddings'

// Only the provider ID is saved. The SDK owns endpoint and credential resolution.
export function providerEmbedding(provider: string, id: string, dimensions?: number): Embedding {
  const identifier = id.trim()
  if (!identifier) throw new Error('请填写嵌入模型 ID')
  return { provider, identifier, ...(dimensions ? { dimensions } : {}),
    modelRevision: digest(['provider-embedding', provider, identifier, dimensions]) }
}

// Some LM Studio catalogs omit the width. Preserve the two original presets
// for saved selections; every other model can report its width at inference.
export function embeddingDimensions(key: string, reported?: number) {
  if (reported) return reported
  if (/(?:^|\/)(?:text-embedding-)?qwen3[-_]embedding[-_]8b(?:$|[-_/.])/i.test(key)) return 4096
  if (/(?:^|\/)(?:text-embedding-)?bge[-_]m3(?:$|[-_/.])/i.test(key)) return 1024
}

export function embeddingOptions(selection: Embedding) {
  const { identifier: model, modelRevision, port } = selection
  const key = selection.profile ?? model
  const dimensions = embeddingDimensions(key, selection.dimensions)
  const baseUrl = port === undefined ? undefined : `http://127.0.0.1:${port}/v1`
  const queryPrefix = /(?:^|\/)(?:text-embedding-)?qwen3[-_]embedding(?:$|[-_/.])/i.test(key)
    ? 'Instruct: Given a question, retrieve passages that answer the question\nQuery: ' : ''
  const binding = (width = dimensions) => digest([model, modelRevision, width, queryPrefix])
  const batch = (agentDir: string, input: string[]) => providerVectors(agentDir, selection, input)
  const embed = async (agentDir: string, text: string, query = false) =>
    (await batch(agentDir, [(query ? queryPrefix : '') + text]))[0]
  return { model, baseUrl, dimensions, queryPrefix, binding, embed, batch }
}
