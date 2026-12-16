import { createHash } from 'node:crypto'
import type { ModelRuntime } from '@earendil-works/pi-coding-agent'
import type { BotModel, Embedding } from '../../shared/bots'

export const localProvider = 'pion-lmstudio-local'
export const chatPort = 1234
interface LocalModel {
  key: string; type: string; display_name?: string
  loaded_instances: { id: string; config?: { context_length?: number } }[]
  architecture?: string; quantization?: unknown; size_bytes?: number; format?: string
  params_string?: string; max_context_length?: number; embedding_length?: number; selected_variant?: string
}

// Embedding selections survive instance reloads. Chat uses the actual loaded instance.
function embedding(item: LocalModel, port: number): Embedding | undefined {
  const profile = /(?:^|\/)(?:text-embedding-)?qwen3[-_]embedding[-_]8b(?:$|[-_/.])/i.test(item.key)
    ? 'Qwen/Qwen3-Embedding-8B' : /(?:^|\/)(?:text-embedding-)?bge[-_]m3(?:$|[-_/.])/i.test(item.key) ? 'BAAI/bge-m3' : null
  if (!profile) return
  const metadata = { port, key: item.key, type: item.type, architecture: item.architecture ?? null,
    quantization: item.quantization ?? null, size: item.size_bytes ?? null, format: item.format ?? null,
    params: item.params_string ?? null, maxContextLength: item.max_context_length ?? null,
    embeddingLength: item.embedding_length ?? null, selectedVariant: item.selected_variant ?? null }
  const bytes = JSON.stringify(metadata, (_, v) => v && typeof v === 'object' && !Array.isArray(v)
    ? Object.fromEntries(Object.keys(v).sort().map(k => [k, v[k]])) : v)
  return { profile, port, identifier: item.key, modelRevision: createHash('sha256').update(bytes).digest('hex') }
}

export async function localModels(port = chatPort) {
  const response = await fetch(`http://127.0.0.1:${port}/api/v1/models`)
  if (!response.ok) throw new Error(`LM Studio 目录读取失败：${response.status}`)
  const { models } = await response.json() as { models: LocalModel[] }
  const embeddings: Embedding[] = [], chat = []
  for (const item of models) {
    if (item.type === 'embedding') {
      const selection = embedding(item, port)
      if (selection) embeddings.push(selection)
    } else if (item.type === 'llm' && port === chatPort) {
      for (const instance of item.loaded_instances) {
        const contextWindow = instance.config?.context_length ?? item.max_context_length
        if (contextWindow) chat.push({ id: instance.id, name: item.display_name ?? instance.id, contextWindow })
      }
    }
  }
  return { chat, embeddings }
}

export async function registerLocalModels(runtime: ModelRuntime, choices: (BotModel | null)[]) {
  if (!choices.some(m => m?.provider === localProvider && !runtime.getModel(localProvider, m.id))) return
  const { chat } = await localModels()
  runtime.registerProvider(localProvider, { api: 'openai-completions', baseUrl: `http://127.0.0.1:${chatPort}/v1`, apiKey: 'lm-studio',
    models: chat.map(model => ({ ...model, reasoning: false, input: ['text'], maxTokens: Math.min(4096, Math.floor(model.contextWindow / 2)),
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } })) })
}
