import type { AgentBridge } from '../../main/agent/agent-bridge'
import type { BotCollection } from '../../main/bots/collection'
import type { GitService } from '../../main/git-service'
import type { ProjectStore } from '../../main/projects'
import type { QuestionSettingsStore } from '../../main/question-settings'
import type { VerificationService } from '../../main/verification'
import type { CapabilitySettingsUpdate } from '../../shared/capability-settings'
import type { ParsedAgentRequest } from '../../shared/desktop-protocol/agent'
import type { NativeConversationTarget } from '../../shared/desktop-protocol/native-conversation'
import type { ExtensionUiResponse, ImageContent, ToolPermissionResolution, ToolPermissionRules } from '../../shared/types'
import type { NativeConversationDependencies } from '../native/conversation/conversation'

interface OperationPorts {
  bridge: AgentBridge
  bots?: BotCollection
  projects: ProjectStore
  questionSettings: QuestionSettingsStore
  git: GitService
  verification: VerificationService
  assertCurrent(): void
}

type Project = { cwd: string }

/** Both the direct G1 route and the conversation adapter use the same session lane. */
export function createAgentOperations({ bridge, bots, projects, questionSettings, git, verification, assertCurrent }: OperationPorts) {
  const invokeOwned = <T>(operation: () => T | Promise<T>): T | Promise<T> => {
    assertCurrent()
    const value = operation()
    return value instanceof Promise ? value.then(result => { assertCurrent(); return result }) : value
  }
  const invokeSessionOperation = <T>(operation: () => T | Promise<T>) =>
    invokeOwned(() => bridge.withSessionOperation(() => { assertCurrent(); return operation() }))
  const start = (cwd: string) => invokeSessionOperation(async () => {
    const result = await bridge.start(cwd)
    assertCurrent()
    if (!bots?.sessionDirectory(cwd)) await projects.touchCanonical(cwd)
    assertCurrent()
    return result
  })
  const switchSession = (path: string) => invokeSessionOperation(() => bridge.switchSession(path))
  const newSession = () => invokeSessionOperation(() => bridge.newSession())
  const setMode = (mode: 'build' | 'plan') => invokeSessionOperation(() => bridge.setMode(mode))
  const setYolo = (enabled: boolean) => invokeSessionOperation(() => bridge.setYoloMode(enabled))
  const getProjectTrust = (cwd: string) => invokeOwned(() => bridge.getProjectTrust(cwd))

  const invokeConversation: NativeConversationDependencies['invoke'] = async (method, params, onAccepted, onInvoked) => {
    assertCurrent()
    const p = params as Record<string, unknown>
    // Preserve the actual RPC acceptance receipt inside the conversation ledger.
    // Service/pipe publication remains owner-fenced after this operation resolves.
    if (method === 'agent.send' || method === 'agent.queue' || method === 'agent.abort') {
      return bridge.withSessionOperation(() => {
        assertCurrent()
        const target = p.target as NativeConversationTarget
        if (method === 'agent.abort') return bridge.abortNativeConversation(target, p.expectedBackendId as string | undefined)
        const message = p.message as string
        const images = p.images as ImageContent[] | undefined
        if (typeof p.expectedBackendId === 'string') return bridge.dispatchNativePrepared(
          target, p.expectedBackendId, method === 'agent.send' ? 'send' : 'queue', message, images, onAccepted, onInvoked)
        return method === 'agent.send' ? bridge.send(message, images, undefined, onAccepted, onInvoked)
          : bridge.queue(message, images, undefined, onAccepted, onInvoked)
      })
    }
    let operation: unknown
    switch (method) {
      case 'session.state': operation = bridge.getNativeConversationState(p.target as NativeConversationTarget); break
      case 'agent.start': operation = start(p.cwd as string); break
      case 'session.switch': operation = switchSession(p.sessionPath as string); break
      case 'session.new': operation = newSession(); break
      case 'agent.mode.set': operation = setMode(p.mode as 'build' | 'plan'); break
      // The conversation fallback may turn YOLO off, but never enables it.
      case 'agent.yolo.set': operation = setYolo(false); break
      case 'project.trust.get': operation = getProjectTrust(p.cwd as string); break
      default: throw new Error('Native conversation operation unavailable')
    }
    const value = await operation
    assertCurrent()
    return value
  }

  // Legacy parameters are validated by agentParameters at the request boundary.
  function invokeAgent(request: ParsedAgentRequest): unknown {
    const { params } = request
    switch (request.method) {
      case 'agent.start': return start((params as Project).cwd)
      case 'agent.stop': return invokeSessionOperation(() => bridge.stop())
      case 'agent.send': return invokeSessionOperation(() => bridge.send((params as { message: string }).message, undefined))
      case 'agent.queue': return invokeSessionOperation(() => bridge.queue((params as { message: string }).message, undefined))
      case 'agent.mode.set': return setMode((params as { mode: 'build' | 'plan' }).mode)
      case 'agent.yolo.set': return setYolo((params as { enabled: boolean }).enabled === true)
      case 'agent.abort': return invokeSessionOperation(() => bridge.abort())
      case 'session.state': return invokeOwned(() => bridge.getSessionInfo())
      case 'session.list': return invokeOwned(() => bridge.listSessions((params as Project | null)?.cwd))
      case 'session.switch': return switchSession((params as { sessionPath: string }).sessionPath)
      case 'session.new': return newSession()
      case 'session.entries': return invokeOwned(() => bridge.getEntries())
      case 'project.trust.get': return getProjectTrust((params as Project).cwd)
      case 'project.trust.set': {
        const { cwd, trusted } = params as Project & { trusted: boolean | null }
        return invokeSessionOperation(() => bridge.setProjectTrust(cwd, trusted))
      }
      case 'permission.pending': return invokeOwned(() => bridge.getPendingToolPermissionRequests())
      // Pending interactions can complete while capabilities are being replaced.
      case 'permission.resolve': {
        const { requestId, resolution } = params as { requestId: string; resolution: ToolPermissionResolution }
        return invokeSessionOperation(() => bridge.resolveToolPermission(requestId, resolution))
      }
      case 'permission.policy.get': return invokeOwned(() => bridge.getToolPermissionPolicy((params as Project).cwd))
      case 'permission.policy.set': {
        const { cwd, updates } = params as Project & { updates: Partial<ToolPermissionRules> | null }
        return invokeOwned(() => bridge.setToolPermissionPolicy(cwd, updates, assertCurrent))
      }
      case 'question.resolve': {
        const { requestId, response } = params as { requestId: string; response: ExtensionUiResponse }
        if (bridge.getPendingExtensionUiRequests().some(item => item.id === requestId && item.source === 'provider-auth')) {
          throw new Error('Global auth response requires its original source receipt')
        }
        return invokeSessionOperation(() => bridge.resolveExtensionUiRequest(requestId, response))
      }
      case 'question.settings.get':
      case 'question.settings.set':
        assertCurrent()
        return request.method === 'question.settings.get' ? questionSettings.get() : questionSettings.set(params, assertCurrent)
      case 'capability.get': return invokeOwned(() => bridge.getCapabilitySettings((params as Project | null)?.cwd, assertCurrent))
      case 'capability.update': return invokeOwned(() => bridge.updateCapabilitySettings(params as CapabilitySettingsUpdate, assertCurrent))
      case 'git.status': return invokeOwned(() => git.getStatus(request.params.cwd))
      case 'verification.discover': return invokeOwned(() => Promise.resolve(verification.discover(request.params.cwd, request.params.force)))
      case 'verification.list': return invokeOwned(() => Promise.resolve(verification.listRuns(request.params?.cwd, request.params?.sessionPath)))
      case 'verification.start': return invokeSessionOperation(() => verification.start(request.params.cwd, request.params.options))
      case 'verification.cancel': return invokeOwned(() => Promise.resolve(verification.cancel(request.params.runId)))
      default: throw new Error('Unknown agent method')
    }
  }
  return { invokeSessionOperation, invokeConversation, invokeAgent }
}
