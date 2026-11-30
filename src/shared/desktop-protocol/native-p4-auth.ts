import type { ModelProviderAuthType } from '../types'

/** Global public auth projection. Input replies and credentials never appear here. */
export interface NativeP4AuthChallenge {
  requestId: string
  method: 'input' | 'select'
  title: string
  secret: boolean
  placeholder?: string
  options?: string[]
}
/** Private response to an explicit reveal; never part of an auth event or ordinary state. */
export interface NativeP4DeviceCodeReveal {
  operationId: string
  deviceCodeId: string
  userCode: string
}

export function isNativeP4UserCode(value: unknown): value is string {
  // Reject rather than truncate or normalize: the browser expects the exact code.
  return typeof value === 'string' && value.length > 0 && value.length <= 32
    && !/[^0-9A-Za-z-]/.test(value) && /^[0-9A-Za-z]+(?:-[0-9A-Za-z]+)*$/.test(value)
}

export interface NativeP4AuthState {
  /** Host sample order across both events and replies. Absent on legacy or unsupported hosts. */
  revision?: number
  availability: 'available' | 'unsupported'
  scope: 'global'
  operationId: string | null
  provider: string | null
  authType: ModelProviderAuthType | null
  phase: 'idle' | 'waiting' | 'cancelling' | 'completed' | 'failed' | 'cancelled'
  actualPending: boolean
  message: string
  challenge: NativeP4AuthChallenge | null
  /** Opaque ID of the current device-code source; absent on legacy hosts. */
  deviceCodeId?: string
  links: { id: string; label: string }[]
  openUrlAvailability: 'available' | 'unsupported'
  providersAvailability?: 'available' | 'unavailable'
  providers?: { id: string; oauthInteractive: boolean; apiKeyInteractive?: boolean }[]
}
export const NATIVE_P4_AUTH_OPERATIONS = ['authState', 'prepareAuth', 'login', 'logout', 'cancelAuth', 'replyAuth', 'openAuthUrl'] as const
export type NativeP4AuthOperation = typeof NATIVE_P4_AUTH_OPERATIONS[number]
