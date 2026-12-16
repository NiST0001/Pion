import type { Embedding } from '../../shared/bots'
import { withMemoryModels } from './model-runtime'

// Resolve only at inference. An unlisted embedding ID can use a provider's
// common API root without borrowing a different model's request headers.
export async function providerVectors(agentDir: string, selection: Embedding, input: string[]) {
  const { provider, identifier: model } = selection
  const request = async (baseUrl: string, headers: Headers, dimensions?: number) => {
    headers.set('Content-Type', 'application/json')
    const url = new URL(baseUrl)
    url.pathname = url.pathname.replace(/\/+$/, '') + '/embeddings'
    const response = await fetch(url.href, { method: 'POST', headers,
      body: JSON.stringify({ model, input, dimensions, encoding_format: 'float' }) })
    const source = provider ?? 'LM Studio'
    if (!response.ok) throw new Error(`${source} 向量请求失败：${response.status}`)
    const { data } = await response.json() as { data: { index: number; embedding: number[] }[] }
    return data.sort((a, b) => a.index - b.index).map(row => row.embedding)
  }
  if (provider === undefined) return request(`http://127.0.0.1:${selection.port}/v1`, new Headers())
  return withMemoryModels(agentDir, async runtime => {
    const exact = runtime.getModel(provider, model)
    const resolved = exact ? await runtime.getAuth(exact) : await runtime.getAuth(provider)
    if (!resolved) throw new Error(`请在设置 → 提供商中配置 ${provider}`)
    const { baseUrl, headers, apiKey } = resolved.auth
    let endpoint = baseUrl || exact?.baseUrl
    if (!endpoint) {
      const roots = new Set(runtime.getModels(provider).map(m => m.baseUrl))
      if (roots.size === 1) endpoint = roots.values().next().value
    }
    if (!endpoint) throw new Error(`请在提供商 ${provider} 中登记嵌入模型 ${model} 的 API 地址`)
    const requestHeaders = new Headers()
    if (apiKey) requestHeaders.set('Authorization', `Bearer ${apiKey}`)
    for (const [name, value] of Object.entries(headers ?? {})) {
      if (value === null) requestHeaders.delete(name)
      else requestHeaders.set(name, value)
    }
    return request(endpoint, requestHeaders, selection.dimensions)
  }, false)
}
