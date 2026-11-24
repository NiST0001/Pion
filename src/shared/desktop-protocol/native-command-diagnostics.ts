import type { NativeConversationErrorCode } from './native-conversation'

export const NATIVE_DIAGNOSTICS_OPERATION = 'diagnostics'
export const NATIVE_DIAGNOSTICS_LIMIT = 6

/** The only stderr fragments eligible for display; their variable suffixes stay private. */
export const NATIVE_STDERR_FRAGMENTS = {
  startup: '[pion runtime] Startup failed:',
  cleanup: '[pion runtime] Runtime cleanup failed.',
  missingModule: 'Error [ERR_MODULE_NOT_FOUND]:',
  network: 'Error: connect ECONNREFUSED',
  address: 'Error: getaddrinfo ENOTFOUND',
} as const
export type NativeStderrCategory = keyof typeof NATIVE_STDERR_FRAGMENTS
export type NativeRuntimeDiagnostics = {
  status: 'no-runtime' | 'unverified' | 'starting' | 'running' | 'failed' | 'stopping'
  stderr: { status: 'unavailable' | 'empty' | 'filtered' | 'available'; truncated: boolean; entries: NativeStderrCategory[] }
}
export type NativeConversationDiagnostic = {
  operation: 'send' | 'resume'
  outcome: 'not-sent' | 'unknown'
  category: NativeConversationErrorCode
  at: string
}
export type NativeCommandDiagnostics = {
  runtime: NativeRuntimeDiagnostics
  activity: 'preparing-send' | 'preparing-resume' | 'dispatching' | 'idle'
  recent: NativeConversationDiagnostic[]
}
