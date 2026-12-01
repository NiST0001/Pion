// SPDX-License-Identifier: MIT
import { lazyStream, type Api, type ClassifierApi, type ClassifierModel, type ImageApi, type ImageContent, type ImageModel, type Model } from '@earendil-works/pi-ai'
import { classifierErrorResult, imageErrorResult } from '@earendil-works/pi-ai/utils/model-operations'
import type { ModelRuntime, SessionEntry, SessionManager } from '@earendil-works/pi-coding-agent'
import { COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_TAINT_ENTRY, isLegacyDesktopTool } from '../../shared/legacy-desktop-history'

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : undefined
}

function isImageBlock(value: unknown): value is ImageContent {
  const block = record(value)
  return block?.type === 'image' && typeof block.mimeType === 'string' && typeof block.data === 'string'
}

type ImageCheck = (image: ImageContent, source: string) => boolean
const USER_ATTACHMENT = 'user'
function recognizedContent(value: unknown, kind: 'text' | 'assistant', imageAllowed?: (image: ImageContent) => boolean): boolean {
  return typeof value === 'string' || (Array.isArray(value) && value.every(part => {
    const block = record(part)
    if (block?.type === 'text') return typeof block.text === 'string'
    if (imageAllowed && isImageBlock(block)) return imageAllowed(block)
    if (kind !== 'assistant') return false
    if (block?.type === 'thinking') return typeof block.thinking === 'string'
    return block?.type === 'toolCall' && typeof block.id === 'string' && typeof block.name === 'string' && !!record(block.arguments)
  }))
}

function recognizedMessage(value: unknown, imageAllowed?: ImageCheck): boolean {
  const message = record(value)
  switch (message?.role) {
    case 'system': {
      const sections = record(message.sections)
      return recognizedContent(message.content, 'text') && (message.sections === undefined
        || (!!sections && Object.values(sections).every(value => value === null || typeof value === 'string')))
    }
    case 'user': return recognizedContent(message.content, 'text', imageAllowed && (image => imageAllowed(image, USER_ATTACHMENT)))
    case 'assistant': return recognizedContent(message.content, 'assistant')
    case 'toolResult': {
      const retained = record(message.details)?.retention === 'sdk-session'
      if (message.toolName === COMPUTER_USE_OBSERVE_TOOL && retained) return false
      return recognizedContent(message.content, 'text', imageAllowed && (image => {
        const { toolName, toolCallId } = message
        return !retained && !isLegacyDesktopTool(toolName) && typeof toolName === 'string' && !!toolName
          && typeof toolCallId === 'string' && !!toolCallId
          && imageAllowed(image, JSON.stringify([toolName, toolCallId]))
      }))
    }
    case 'custom': return recognizedContent(message.content, 'text')
    case 'bashExecution': return typeof message.command === 'string' && typeof message.output === 'string'
    case 'branchSummary': case 'compactionSummary': return typeof message.summary === 'string'
    default: return false
  }
}

/** Inspect the raw SDK tree, including hidden branches, before summarization or
 * projection can discard the evidence. Never follow the header's parent path. */
function scanHistory(manager: Pick<SessionManager, 'getEntries' | 'getHeader'>, rememberImage?: ImageCheck): boolean {
  try {
    const entries = manager.getEntries()
    const fork = !!manager.getHeader()?.parentSession
    // A fork can copy even user-role images without the old taint marker.
    // Without proof of new user input, only recognized text is safe in a fork.
    const ordinaryImage: ImageCheck = (image, source) => !fork && (rememberImage?.(image, source) ?? true)
    let targets: Map<string, SessionEntry | null> | undefined
    for (const entry of entries) {
      switch (entry.type) {
        // v1 and v2 payloads used the same customType. Even malformed markers
        // are evidence; fields on the marker never confer a live permission.
        case 'custom': if (entry.customType === COMPUTER_USE_TAINT_ENTRY) return true; break
        case 'message': if (!recognizedMessage(entry.message, ordinaryImage)) return true; break
        case 'custom_message': if (!recognizedContent(entry.content, 'text')) return true; break
        case 'compaction':
        case 'branch_summary': {
          if (typeof entry.summary !== 'string') return true
          if (entry.type === 'compaction' && entry.systemMessage !== undefined
            && (entry.systemMessage?.role !== 'system' || !recognizedMessage(entry.systemMessage))) return true
          break
        }
        case 'context_edit': {
          if (entry.replacement === null) break
          const content = entry.replacement?.content
          if (recognizedContent(content, 'text')) break
          // The SDK edits content without replacing the target's role. Resolve
          // the unique target across the whole tree, even for superseded edits.
          if (!targets) {
            targets = new Map()
            for (const target of entries) targets.set(target.id, targets.has(target.id) ? null : target)
          }
          const target = targets.get(entry.targetId)
          if (target?.type !== 'message') return true
          if (target.message.role === 'assistant' && recognizedContent(content, 'assistant')) break
          // User-role edits follow the same image policy as direct attachments.
          if (target.message.role !== 'user' || !recognizedContent(content, 'text', image => ordinaryImage(image, USER_ATTACHMENT))) return true
          break
        }
      }
    }
    return false
  } catch { return true }
}

export function hasUnverifiedDesktopHistory(manager: Pick<SessionManager, 'getEntries' | 'getHeader'>): boolean {
  return scanHistory(manager)
}

function recognizedMessages(value: unknown, imageAllowed: ImageCheck): boolean {
  return Array.isArray(value) && value.every(message => recognizedMessage(message, imageAllowed))
}

// Compare exact MIME/data, without copying or decoding the image payload. Chat
// also checks the attachment role or tool name/call ID; a raw context hook
// cannot establish provenance just by supplying these fields.
function imageEvidence() {
  const known = new Map<string, Map<string, Set<string>>>()
  const remember: ImageCheck = ({ mimeType, data }, source) => {
    let byData = known.get(mimeType)
    if (!byData) known.set(mimeType, byData = new Map())
    let sources = byData.get(data)
    if (!sources) byData.set(data, sources = new Set())
    sources.add(source)
    return true
  }
  const allows = ({ mimeType, data }: ImageContent, source?: string) => {
    const sources = known.get(mimeType)?.get(data)
    return !!sources && (source === undefined || sources.has(source))
  }
  return { remember, allows }
}

// Pinned ModelRuntime and Provider methods have different return conventions.
// fetchDeferred is a Promise on ModelRuntime, but a stream on Provider.
const CHAT_STREAMS = new Set<PropertyKey>(['stream', 'streamSimple'])
const COMPLETIONS = new Set<PropertyKey>(['complete', 'completeSimple'])
const AUTH_REQUESTS = new Set<PropertyKey>(['getAuth', 'prepareRequest', 'resolve', 'refresh', 'toAuth', 'refreshToken', 'refreshModels'])
const PROVIDER_GETTERS = new Set<PropertyKey>(['getProvider', 'getRegisteredNativeProvider', 'getRegisteredProviderConfig'])
const NESTED_PROVIDER_OBJECTS = new Set<PropertyKey>(['auth', 'apiKey', 'oauth', 'images', 'classifiers'])
const DENIED = 'Legacy ComputerUse egress denied: screenshot history or unverified image context remains local. No model request was sent.'

/** Wrap the real runtime before SDK stream/summary/cache warmer construction.
 * The decision takes place before SDK auth or provider dispatch, not in an
 * extension callback. Normal calls keep SDK behavior and the native receiver.
 * This is a session boundary, not a sandbox for trusted in-process extensions. */
export function createLegacyDesktopHistoryBoundary(runtime: ModelRuntime, sessionManager: SessionManager) {
  const { models, retire, historyBlocked } = createSessionBoundary(runtime, sessionManager)
  return { models, retire, createChild: (manager: SessionManager) => {
    // Reuse the raw runtime, not the parent facade. The parent contributes a
    // live veto only; image evidence must come from the child's own tree.
    const child = createSessionBoundary(runtime, manager, historyBlocked)
    return { models: child.models, retire: child.retire }
  } }
}

function createSessionBoundary(runtime: ModelRuntime, sessionManager: SessionManager, parentBlocked?: () => boolean) {
  let retired = false
  const providers = new WeakMap<object, object>()
  const maps = new WeakMap<object, object>()
  const historyBlocked = (remember?: ImageCheck) => retired || parentBlocked?.() === true || scanHistory(sessionManager, remember)
  const blocked = (method: PropertyKey, args: unknown[]) => {
    const chat = CHAT_STREAMS.has(method) || COMPLETIONS.has(method)
    if (!chat && method !== 'resolveModel' && method !== 'generateImages' && method !== 'classify') return historyBlocked()
    const { remember, allows } = imageEvidence()
    if (historyBlocked(remember)) return true
    try {
      const input = record(args[1])
      if (chat) return !recognizedMessages(input?.messages, allows)
      if (method === 'resolveModel') return !recognizedMessages(args[1], allows)
      // SDK one-shot operations carry bare image blocks, with no message role.
      // Accept known ordinary bytes, or text/state-only calls as before.
      if (method === 'generateImages') {
        const blocks = input?.input
        return !Array.isArray(blocks) || !recognizedContent(blocks, 'text', allows)
      }
      const images = input?.images
      return images !== undefined && (!Array.isArray(images) || !images.every(image => isImageBlock(image) && allows(image)))
    } catch { return true }
  }
  const deniedStream = (model: unknown) => lazyStream(model as Model<Api>, async () => { throw new Error(DENIED) })

  function wrap<T extends object>(source: T, kind: 'runtime' | 'provider' | 'map'): T {
    const get = (key: PropertyKey): unknown => {
      const value = Reflect.get(source, key, source)
      if (kind === 'map') return protectProvider(value)
      if (kind === 'provider' && NESTED_PROVIDER_OBJECTS.has(key)) {
        return protectProvider(value, key === 'images' || key === 'classifiers' ? 'map' : 'provider')
      }
      if (typeof value !== 'function') return value
      const call = (...args: unknown[]) => Reflect.apply(value, source, args)
      if (kind === 'runtime' && key === 'getProviders') return (...args: unknown[]) => (call(...args) as readonly unknown[]).map(provider => protectProvider(provider))
      if (kind === 'runtime' && PROVIDER_GETTERS.has(key)) return (...args: unknown[]) => protectProvider(call(...args))
      if (CHAT_STREAMS.has(key) || key === 'streamDeferred' || (kind === 'provider' && key === 'fetchDeferred')) {
        return (...args: unknown[]) => blocked(key, args) ? deniedStream(args[0]) : call(...args)
      }
      if (COMPLETIONS.has(key) || key === 'fetchDeferred') {
        return (...args: unknown[]) => blocked(key, args) ? deniedStream(args[0]).result() : call(...args)
      }
      if (key === 'getCompatibilityRequestConfig' || key === 'getApiKey') return (...args: unknown[]) => {
        if (blocked(key, args)) throw new Error(DENIED)
        return call(...args)
      }
      if (key === 'generateImages' || key === 'classify') return (...args: unknown[]) => {
        if (!blocked(key, args)) return call(...args)
        const error = new Error(DENIED)
        return Promise.resolve(key === 'generateImages'
          ? imageErrorResult(args[0] as ImageModel<ImageApi>, error)
          : classifierErrorResult(args[0] as ClassifierModel<ClassifierApi>, error))
      }
      // SDK prompt preflight's checkAuth can fall back to provider resolve().
      // Keep the configured-auth indicator without probing a blocked session.
      if (kind === 'runtime' && key === 'checkAuth') return (...args: unknown[]) => {
        if (!blocked(key, args)) return call(...args)
        const provider = args[0] as string
        return Promise.resolve(runtime.hasConfiguredAuth(provider) ? { type: runtime.isUsingOAuth(provider) ? 'oauth' : 'api_key' } : undefined)
      }
      // SDK refresh defaults to allowing catalog network I/O. Keep local
      // catalog reloads and explicitly initiated login/logout independent.
      if (kind === 'runtime' && key === 'refresh') return (...args: unknown[]) => blocked(key, args)
        ? call({ ...record(args[0]), allowNetwork: false }) : call(...args)
      if (AUTH_REQUESTS.has(key) || key === 'resolveModel' || key === 'cancelDeferred') {
        return (...args: unknown[]) => blocked(key, args) ? Promise.reject(new Error(DENIED)) : call(...args)
      }
      return call
    }
    if (kind === 'runtime') return new Proxy(source, { get: (_target, key) => get(key) })
    // Config and API map entries can be frozen. Use a separate read facade so
    // wrapping a non-writable property still honors Proxy invariants. Expose
    // entries lazily, with getters and methods using the original receiver.
    return new Proxy(Object.create(Reflect.getPrototypeOf(source)) as T, {
      get: (_target, key) => get(key),
      has: (_target, key) => Reflect.has(source, key),
      ownKeys: () => Reflect.ownKeys(source),
      getOwnPropertyDescriptor(_target, key) {
        const descriptor = Reflect.getOwnPropertyDescriptor(source, key)
        if (!descriptor) return undefined
        return 'value' in descriptor
          ? { configurable: true, enumerable: descriptor.enumerable, value: get(key) }
          : { configurable: true, enumerable: descriptor.enumerable, get: () => get(key) }
      },
      set: () => false,
      defineProperty: () => false,
      preventExtensions: () => false
    })
  }

  function protectProvider(value: unknown, kind: 'provider' | 'map' = 'provider'): unknown {
    if (!value || typeof value !== 'object') return value
    const cache = kind === 'map' ? maps : providers
    let facade = cache.get(value)
    if (!facade) { facade = wrap(value, kind); cache.set(value, facade) }
    return facade
  }

  return { models: wrap(runtime, 'runtime'), retire: () => { retired = true }, historyBlocked }
}
