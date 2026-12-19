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
import { isNativeP4UserCode } from '../../shared/desktop-protocol/native-p4-auth'
import type { PendingRequestStore } from './pending-requests'
import type { ProviderAuthOperation } from './types'
import { safeExternalUrl } from './utils'

export type LoginStage = 'preparing' | 'invoked' | 'authenticated'

/** Native login errors after invocation omit raw provider diagnostics. */
export function describeLoginFailure(
  error: unknown,
  { native, stage, aborted }: { native: boolean; stage: LoginStage; aborted: boolean }
): { message: string; cancelled: boolean } {
  const detail = error instanceof Error ? error.message : String(error)
  const cancelled = stage !== 'authenticated' && (aborted || detail.includes('取消'))
  let message = detail
  if (stage === 'authenticated') {
    message = native ? '认证已保存，但后续刷新失败。' : `认证已保存，但后续刷新失败：${detail}`
  } else if (native && stage === 'invoked') {
    message = cancelled ? '提供商认证已取消；凭据状态请显式刷新确认。' : '提供商认证失败。'
  } else if (cancelled && stage === 'preparing') {
    message = '提供商认证已取消，未启动登录。'
  } else if (cancelled && !detail.includes('取消')) {
    message = '提供商认证已取消；凭据可能已保存，请刷新提供商状态确认。'
  }
  return { message, cancelled }
}

interface ProviderAuthUiOptions {
  pendingRequests: PendingRequestStore
  getCwd: () => string | undefined
  getOperation: () => ProviderAuthOperation | null
  pushState: () => void
  openExternal: (url: string) => Promise<void>
  /** Electron defaults to automatic opening; native composition sets false. */
  autoOpenExternal?: boolean
  /** Observe only after the original state/request has entered its owner Store. */
  sourceObserver?: () => void
}

/** Adapts Pi provider prompts/events to Oneiron's shared interaction channel. */
export class ProviderAuthUi {
  private state: ModelProviderAuthState | null = null
  private readonly emptyReceipt = Object.freeze({})
  #device: { operation: ProviderAuthOperation; receipt: object; userCode: string } | null = null

  getDeviceCodeReceipt(operation: ProviderAuthOperation): { receipt: object; userCode: string } | null {
    const device = this.#device
    if (device?.operation !== operation || this.options.getOperation() !== operation
      || operation.controller.signal.aborted || this.state?.operationId !== operation.id
      || this.state.phase !== 'waiting') return null
    return { receipt: device.receipt, userCode: device.userCode }
  }

  retireDeviceCode(operation: ProviderAuthOperation): void {
    if (this.#device?.operation !== operation) return
    this.#device = null
    if (this.autoOpensExternal) this.options.pushState()
    this.observeSource()
  }

  /** Electron's existing auth-only view; never used by native state or events. */
  getLegacyDisplayState(): ModelProviderAuthState | null {
    const state = this.getState()
    const operation = this.options.getOperation()
    const code = this.autoOpensExternal && operation && this.getDeviceCodeReceipt(operation)
    return state && code ? { ...state, userCode: code.userCode } : state
  }

  private observeSource(): void {
    // Observers publish metadata only; a subscriber failure must preserve the
    // original resolver/Promise and PendingRequestStore ownership.
    try { this.options.sourceObserver?.() } catch { console.error('[oneiron] provider auth source observer failed') }
  }

  /** Private in-process receipt. Public clones are display data only. */
  getSourceReceipt(): object { return this.state ?? this.emptyReceipt }
  getOperationId(): string | undefined { return this.options.getOperation()?.id }
  get autoOpensExternal(): boolean { return this.options.autoOpenExternal !== false }

  getChallengeReceipt(operationId: string): { receipt: object; request: ExtensionUiRequest } | null {
    if (this.getOperationId() !== operationId) return null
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
    if (typeof response.value !== 'string'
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
    if (state?.phase !== 'waiting' || state.operationId !== this.#device?.operation.id) this.#device = null
    if (state) {
      const { userCode: _privateCode, ...display } = state
      this.state = display
    } else this.state = null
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
      timeoutAt: null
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
      this.options.pendingRequests.addProviderAuthUi(id, {
        request,
        operationId,
        resolve: settle,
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
    const code = this.getDeviceCodeReceipt(operation)?.userCode
    this.retireDeviceCode(operation)
    const display = (value: string) => code ? value.replaceAll(code, '••••') : value
    const base = {
      title: display(`${providerName} · ${prompt.message}`),
      placeholder: 'placeholder' in prompt && prompt.placeholder ? display(prompt.placeholder) : undefined
    }
    if (prompt.type === 'select') {
      const optionIds = new Map<string, string>()
      const options = prompt.options.map((option) => {
        const baseLabel = display(option.description
          ? `${option.label} — ${option.description}`
          : option.label)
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
      if (selected === undefined) throw new Error('提供商认证返回了未知选择')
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
    if (this.options.getOperation() !== operation || operation.controller.signal.aborted) return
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
      // Device verification already has its own link; progress/info may echo the code.
      if (this.#device) return
      const links = (event.links ?? []).flatMap((link) => {
        const url = safeExternalUrl(link.url)
        return url ? [{ url, label: link.label }] : []
      })
      this.setState({
        ...base,
        phase: 'waiting',
        message: event.message,
        links: links.length > 0 ? links : base.links
      })
      return
    }

    if (event.type === 'auth_url') {
      const replaced = this.#device
      this.#device = null
      const url = replaced ? this.deviceUrl(event.url, replaced.userCode) : safeExternalUrl(event.url)
      this.setState({
        ...base,
        phase: 'waiting',
        message: (!replaced && event.instructions) || '请在浏览器中完成登录。',
        url: url ?? undefined,
        links: url ? [{ url, label: '打开登录页面' }] : replaced ? [] : base.links
      })
      if (url && this.options.autoOpenExternal !== false) void this.options.openExternal(url).catch((error) => {
        console.error('[oneiron] failed to open provider login URL:', error)
      })
      return
    }

    if (event.type === 'device_code') {
      const userCode = event.userCode
      // Mint a fresh opaque receipt from this callback, without retaining the event
      // object (it can also carry provider-private fields).
      this.#device = authType === 'oauth' && isNativeP4UserCode(userCode)
        ? { operation, receipt: Object.freeze({}), userCode } : null
      const url = this.deviceUrl(event.verificationUri, userCode)
      this.setState({
        ...base,
        phase: 'waiting',
        message: '请在浏览器中输入设备代码以完成登录。',
        url: url ?? undefined,
        links: url ? [{ url, label: '打开验证页面' }] : []
      })
      if (url && this.autoOpensExternal) void this.options.openExternal(url).catch(() => {
        console.error('[oneiron] failed to open provider device URL')
      })
      return
    }

    if (!this.#device) this.setState({
      ...base,
      phase: 'waiting',
      message: event.message
    })
  }

  private deviceUrl(value: string, userCode: string): string | null {
    const url = safeExternalUrl(value)
    if (!url || typeof userCode !== 'string' || !userCode) return url
    try { return decodeURIComponent(url).includes(userCode) ? null : url }
    catch { return null }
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
    if (this.#device?.operation === operation) this.#device = null
    operation.controller.abort()
    if (this.options.getOperation() !== operation) return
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
