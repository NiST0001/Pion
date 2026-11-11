import { createHash } from 'node:crypto'
import type { AgentTool } from '@earendil-works/pi-agent-core'
import type { PermissionRuntimeChannel } from '../../shared/desktop-protocol/policy-runtime'
import type { ToolPermissionCategory } from '../../shared/types'
import { permissionExecutionCategories } from '../tool-permissions'
import { takePermissionIntent } from '../../host/policy-client'

/** The caller supplies the same classification used by the permission gate. */
export interface PermissionExecutionOptions {
  cwd: string
  categories(toolName: string, args: unknown): ToolPermissionCategory[]
  /** Capture source metadata when this specific SDK descriptor is wrapped. */
  prepareCategories?(toolName: string): (args: unknown) => ToolPermissionCategory[]
}

/** Wrap actual execute, after the SDK has validated arguments and run its hooks. */
export function createPermissionToolWrapper(channel: PermissionRuntimeChannel, options: PermissionExecutionOptions) {
  const wrapped = new WeakMap<object, AgentTool>()
  const executions = new WeakMap<Function, string>()
  function wrapTool<T extends AgentTool>(tool: T): T {
    const originalExecute = Reflect.get(tool, 'execute', tool)
    if (typeof originalExecute !== 'function') throw new Error('SDK tool execute unavailable')
    const previousName = executions.get(originalExecute)
    if (previousName !== undefined) {
      if (previousName !== tool.name) throw new Error('SDK wrapped tool identity changed')
      return tool
    }
    const previous = wrapped.get(tool)
    if (previous) return previous as T
    const toolName = tool.name
    const classify = options.prepareCategories?.(toolName) ?? ((args: unknown) => options.categories(toolName, args))
    const execute = async (...args: Parameters<AgentTool['execute']>) => {
      const [toolCallId, input] = args
      if (tool.name !== toolName) throw new Error('SDK tool identity changed')
      const inputHash = () => createHash('sha256').update(JSON.stringify(input) ?? 'undefined').digest('hex')
      const authorizedInput = inputHash()
      const categories = classify(input)
      const permission = takePermissionIntent(toolCallId, toolName, input, options.cwd)
      const lease = await channel.beginExecution({ toolCallId, toolName, cwd: options.cwd, categories, ...(permission ? { permission } : {}) })
      try {
        // Admission may have waited while the SDK's original signal was cancelled,
        // the descriptor was replaced, or the validated input/source changed.
        if (args[2]?.aborted) throw new Error('Tool execution aborted before admission')
        if (inputHash() !== authorizedInput || tool.name !== toolName || Reflect.get(tool, 'execute', tool) !== originalExecute
          || JSON.stringify(classify(input)) !== JSON.stringify(categories)) throw new Error('SDK tool execution identity changed')
        return await Reflect.apply(originalExecute, tool, args)
      } finally {
        await channel.endExecution(lease.leaseId)
      }
    }
    const descriptors = Object.getOwnPropertyDescriptors(tool)
    // Getter-backed descriptors retain their original receiver, including frozen tools.
    for (const key of Reflect.ownKeys(descriptors)) {
      if (key === 'execute') continue
      const descriptor = Reflect.get(descriptors, key) as PropertyDescriptor
      if (descriptor.get) descriptor.get = descriptor.get.bind(tool)
      if (descriptor.set) descriptor.set = descriptor.set.bind(tool)
    }
    descriptors.execute = { value: execute, writable: true, configurable: true, enumerable: Object.prototype.propertyIsEnumerable.call(tool, 'execute') }
    const result = Object.create(Object.getPrototypeOf(tool), descriptors) as T
    // Shadow inherited accessors too: private-field getters require the original
    // branded receiver even when the tool itself is frozen.
    const seen = new Set(Reflect.ownKeys(result))
    for (let proto = Object.getPrototypeOf(tool); proto && proto !== Object.prototype; proto = Object.getPrototypeOf(proto)) {
      for (const key of Reflect.ownKeys(proto)) {
        if (seen.has(key)) continue
        seen.add(key)
        const descriptor = Object.getOwnPropertyDescriptor(proto, key)!
        if (descriptor.get || descriptor.set) Object.defineProperty(result, key, {
          ...descriptor, get: descriptor.get?.bind(tool), set: descriptor.set?.bind(tool)
        })
      }
    }
    executions.set(execute, tool.name)
    wrapped.set(tool, result)
    return result
  }
  return wrapTool
}

interface BoundarySession {
  agent: { state: { tools: AgentTool[] } }
  getAllTools(): Array<{ name: string; sourceInfo?: { source?: string } }>
}

const installed = new WeakSet<object>()

/**
 * SDK 1.4 has a state.tools accessor rather than Agent.setTools. Its nested
 * executeTool path resolves against the separate private callable registry.
 * Install before any prompt; fail closed if that known layout is unavailable.
 */
export function installPermissionExecutionBoundary(session: BoundarySession, channel: PermissionRuntimeChannel, options: { cwd: string }) {
  if (installed.has(session)) throw new Error('Permission execution boundary already installed')
  const wrapTool = createPermissionToolWrapper(channel, {
    cwd: options.cwd,
    categories: (name, args) => permissionExecutionCategories(name, args, options.cwd),
    prepareCategories: (name) => {
      const source = session.getAllTools().find((tool) => tool.name === name)?.sourceInfo?.source
      const info = source ? { sourceInfo: { source } } : undefined
      return (args) => {
        if (session.getAllTools().find((tool) => tool.name === name)?.sourceInfo?.source !== source) throw new Error('SDK tool source changed')
        return permissionExecutionCategories(name, args, options.cwd, info)
      }
    }
  })
  const state = session.agent.state
  const descriptor = Object.getOwnPropertyDescriptor(state, 'tools')
  const internal = session as BoundarySession & { _getCallableTools?: (...args: unknown[]) => AgentTool[] }
  const callable = internal._getCallableTools
  if (!descriptor?.configurable || !descriptor.get || !descriptor.set || typeof callable !== 'function') {
    throw new Error('Unsupported SDK tool execution layout')
  }
  const originalGet = descriptor.get
  const originalSet = descriptor.set
  // Agent.createContextSnapshot reads _state.tools.slice(), so install the
  // wrapped objects into the SDK's actual closure array. A Proxy over a frozen
  // input array also violates the non-configurable indexed-property invariant.
  const getTools = () => {
    let tools = originalGet.call(state) as AgentTool[]
    if (!Array.isArray(tools)) throw new Error('Unsupported SDK tools array')
    const safe = tools.map(wrapTool)
    if (safe.some((tool, index) => tool !== tools[index])) {
      originalSet.call(state, safe)
      tools = originalGet.call(state) as AgentTool[]
      if (!Array.isArray(tools) || tools.length !== safe.length || safe.some((tool, index) => tools[index] !== tool)) {
        throw new Error('Unsupported SDK tools setter')
      }
    }
    return tools
  }
  // The SDK also accepts replacement contexts from these public hooks.
  const agent = session.agent as BoundarySession['agent'] & Record<string, unknown>
  const hookNames = ['prepareRequest', 'prepareNextTurn', 'prepareNextTurnWithContext'] as const
  const oldHooks = hookNames.map((name) => Object.getOwnPropertyDescriptor(agent, name))
  if (oldHooks.some((hook) => hook && (!hook.configurable || !('value' in hook)))) throw new Error('Unsupported SDK hook layout')
  const restoreHooks = () => hookNames.forEach((name, index) => {
    const old = oldHooks[index]
    if (old) Object.defineProperty(agent, name, old)
    else delete agent[name]
  })
  // The callable registry is rebuilt by switchSession, so intercept its resolver,
  // rather than replacing a snapshot of registry entries.
  internal._getCallableTools = function (...args: unknown[]) {
    return Reflect.apply(callable, this, args).map(wrapTool)
  }
  try {
    hookNames.forEach((name) => {
      let hook = agent[name]
      const wrapHook = (value: unknown) => {
        if (value === undefined) return undefined
        if (typeof value !== 'function') throw new Error('Unsupported SDK hook')
        return async function (this: unknown, ...args: unknown[]) {
          const result = await Reflect.apply(value, this, args)
          if (!result?.context) return result
          return { ...result, context: { ...result.context, tools: result.context.tools.map(wrapTool) } }
        }
      }
      let wrappedHook = wrapHook(hook)
      Object.defineProperty(agent, name, {
        configurable: true, enumerable: true,
        get: () => wrappedHook,
        set: (next: unknown) => { hook = next; wrappedHook = wrapHook(hook) }
      })
    })
    Object.defineProperty(state, 'tools', { ...descriptor, get: getTools, set(next: AgentTool[]) {
      if (!Array.isArray(next)) throw new Error('Unsupported SDK tools array')
      originalSet.call(state, next.map(wrapTool))
    } })
    // Validate the initial registry now, before a prompt can run.
    getTools().forEach(wrapTool)
    internal._getCallableTools()
  } catch (error) {
    Object.defineProperty(state, 'tools', descriptor)
    restoreHooks()
    internal._getCallableTools = callable
    throw error
  }
  installed.add(session)
  return { wrapTool }
}
