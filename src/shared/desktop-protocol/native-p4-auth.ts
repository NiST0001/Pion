/** Global public auth projection. Input replies and credentials never appear here. */
export interface NativeP4AuthChallenge {
  requestId: string
  method: 'input' | 'select'
  title: string
  secret: boolean
  placeholder?: string
  options?: string[]
}
export interface NativeP4AuthState {
  availability: 'available' | 'unsupported'
  scope: 'global'
  operationId: string | null
  provider: string | null
  authType: 'oauth' | null
  phase: 'idle' | 'waiting' | 'cancelling' | 'completed' | 'failed' | 'cancelled'
  actualPending: boolean
  message: string
  challenge: NativeP4AuthChallenge | null
  links: { id: string; label: string }[]
  openUrlAvailability: 'available' | 'unsupported'
  providersAvailability?: 'available' | 'unavailable'
  providers?: { id: string; oauthInteractive: boolean }[]
}
export const NATIVE_P4_AUTH_OPERATIONS = ['authState', 'prepareAuth', 'login', 'logout', 'cancelAuth', 'replyAuth', 'openAuthUrl'] as const
export type NativeP4AuthOperation = typeof NATIVE_P4_AUTH_OPERATIONS[number]
