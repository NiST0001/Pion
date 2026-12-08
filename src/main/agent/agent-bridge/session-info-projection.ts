import type { RpcClient, SessionManager } from '@earendil-works/pi-coding-agent'
import { getSupportedThinkingLevels } from '@earendil-works/pi-ai'
import { nativeModelDisplayName, nativeModelText, type NativeP4ModelIdentity } from '../../../shared/desktop-protocol/native-p4-models'
import type { AgentMode, SessionInfo } from '../../../shared/types'

type SessionState = Awaited<ReturnType<RpcClient['getState']>>
type AvailableModels = Awaited<ReturnType<RpcClient['getAvailableModels']>>

// The narrow SDK catalogue declaration omits API/name. The actual sample can
// supply them; missing transport evidence still fails closed.
export function projectNativeModelIdentity(model: { provider: string; id: string }): NativeP4ModelIdentity {
  return { provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id),
    transport: nativeModelText('api' in model ? model.api : undefined, 64) }
}

export function projectNativeModelCatalogue(catalogue: AvailableModels) {
  return catalogue.map(model => {
    const name = nativeModelDisplayName('name' in model ? model.name : undefined)
    return { ...projectNativeModelIdentity(model), ...(name === undefined ? {} : { name }), reasoning: model.reasoning === true }
  })
}

export function projectNativeSessionControls(mode: AgentMode | undefined, active: boolean, state: SessionState) {
  // Derive from this get_state sample with the SDK's pure resolver. No extra
  // catalogue, credentials, RPC, or provider request is needed.
  const model = state.model
  try {
    const selected = model ? projectNativeModelIdentity(model) : null
    const levels = selected && model && typeof model.reasoning === 'boolean'
      ? getSupportedThinkingLevels(model) : []
    const thinking = state.thinkingLevel && levels.includes(state.thinkingLevel) ? state.thinkingLevel : null
    return { mode: mode === 'build' || mode === 'plan' ? mode : null, active, selected, levels, thinking }
  } catch {
    return { mode: mode === 'build' || mode === 'plan' ? mode : null, active, selected: null, levels: [], thinking: null }
  }
}

export function projectPersistedSessionInfo(manager: SessionManager, context: ReturnType<SessionManager['buildSessionContext']>,
  preference: { provider: string; modelId: string } | null | undefined): SessionInfo {
  const model = context.messages.length === 0
    ? preference ?? context.model
    : context.model ?? preference
  return {
    provider: model?.provider,
    model: model?.modelId,
    modelId: model?.modelId,
    thinkingLevel: context.thinkingLevel,
    isStreaming: false,
    isCompacting: false,
    sessionFile: manager.getSessionFile(),
    sessionId: manager.getSessionId(),
    sessionName: manager.getSessionName(),
    messageCount: context.messages.length,
    pendingMessageCount: 0
  }
}

export function projectRuntimeSessionInfo(state: SessionState, busy: boolean, compacting: boolean, lifecycleChanged: boolean): SessionInfo {
  const model = state.model
  return {
    provider: model?.provider,
    model: model?.name ?? model?.id,
    modelId: model?.id,
    thinkingLevel: state.thinkingLevel,
    isStreaming: lifecycleChanged ? busy : state.isStreaming || busy,
    isCompacting: lifecycleChanged ? compacting : state.isCompacting || compacting,
    sessionFile: state.sessionFile,
    sessionId: state.sessionId,
    sessionName: state.sessionName,
    autoCompactionEnabled: state.autoCompactionEnabled,
    steeringMode: state.steeringMode,
    followUpMode: state.followUpMode,
    messageCount: state.messageCount,
    pendingMessageCount: state.pendingMessageCount
  }
}
