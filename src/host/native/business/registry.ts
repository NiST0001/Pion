import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import {
  NATIVE_BUSINESS_DOMAINS, parseNativeBusinessRequest,
  type NativeBusinessRequest, type NativeBusinessResponse
} from '../../../shared/desktop-protocol/native-business'
import type { NativeBusinessContext, NativeBusinessDomain, NativeBusinessDomainName } from './types'
import { isDesktopInspection } from '../../../shared/slash-commands'
import { NATIVE_P4_COMMAND_NAVIGATION, parseNativeP4Slash } from '../../../shared/desktop-protocol/native-p4-commands'

const readOperations: Partial<Record<NativeBusinessDomainName, readonly string[]>> = {
  bots: ['list', 'banks', 'read', 'local', 'plugins', 'projects', 'status', 'memory', 'detail'],
  creation: ['settings', 'home', 'people', 'preview', 'generate.preview', 'hover', 'providers', 'proxies.list', 'playback', 'playback.live', 'compare', 'mix.analyze', 'frames.analyze', 'providers.models'],
  models: ['snapshot', 'pageSnapshot', 'authState'],
  capabilities: ['snapshot', 'policy.get', 'question.get', 'mode.get', 'trust.get'],
  tasks: ['snapshot', 'history.read', 'run.detail', 'subagent.list', 'subagent.detail', 'subagent.sidebar'],
  git: ['status', 'diff', 'history', 'worktrees', 'readConflict', 'changes'],
  workflows: ['verification.discover', 'verification.list', 'verification.detail', 'verification.policy.get'],
  sessions: ['snapshot', 'forkPoints', 'revert.status'],
  usage: ['overview', 'settings'],
  preferences: ['read', 'session.read', 'about', 'about.page', 'diagnostics.read'],
  notifications: ['settings'],
  plugins: ['snapshot', 'catalog', 'installed', 'operation'],
  terminal: ['snapshot', 'read'],
  commands: ['list', 'prepare']
}
function commandRead(operation: string, args: unknown): string | undefined {
  if (operation !== 'execute' || !args || typeof args !== 'object' || !('rawSlash' in args) || typeof args.rawSlash !== 'string') return
  const command = parseNativeP4Slash(args.rawSlash)
  if (command && (['status', 'session', 'help', 'credits', 'changelog'].includes(command.name)
    || isDesktopInspection(command.name, command.argument) || command.name === 'name' && !command.argument || NATIVE_P4_COMMAND_NAVIGATION[command.name])) return command.name
}
const readName = (domain: NativeBusinessDomainName, operation: string, args?: unknown) =>
  readOperations[domain]?.includes(operation) ? operation : domain === 'commands' ? commandRead(operation, args) : undefined

export interface NativeBusinessDependencies {
  /** Already composed adapters only: this service creates no SDK, store or service. */
  domains: readonly NativeBusinessDomain[]
  ownerId: number
  assertCurrent(): void
  /** Synchronous exact-selection check. An optional captured guard retains the
   * original selection incarnation; void supports an already capturing closure. */
  assertTarget(target: NativeConversationTarget, domain?: NativeBusinessDomainName): void | (() => void)
}

/** A completed operation stays completed even when its result loses publication
 * authority. Callers must retain this distinction and never automatically retry. */
export class NativeBusinessPublicationRetiredError extends Error {
  readonly code = 'business-publication-retired'
  readonly operationCompleted = true
  constructor() { super('Native business result publication retired') }
}

/** Validate and snapshot the private operation catalogue without invoking adapters. */
export function registerNativeBusinessDomains(domains: readonly NativeBusinessDomain[]): ReadonlyMap<NativeBusinessDomainName, {
  adapter: NativeBusinessDomain; operations: ReadonlySet<string>
}> {
  const registry = new Map<NativeBusinessDomainName, { adapter: NativeBusinessDomain; operations: ReadonlySet<string> }>()
  for (const adapter of domains) {
    if (!NATIVE_BUSINESS_DOMAINS.includes(adapter.domain) || registry.has(adapter.domain)
      || !Array.isArray(adapter.operations) || adapter.operations.length === 0
      || adapter.operations.some(op => typeof op !== 'string' || !op)
      || new Set(adapter.operations).size !== adapter.operations.length
      || typeof adapter.execute !== 'function') {
      throw new Error('Invalid native business domain registration')
    }
    registry.set(adapter.domain, { adapter, operations: new Set(adapter.operations) })
  }
  return registry
}

/** Host-derived lanes only; RPC arguments never select or manufacture a slot. */
export function nativeBusinessLane(domain: NativeBusinessDomainName, operation: string, target: NativeConversationTarget | null, args?: unknown): string {
  if (domain === 'sessions' && (operation === 'sidebar.patch' || operation === 'patch')) return 'sessions:organization'
  if (domain === 'workflows' && operation === 'verification.cancel') return 'workflows:cancel'
  if (domain === 'models' && target === null) {
    if (operation === 'authState') return 'models:auth-read'
    if (['prepareAuth', 'login', 'logout'].includes(operation)) return 'models:auth-mutation'
    if (operation === 'openAuthUrl') return 'models:auth-opener'
    if (operation === 'cancelAuth') return 'models:auth-cancel'
    if (operation === 'replyAuth') return 'models:auth-reply'
  }
  if (domain === 'plugins') {
    if (operation === 'catalog') return 'plugins:catalog'
    if (operation === 'installed') return 'plugins:installed'
    if (operation === 'snapshot' || operation === 'operation') return 'plugins:status'
    if (operation === 'open') return 'plugins:open'
    return 'plugins:mutation'
  }
  const read = readName(domain, operation, args)
  if (read) return `${domain}:read:${read}:${JSON.stringify(target)}`
  if (domain === 'preferences') {
    if (operation === 'theme.set') return 'preferences:theme'
    if (operation === 'display.set') return 'preferences:display'
    if (operation === 'tools.set' || operation === 'tools.check') return 'preferences:tools'
    if (operation === 'migration.set') return 'preferences:migration'
    if (operation === 'session.set') return 'preferences:session'
  }
  if (domain === 'capabilities') {
    if (['policy.set', 'policy.reset', 'trust.set'].includes(operation)) return 'capabilities:policy'
    if (operation === 'question.set') return 'capabilities:question'
  }
  if (domain === 'models') {
    if (operation === 'setProviderVisible') return 'models:visibility'
    if (['setSubagentDefaults', 'setSubagentSettings'].includes(operation)) return 'models:subagents'
  }
  return domain
}

/** One actual Promise per host-derived lane, no queue, timeout release, discovery or retry.
 * Adapters guard their own internal awaits and final mutation boundary through
 * context.assertCurrent; this layer guards admission and final publication. */
export function createNativeBusinessService(deps: NativeBusinessDependencies) {
  if (!Number.isSafeInteger(deps.ownerId) || deps.ownerId <= 0) throw new Error('Invalid native business owner')
  const registry = registerNativeBusinessDomains(deps.domains)
  const pending = new Map<string, Promise<NativeBusinessResponse>>()
  const highWater = new Map<string, number>()
  const retirementErrors: unknown[] = []
  let retired = false
  let closing: Promise<void> | undefined
  const owner = () => {
    if (retired) throw new Error('Native business owner retired')
    deps.assertCurrent()
  }
  function retire(): void {
    if (retired) return
    retired = true
    for (const { adapter } of registry.values()) {
      try { adapter.retire?.() } catch (error) { retirementErrors.push(error) }
    }
  }
  return {
    request(raw: unknown): Promise<NativeBusinessResponse> {
      return this.requestParsed(parseNativeBusinessRequest(raw))
    },
    requestParsed(p: NativeBusinessRequest): Promise<NativeBusinessResponse> {
      owner()
      const entry = registry.get(p.domain)
      if (!entry || !entry.operations.has(p.operation)) throw new Error('Unsupported native business operation')
      // Terminal IDs are accepted only after the adapter resolves an actual owned record.
      const capturedLane = entry.adapter.captureLane?.(p.operation, p.args)
      if (capturedLane !== undefined && (typeof capturedLane !== 'string'
        || !capturedLane.startsWith(`${p.domain}:`))) throw new Error('Invalid captured business lane')
      const lane = capturedLane ?? nativeBusinessLane(p.domain, p.operation, p.target, p.args)
      if (pending.has(lane)) throw new Error('Native business operation pending')
      if (p.intentRevision <= (highWater.get(lane) ?? 0)) throw new Error('Stale native business intent')
      const captured = p.target ? deps.assertTarget(p.target, p.domain) : undefined
      let stale = false
      const assertCurrent = () => {
        if (stale) throw new Error('Native business intent retired')
        try {
          owner()
          if (highWater.get(lane) !== p.intentRevision) throw new Error('Stale native business intent')
          if (p.target) {
            if (captured) captured()
            else deps.assertTarget(p.target, p.domain)
          }
        } catch (error) { stale = true; throw error }
      }
      // Reserve before calling domain code, including parse, to fence reentry.
      highWater.set(lane, p.intentRevision)
      const context: NativeBusinessContext = Object.freeze({ target: p.target,
        ownerId: deps.ownerId, intentRevision: p.intentRevision, assertCurrent })
      const actual = Promise.resolve().then(async () => {
        assertCurrent()
        let payload: unknown
        try { payload = await entry.adapter.execute(p.operation, p.args, context) } catch (error) {
          // Recheck rejected awaits too, retaining the actual operation error.
          try { assertCurrent() } catch { /* publication is retired; mutation outcome remains unknown */ }
          throw error
        }
        try { assertCurrent() } catch {
          if (readName(p.domain, p.operation, p.args)) throw new NativeBusinessPublicationRetiredError()
          // The write completed. Keep its original owner/target/intent envelope;
          // transport and UI retire publication without reporting a failed write.
        }
        return { domain: p.domain, operation: p.operation, target: p.target,
          intentRevision: p.intentRevision, payload }
      })
      const held = actual.finally(() => { pending.delete(lane) })
      pending.set(lane, held)
      return held
    },
    retire,
    shutdown(): Promise<void> {
      if (closing) return closing
      retire()
      closing = (async () => {
        // Rejected requests are drained too; they are not lifecycle failures.
        await Promise.allSettled([...pending.values()])
        const results = await Promise.allSettled([...registry.values()].map(({ adapter }) =>
          Promise.resolve().then(() => adapter.shutdown?.())))
        const errors = [...retirementErrors, ...results.flatMap(result => result.status === 'rejected' ? [result.reason] : [])]
        if (errors.length) throw new AggregateError(errors, 'Native business shutdown incomplete')
      })()
      return closing
    },
    get operationPending(): boolean { return pending.size > 0 }
  }
}
