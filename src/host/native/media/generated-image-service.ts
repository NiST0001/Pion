import { parseDesktopJson } from '../../../shared/desktop-protocol/handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeGeneratedImageMetadata } from '../../../shared/native-generated-images'
import { NativeGeneratedImageStore, type NativeGeneratedImageClaimer } from './generated-images'
import { nativeDisplayPayload } from '../conversation/display-payload'

export type NativeGeneratedImageScope = Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>
export interface NativeGeneratedImageServicePorts {
  owner: { assertCurrent(): void }
  captureClaim(target: NativeConversationTarget, ownerGuard: () => void): NativeGeneratedImageClaimer | null
  selectedTarget(): NativeConversationTarget | null
  canonicalTarget(target: NativeConversationTarget): NativeConversationTarget
  assertSelected(target: NativeConversationTarget): () => void
  publish(channel: 'pion:native-generated-image', payload: { target: NativeConversationTarget; metadata: NativeGeneratedImageMetadata }): void | Promise<void>
}
function fail(): never { throw new Error('Native generated image source rejected') }
const uuid = (value: unknown): value is string => typeof value === 'string'
  && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(value)
const sameScope = (a: NativeGeneratedImageScope, b: NativeGeneratedImageScope): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
const sameTarget = (a: NativeConversationTarget, b: NativeConversationTarget): boolean =>
  sameScope(a, b) && a.selectionRevision === b.selectionRevision
const target = (value: unknown): NativeConversationTarget =>
  parseNativeConversationParams('conversation.select', JSON.stringify({ target: value })).target
function metadata(value: NativeGeneratedImageMetadata): NativeGeneratedImageMetadata {
  if (Object.getPrototypeOf(value) !== Object.prototype || !uuid(value.id)
    || !Number.isSafeInteger(value.width) || value.width < 1 || value.width > 4096
    || !Number.isSafeInteger(value.height) || value.height < 1 || value.height > 4096
    || value.width * value.height > 16_000_000 || !Number.isSafeInteger(value.byteLength)
    || value.byteLength < 1 || value.byteLength > 16 * 1024 * 1024 || value.resolvedModel !== null
    || !['gpt-image-2', 'gpt-image-2.5-flare', 'gpt-image-2.5-sunburst'].includes(value.requestedModel)) fail()
  return { id: value.id, width: value.width, height: value.height, byteLength: value.byteLength,
    requestedModel: value.requestedModel, resolvedModel: null }
}

/** Connection-private adapter. Only the real FD3 observer invokes retain; peer
 * requests never carry a source receipt, bytes, path or a source-selection epoch.
 * Capturing the claim uses owner authority alone so background output retains its
 * actual scope. Selection authority is acquired separately for each UI operation.
 */
export function createNativeGeneratedImageService(ports: NativeGeneratedImageServicePorts) {
  let retired = false
  let closing: Promise<void> | undefined
  const claims = new WeakMap<object, NativeGeneratedImageClaimer>()
  const scopes = new Map<string, NativeGeneratedImageScope>()
  const pending = new Set<Promise<unknown>>()
  const owner = (): void => { ports.owner.assertCurrent(); if (retired) fail() }
  const store = new NativeGeneratedImageStore(ports.owner, receipt => {
    const claim = claims.get(receipt)
    claims.delete(receipt)
    return claim?.(receipt)
  })
  const track = <T>(operation: Promise<T>): Promise<T> => {
    pending.add(operation)
    void operation.then(() => pending.delete(operation), () => pending.delete(operation))
    return operation
  }
  const selection = (intent: NativeConversationTarget) => {
    owner()
    const selectedGuard = ports.assertSelected(intent)
    const scope = target(ports.canonicalTarget(intent))
    const guard = () => {
      owner(); selectedGuard()
      const active = ports.selectedTarget()
      if (!active || !sameTarget(active, scope) || !sameTarget(target(ports.canonicalTarget(intent)), scope)) fail()
    }
    guard()
    return { scope, guard }
  }
  const parse = (raw: unknown, withId: boolean): { target: NativeConversationTarget; id?: string } => {
    const parsed = parseDesktopJson(raw, 32 * 1024)
    if (!parsed.ok || !parsed.value || typeof parsed.value !== 'object' || Array.isArray(parsed.value)) fail()
    const value = parsed.value as Record<string, unknown>
    if (Object.getPrototypeOf(value) !== Object.prototype || Object.keys(value).length !== (withId ? 2 : 1)
      || !Object.hasOwn(value, 'target') || (withId && (!Object.hasOwn(value, 'id') || !uuid(value.id)))) fail()
    // All structural validation precedes even capture of a backend/selection guard.
    return { target: target(value.target), ...(withId ? { id: value.id as string } : {}) }
  }
  const image = (raw: unknown) => {
    const params = parse(raw, true)
    const selected = selection(params.target)
    const scope = scopes.get(params.id!)
    if (!scope || !sameScope(scope, selected.scope)) fail()
    metadata(store.describe(ports.owner, params.id!, selected.guard))
    return { target: params.target, id: params.id!, guard: selected.guard }
  }
  function list(raw: unknown) {
    const params = parse(raw, false)
    const { scope, guard } = selection(params.target)
    const images: NativeGeneratedImageMetadata[] = []
    for (const [id, retainedScope] of scopes) {
      if (!sameScope(scope, retainedScope)) continue
      guard()
      try { images.push(metadata(store.describe(ports.owner, id, guard))) }
      catch { guard() } // A retired private source is absent; other sources remain readable.
    }
    guard()
    const result = { target: params.target, images }
    nativeDisplayPayload(result)
    return result
  }
  function preview(raw: unknown) {
    const params = image(raw)
    const operation = store.preview(ports.owner, params.id, params.guard).then(result => {
      params.guard()
      const thumbnail = result.thumbnail
      // The Store decoded/re-encoded and verified this independent PNG. Bound
      // base64 separately from ordinary G1 metadata, without touching originals.
      if (result.id !== params.id || thumbnail.mimeType !== 'image/png'
        || !Number.isSafeInteger(thumbnail.width) || thumbnail.width < 1 || thumbnail.width > 512
        || !Number.isSafeInteger(thumbnail.height) || thumbnail.height < 1 || thumbnail.height > 512
        || typeof thumbnail.data !== 'string' || thumbnail.data.length > 128 * 1024
        || !/^[A-Za-z0-9+/]*={0,2}$/.test(thumbnail.data)) fail()
      nativeDisplayPayload({ target: params.target, id: params.id, thumbnail: { ...thumbnail, data: '' } })
      return { target: params.target, id: params.id, thumbnail: { ...thumbnail } }
    })
    return track(operation)
  }
  function selectReference(raw: unknown) {
    const params = image(raw)
    const reference = store.selectReference(ports.owner, params.id, params.guard)
    params.guard()
    const result = { target: params.target, id: reference.id, path: reference.path, mimeType: reference.mimeType }
    nativeDisplayPayload(result)
    return result
  }
  function retain(receipt: object, actualScope: NativeGeneratedImageScope): Promise<void> {
    // This scope is supplied exclusively by the actual FD3 owner. Revision 1 is
    // a local lookup correlation, never a peer selection credential.
    owner()
    const scope = target({ cwd: actualScope.cwd, sessionPath: actualScope.sessionPath,
      sessionId: actualScope.sessionId, selectionRevision: 1 })
    const claim = ports.captureClaim(scope, owner)
    if (!claim || !receipt || typeof receipt !== 'object' || claims.has(receipt)) fail()
    claims.set(receipt, claim)
    let retained: NativeGeneratedImageMetadata
    try { retained = store.retain(ports.owner, receipt, owner) }
    finally { claims.delete(receipt) }
    scopes.set(retained.id, { cwd: scope.cwd, sessionPath: scope.sessionPath, sessionId: scope.sessionId })
    // Retention has succeeded. A failed/stale UI projection preserves the saved
    // file, original usage and private retained entry; it never requests retry.
    return track(Promise.resolve().then(async () => {
      try {
        const active = ports.selectedTarget()
        if (!active || !sameScope(active, scope)) return
        const intent = target(active)
        const { guard } = selection(intent)
        const projected = metadata(store.describe(ports.owner, retained.id, guard))
        const payload = { target: intent, metadata: projected }
        nativeDisplayPayload(payload)
        guard()
        await ports.publish('pion:native-generated-image', payload)
      } catch { /* Explicit metadata refresh can recover a retained source. */ }
    }))
  }
  function retire(): void { retired = true; store.retire() }
  function shutdown(): Promise<void> {
    if (!closing) {
      retire()
      closing = (async () => {
        await Promise.allSettled([...pending])
        await store.shutdown()
        scopes.clear()
      })()
    }
    return closing
  }
  return { retain, list, preview, selectReference, retire, shutdown }
}
