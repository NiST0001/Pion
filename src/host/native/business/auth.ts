import { randomUUID } from 'node:crypto'
import type { ModelProviderAuthType } from '../../../shared/types'
import type { ProviderAuthService } from '../../../main/provider-auth'
import type { ProviderAuthUi } from '../../../main/agent/provider-auth-ui'
import { isNativeP4UserCode, type NativeP4AuthState, type NativeP4DeviceCodeReveal } from '../../../shared/desktop-protocol/native-p4-auth'

/** Composition captures these objects from its real ProviderAuthService/UI request
 * store, never from RPC. Keep the original request object as receipt even when
 * ProviderAuthUi.getState() returns a public clone. No credentials in snapshots. */
export interface NativeP4AuthSourceSnapshot {
  /** Stable original facade state/event receipt; rotate on every state change. */
  receipt: object
  state: ReturnType<ProviderAuthUi['getState']>
  deviceCode?: { receipt: object; userCode: string } | null
  challenge: null | {
    receipt: object
    requestId: string
    method: 'input' | 'select'
    title: string
    secret: boolean
    placeholder?: string
    options?: string[]
  }
}
export interface NativeP4AuthSource {
  /** Actual service login/logout Promise, including its local finally/flush. */
  completion: Promise<void>
  read(): NativeP4AuthSourceSnapshot
  cancel(): void
  /** Adapter resolves the exact original PendingRequestStore request only. */
  reply(receipt: object, response: { value: string }): void
}
export interface NativeP4AuthPorts {
  /** Global connection/document owner; deliberately independent of session/cwd. */
  assertOwner(): void
  /** Explicit directory initialization; may materialize the fixed auth runtime. */
  prepare?(): Promise<void>
  changed?(): void
  /** Already materialized metadata. Never invoke auth factory or list methods. */
  readProviders(): readonly { id: string; authMethods: readonly { type: string; interactive: boolean }[] }[] | null
  /** Must reuse the owned ProviderAuthService.login/logout + ProviderAuthUi facade.
   * Source must be registered before SDK callbacks can publish; real service and
   * original request receipts are checked by the adapter. No Electron route.
   * Native facade must disable ProviderAuthUi's legacy automatic event URL open;
   * only this controller's explicit openUrl intent may dispatch a system port.
   * Return a source before admitting side effects; synchronous throw proves no
   * service call was admitted. Calling this port requires explicit auth intent. */
  begin(operation: 'login' | 'logout', provider: string, authType: ModelProviderAuthType, operationId: string): NativeP4AuthSource
  /** Optional real async host operation. Promise spans actual system request.
   * Assert owner immediately at dispatch and completion; no fire-and-forget ACK. */
  openExternal?: (url: string, assertOwner: () => void) => Promise<void>
  /** Request termination of the owned current helper only. Original openExternal
   * Promise remains held through actual child/stdio close; the port stays usable. */
  cancelExternal?: () => void
}
// Type witness for the required canonical service, without loading its module.
export type NativeP4CanonicalAuthService = Pick<ProviderAuthService, 'login' | 'logout'>

function text(value: string, max: number): string { return value.slice(0, max) }
function safeUrl(value: string): string | null {
  try {
    const url = new URL(value)
    return (url.protocol === 'https:' || url.protocol === 'http:') && !url.username && !url.password && value.length <= 8192 ? url.href : null
  } catch { return null }
}
function activeDeviceCode(snapshot: NativeP4AuthSourceSnapshot, id: string, provider: string) {
  const state = snapshot.state
  const device = snapshot.deviceCode
  return state?.operationId === id && state.providerId === provider && state.authType === 'oauth'
    && state.phase === 'waiting' && !snapshot.challenge && device && isNativeP4UserCode(device.userCode) ? device : null
}
export function createNativeP4AuthController(ports: NativeP4AuthPorts) {
  let retired = false
  let revision = 0
  let current: { id: string; provider: string; authType: ModelProviderAuthType; operation: 'login' | 'logout'; source: NativeP4AuthSource; cancelling: boolean; settled: boolean; failed: boolean } | null = null
  let actual: Promise<void> | null = null
  let opening: Promise<void> | null = null
  const consumedChallenges = new WeakSet<object>()
  let publishedChallenge: { receipt: object; requestId: string } | null = null
  let publishedLinks: { id: string; url: string; sourceState: object }[] = []
  const assertOwner = () => { if (retired) throw new Error('Auth owner retired'); ports.assertOwner() }
  let publishedDevice: { id: string; receipt: object } | null = null
  const clearRequests = () => { publishedChallenge = null; publishedLinks = []; publishedDevice = null }
  const changed = () => { try { ports.changed?.() } catch { /* observers never retire the actual operation */ } }
  function read(): NativeP4AuthState {
    assertOwner()
    // Both the event sink and the RPC handlers sample here, before transport scheduling.
    if (revision === Number.MAX_SAFE_INTEGER) throw new Error('Auth snapshot revisions exhausted')
    const base: NativeP4AuthState = { revision: ++revision, availability: 'available', scope: 'global', operationId: current?.id ?? null,
      provider: current?.provider ?? null, authType: current?.operation === 'login' ? current.authType : null,
      phase: 'idle', actualPending: actual !== null || opening !== null, message: '', challenge: null,
      links: [], openUrlAvailability: ports.openExternal ? 'available' : 'unsupported' }
    const catalogue = ports.readProviders(); assertOwner()
    if (catalogue && (catalogue.length > 4096 || catalogue.some(provider => !/^[a-z0-9][a-z0-9._-]{0,127}$/.test(provider.id)))) throw new Error('Auth catalogue invalid')
    base.providersAvailability = catalogue === null ? 'unavailable' : 'available'
    base.providers = (catalogue ?? []).map(provider => ({ id: provider.id,
      oauthInteractive: provider.authMethods.some(method => method.type === 'oauth' && method.interactive),
      apiKeyInteractive: provider.authMethods.some(method => method.type === 'api_key' && method.interactive) }))
    if (!current) return base
    const cancelling = current.cancelling && (!current.settled || opening !== null)
    base.phase = cancelling ? 'cancelling' : !current.settled ? 'waiting'
      : !current.failed ? 'completed' : current.cancelling ? 'cancelled' : 'failed'
    base.message = cancelling ? '已请求取消；等待真实操作收口'
      : current.settled ? '认证操作已收口；凭据状态请显式刷新确认'
      : current.operation === 'logout' ? '正在登出；请等待操作收口' : '等待提供商认证'
    publishedChallenge = null
    if (current.settled || current.cancelling || current.operation === 'logout') { clearRequests(); return base }
    const snapshot = current.source.read(); assertOwner()
    // The facade state must belong to the exact service operation, never a session UI.
    if (snapshot.state?.operationId !== current.id || snapshot.state.providerId !== current.provider || snapshot.state.authType !== current.authType) { clearRequests(); return base }
    const device = activeDeviceCode(snapshot, current.id, current.provider)
    publishedDevice = device ? (publishedDevice?.receipt === device.receipt ? publishedDevice
      : { id: randomUUID(), receipt: device.receipt }) : null
    if (publishedDevice) base.deviceCodeId = publishedDevice.id
    const challenge = snapshot.challenge
    if (challenge && !consumedChallenges.has(challenge.receipt)) {
      if (challenge.options && (challenge.options.length > 200 || challenge.options.some(option => option.length > 4000) || challenge.options.reduce((sum, option) => sum + option.length, 0) > 16000)) throw new Error('Auth challenge exceeds budget')
      publishedChallenge = { receipt: challenge.receipt, requestId: challenge.requestId }
      base.challenge = { requestId: challenge.requestId, method: challenge.method, title: text(challenge.title, 4000),
        secret: challenge.secret, ...(challenge.placeholder ? { placeholder: text(challenge.placeholder, 500) } : {}),
        ...(challenge.options ? { options: [...challenge.options] } : {}) }
    }
    // Only URLs accepted by the real ProviderAuthUi whitelist are receipted here;
    // the UI receives opaque link ids, never arbitrary navigable auth URLs.
    const links = current.authType === 'oauth' ? snapshot.state.links ?? [] : []
    const previousLinks = publishedLinks
    publishedLinks = links.slice(0, 8).flatMap(link => {
      const url = safeUrl(link.url)
      if (!url) return []
      const previous = previousLinks.find(item => item.url === url && item.sourceState === snapshot.receipt)
      return [{ id: previous?.id ?? randomUUID(), url, sourceState: snapshot.receipt }]
    })
    base.links = publishedLinks.map(link => ({ id: link.id, label: '打开认证页面' }))
    return base
  }
  function match(operationId: unknown) {
    assertOwner()
    if (!current || current.operation !== 'login' || current.id !== operationId || current.settled || current.cancelling) throw new Error('Auth operation expired')
    return current
  }
  return {
    read,
    revealDeviceCode(operationId: string, deviceCodeId: string): NativeP4DeviceCodeReveal {
      const entry = match(operationId)
      const published = publishedDevice
      const latest = entry.source.read(); assertOwner()
      const device = activeDeviceCode(latest, entry.id, entry.provider)
      if (!published || published.id !== deviceCodeId || !device || published.receipt !== device.receipt) {
        throw new Error('Auth device code unavailable')
      }
      return { operationId: entry.id, deviceCodeId: published.id, userCode: device.userCode }
    },
    async prepare(): Promise<NativeP4AuthState> {
      assertOwner()
      if (!ports.prepare) throw new Error('Auth directory initialization unsupported')
      if (actual || opening) throw new Error('Auth operation pending')
      const work = Promise.resolve().then(() => { assertOwner(); return ports.prepare!() })
      actual = work
      try { await work; assertOwner() }
      finally { if (actual === work) actual = null; changed() }
      return read()
    },
    begin(operation: 'login' | 'logout', provider: string, authType: ModelProviderAuthType): NativeP4AuthState {
      assertOwner()
      if (actual || opening) throw new Error('Auth operation pending')
      if (operation === 'login' && authType === 'oauth' && !ports.openExternal) throw new Error('Native OAuth requires an owned asynchronous system URL port')
      if ((authType !== 'oauth' && authType !== 'api_key') || !['login', 'logout'].includes(operation)) throw new Error('Invalid provider auth operation')
      const metadata = ports.readProviders(); assertOwner()
      const found = metadata?.find(item => item.id === provider)
      if (!found || (operation === 'login' && !found.authMethods.some(method => method.type === authType && method.interactive))) throw new Error('Exact provider auth unavailable')
      const id = randomUUID()
      // Reserve the global slot before entering any injected facade.
      let release!: () => void
      const reservation = new Promise<void>(resolve => { release = resolve })
      actual = reservation
      try {
        const source = ports.begin(operation, provider, authType, id)
        const entry = { id, provider, authType, operation, source, cancelling: false, settled: false, failed: false }
        current = entry; clearRequests()
        const finish = (failed: boolean) => {
          entry.failed = failed; entry.settled = true
          if (actual === reservation) actual = null
          clearRequests(); release(); changed()
        }
        void Promise.resolve(source.completion).then(() => finish(false), () => finish(true))
        // Retirement may have happened synchronously inside the adapter.
        if (retired && operation === 'login') { entry.cancelling = true; try { source.cancel() } catch { /* retain actual service Promise */ } }
      } catch (error) { if (actual === reservation) actual = null; release(); throw error }
      return read()
    },
    cancel(operationId: string): NativeP4AuthState {
      assertOwner()
      const entry = current
      if (!entry || entry.id !== operationId || (entry.settled && !opening && !entry.cancelling)) throw new Error('Auth operation expired')
      // The canonical logout has no abort signal and may commit after this RPC.
      if (entry.operation === 'logout') throw new Error('Logout cannot be cancelled')
      if (entry.cancelling) return read()
      entry.cancelling = true; clearRequests()
      // Request each cancellation once, retaining both original actual Promises.
      try { if (!entry.settled) entry.source.cancel() }
      finally { if (opening) ports.cancelExternal?.() }
      return read()
    },
    reply(operationId: string, requestId: string, value: string): NativeP4AuthState {
      const entry = match(operationId)
      const receipt = publishedChallenge
      const latest = entry.source.read(); assertOwner()
      if (!receipt || receipt.requestId !== requestId || latest.challenge?.receipt !== receipt.receipt || latest.challenge.requestId !== requestId || latest.state?.operationId !== entry.id || latest.state.providerId !== entry.provider || latest.state.authType !== entry.authType) throw new Error('Auth challenge expired')
      if (value.length > 16000 || (latest.challenge.method === 'select' && !latest.challenge.options?.includes(value))) throw new Error('Invalid auth reply')
      publishedChallenge = null
      consumedChallenges.add(receipt.receipt)
      // Value is passed directly to the original resolver, never retained/logged.
      entry.source.reply(receipt.receipt, { value })
      return read()
    },
    async openUrl(operationId: string, linkId: string): Promise<NativeP4AuthState> {
      const entry = match(operationId)
      if (!ports.openExternal) throw new Error('Native auth external URL unsupported')
      if (opening) throw new Error('Auth URL operation pending')
      const link = publishedLinks.find(item => item.id === linkId)
      const latest = entry.source.read(); const state = latest.state; assertOwner()
      if (!link || link.sourceState !== latest.receipt || state?.operationId !== entry.id || state.providerId !== entry.provider || state.authType !== 'oauth' || !state.links?.some(item => safeUrl(item.url) === link.url)) throw new Error('Auth URL expired')
      // Retain original async host Promise even after cancellation/retirement.
      const work = Promise.resolve().then(() => {
        match(operationId)
        const dispatch = entry.source.read(); assertOwner()
        if (dispatch.receipt !== link.sourceState || dispatch.state?.operationId !== entry.id || dispatch.state.providerId !== entry.provider || dispatch.state.authType !== 'oauth'
          || !dispatch.state.links?.some(item => safeUrl(item.url) === link.url)) throw new Error('Auth URL expired')
        return ports.openExternal!(link.url, () => {
          match(operationId)
          const currentSource = entry.source.read(); assertOwner()
          if (currentSource.receipt !== link.sourceState || currentSource.state?.operationId !== entry.id
            || currentSource.state.providerId !== entry.provider || currentSource.state.authType !== 'oauth'
            || !currentSource.state.links?.some(item => safeUrl(item.url) === link.url)) throw new Error('Auth URL expired')
        })
      })
      opening = work
      try { await work; assertOwner() } finally { if (opening === work) opening = null }
      return read()
    },
    retire(): void {
      retired = true; clearRequests()
      if (current?.operation === 'login' && !current.cancelling) {
        current.cancelling = true
        try { if (!current.settled) current.source.cancel() } catch { /* retain original service Promise */ }
        try { if (opening) ports.cancelExternal?.() } catch { /* retain original opener Promise */ }
      }
    },
    async shutdown(): Promise<void> {
      this.retire()
      await Promise.all([actual, opening].map(promise => promise?.catch(() => undefined)))
    }
  }
}
export type NativeP4AuthController = ReturnType<typeof createNativeP4AuthController>
