import { randomUUID } from 'node:crypto'
import type {
  ExtensionUiRequest,
  ExtensionUiResponse,
  ModelProviderAuthState,
  ModelProviderAuthType
} from '../../shared/types'
import type {
  ProviderAuthEvent,
  ProviderAuthPrompt
} from '../provider-auth'
import type { PendingRequestStore } from './pending-requests'
import type { ProviderAuthOperation } from './types'
import { EXTENSION_UI_TIMEOUT_MS } from './constants'
import { safeExternalUrl } from './utils'

interface ProviderAuthUiOptions {
  pendingRequests: PendingRequestStore
  getCwd: () => string | undefined
  getOperationId: () => string | undefined
  pushState: () => void
  openExternal: (url: string) => Promise<void>
  /** Electron defaults to automatic opening; native composition sets false. */
  autoOpenExternal?: boolean
  /** Observe only after the original state/request has entered its owner Store. */
  sourceObserver?: () => void
}

/** Adapts Pi provider prompts/events to Pion's shared interaction channel. */
export class ProviderAuthUi {
  private state: ModelProviderAuthState | null = null
  private readonly emptyReceipt = Object.freeze({})

  private observeSource(): void {
    // Observers publish metadata only; a subscriber failure must preserve the
    // original resolver/Promise and PendingRequestStore ownership.
    try { this.options.sourceObserver?.() } catch { console.error('[pion] provider auth source observer failed') }
  }

  /** Private in-process receipt. Public clones are display data only. */
  getSourceReceipt(): object { return this.state ?? this.emptyReceipt }
  getOperationId(): string | undefined { return this.options.getOperationId() }
  get autoOpensExternal(): boolean { return this.options.autoOpenExternal !== false }

  getChallengeReceipt(operationId: string): { receipt: object; request: ExtensionUiRequest } | null {
    if (this.options.getOperationId() !== operationId) return null
    for (const display of this.options.pendingRequests.getExtensionUiRequests()) {
      const pending = this.options.pendingRequests.getProviderAuthUi(display.id)
      if (pending?.operationId === operationId) return { receipt: pending.request, request: pending.request }
    }
    return null
  }

  /** Positive consumption of the exact live request; caller-supplied clones fail. */
  replySource(operationId: string, receipt: object, response: { value: string }): void {
    const challenge = this.getChallengeReceipt(operationId)
    if (!challenge || challenge.receipt !== receipt) throw new Error('认证请求已过期')
    const request = challenge.request
    if (request.method !== 'input' && request.method !== 'select') throw new Error('认证回复无效')
    if (typeof response.value !== 'string' || response.value.length > 256000
      || (request.method === 'select' && !request.options?.includes(response.value))) throw new Error('认证回复无效')
    const pending = this.options.pendingRequests.clearProviderAuthUiRequest(request.id)
    if (!pending || pending.request !== receipt) throw new Error('认证请求已过期')
    pending.resolve({ value: response.value })
    this.observeSource()
  }

  constructor(private readonly options: ProviderAuthUiOptions) {}

  getState(): ModelProviderAuthState | null {
    return this.state
      ? {
          ...this.state,
          links: this.state.links?.map((link) => ({ ...link }))
        }
      : null
  }

  setState(state: ModelProviderAuthState | null): void {
    this.state = state
    this.options.pushState()
    this.observeSource()
  }

  request(
    operationId: string,
    input: Omit<ExtensionUiRequest, 'id' | 'cwd' | 'createdAt' | 'timeoutAt'>,
    signals: Array<AbortSignal | undefined>
  ): Promise<ExtensionUiResponse> {
    const activeSignals = [...new Set(signals.filter((signal): signal is AbortSignal => Boolean(signal)))]
    if (activeSignals.some((signal) => signal.aborted)) {
      const error = new Error('提供商认证提示已中止')
      error.name = 'AbortError'
      return Promise.reject(error)
    }

    const id = randomUUID()
    const createdAt = Date.now()
    const request: ExtensionUiRequest = {
      ...input,
      id,
      cwd: this.options.getCwd() ?? '',
      source: 'provider-auth',
      scope: 'global',
      createdAt,
      timeoutAt: createdAt + EXTENSION_UI_TIMEOUT_MS
    }
    return new Promise<ExtensionUiResponse>((resolveResponse, rejectResponse) => {
      let settled = false
      const settle = (response: ExtensionUiResponse): void => {
        if (settled) return
        settled = true
        resolveResponse(response)
        this.observeSource()
      }
      const abort = (): void => {
        const pending = this.options.pendingRequests.clearProviderAuthUiRequest(id)
        if (!pending || settled) return
        settled = true
        const error = new Error('提供商认证提示已中止')
        error.name = 'AbortError'
        rejectResponse(error)
        this.observeSource()
      }
      for (const signal of activeSignals) signal.addEventListener('abort', abort, { once: true })
      const removeAbortListener = (): void => {
        for (const signal of activeSignals) signal.removeEventListener('abort', abort)
      }
      const timeout = setTimeout(() => {
        const pending = this.options.pendingRequests.clearProviderAuthUiRequest(id)
        pending?.resolve({ cancelled: true })
      }, EXTENSION_UI_TIMEOUT_MS)
      this.options.pendingRequests.addProviderAuthUi(id, {
        request,
        operationId,
        resolve: settle,
        timeout,
        removeAbortListener
      })
      this.observeSource()
    })
  }

  async prompt(
    operation: ProviderAuthOperation,
    providerName: string,
    prompt: ProviderAuthPrompt
  ): Promise<string> {
    const base = {
      title: `${providerName} · ${prompt.message}`.slice(0, 4_000),
      placeholder: 'placeholder' in prompt ? prompt.placeholder?.slice(0, 500) : undefined
    }
    if (prompt.type === 'select') {
      const optionIds = new Map<string, string>()
      const options = prompt.options.slice(0, 200).map((option) => {
        const baseLabel = (option.description
          ? `${option.label} — ${option.description}`
          : option.label).slice(0, 4_000)
        let label = baseLabel
        let suffix = 2
        while (optionIds.has(label)) label = `${baseLabel} (${suffix++})`
        optionIds.set(label, option.id)
        return label
      })
      if (options.length === 0) throw new Error('提供商认证没有可选项')
      const response = await this.request(operation.id, {
        ...base,
        method: 'select',
        options
      }, [operation.controller.signal, prompt.signal])
      if ('cancelled' in response) {
        operation.controller.abort()
        throw new Error('提供商认证已取消')
      }
      if (!('value' in response)) throw new Error('提供商认证返回了无效选择')
      const selected = optionIds.get(response.value)
      if (!selected) throw new Error('提供商认证返回了未知选择')
      return selected
    }

    const response = await this.request(operation.id, {
      ...base,
      method: 'input',
      secret: prompt.type === 'secret'
    }, [operation.controller.signal, prompt.signal])
    if ('cancelled' in response) {
      operation.controller.abort()
      throw new Error('提供商认证已取消')
    }
    if (!('value' in response)) throw new Error('提供商认证没有返回输入内容')
    return response.value
  }

  handleEvent(
    operation: ProviderAuthOperation,
    providerId: string,
    providerName: string,
    authType: ModelProviderAuthType,
    event: ProviderAuthEvent
  ): void {
    if (this.options.getOperationId() !== operation.id) return
    const previous = this.state?.operationId === operation.id ? this.state : undefined
    const base: ModelProviderAuthState = previous ?? {
      operationId: operation.id,
      providerId,
      providerName,
      authType,
      phase: 'waiting',
      message: '正在等待 Pi 提供商认证...',
      startedAt: Date.now()
    }

    if (event.type === 'info') {
      const links = (event.links ?? []).slice(0, 8).flatMap((link) => {
        const url = safeExternalUrl(link.url)
        return url ? [{ url, label: link.label?.slice(0, 200) }] : []
      })
      this.setState({
        ...base,
        phase: 'waiting',
        message: event.message.slice(0, 8_000),
        links: links.length > 0 ? links : base.links
      })
      return
    }

    if (event.type === 'auth_url') {
      const url = safeExternalUrl(event.url)
      this.setState({
        ...base,
        phase: 'waiting',
        message: event.instructions?.slice(0, 8_000) || '请在浏览器中完成登录。',
        url: url ?? undefined,
        links: url ? [{ url, label: '打开登录页面' }] : base.links
      })
      if (url && this.options.autoOpenExternal !== false) void this.options.openExternal(url).catch((error) => {
        console.error('[pion] failed to open provider login URL:', error)
      })
      return
    }

    if (event.type === 'device_code') {
      const url = safeExternalUrl(event.verificationUri)
      this.setState({
        ...base,
        phase: 'waiting',
        message: '请在浏览器中输入设备代码以完成登录。',
        url: url ?? undefined,
        links: url ? [{ url, label: '打开验证页面' }] : base.links,
        userCode: event.userCode.slice(0, 256)
      })
      if (url && this.options.autoOpenExternal !== false) void this.options.openExternal(url).catch((error) => {
        console.error('[pion] failed to open provider device URL:', error)
      })
      return
    }

    this.setState({
      ...base,
      phase: 'waiting',
      message: event.message.slice(0, 8_000)
    })
  }

  async openUrl(value: string): Promise<void> {
    const url = safeExternalUrl(value)
    const allowed = this.state?.links?.some((link) => link.url === url)
      || this.state?.url === url
    if (!url || !allowed) throw new Error('认证链接无效或已过期')
    await this.options.openExternal(url)
  }

  cancel(operation: ProviderAuthOperation | null): void {
    if (!operation) return
    operation.controller.abort()
    this.options.pendingRequests.clearProviderAuthUiRequests(operation.id)
    const state = this.state
    if (state?.operationId === operation.id) {
      this.setState({
        ...state,
        phase: 'cancelled',
        message: '提供商认证已取消。'
      })
    }
  }


}
