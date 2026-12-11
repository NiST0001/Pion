import { NATIVE_STDERR_FRAGMENTS, type NativeRuntimeDiagnostics, type NativeStderrCategory } from '../../shared/desktop-protocol/native-command-diagnostics'

type Stderr = NativeRuntimeDiagnostics['stderr']
const fragments = Object.entries(NATIVE_STDERR_FRAGMENTS) as [NativeStderrCategory, string][]
export const unavailableStderr = (): Stderr => ({ status: 'unavailable', truncated: false, entries: [] })

export function projectRuntimeStderr(read: () => string): Stderr {
  let raw: string
  try { raw = read() } catch { return unavailableStderr() }
  if (typeof raw !== 'string') return unavailableStderr()
  if (!raw.length) return { status: 'empty', truncated: false, entries: [] }
  const entries: NativeStderrCategory[] = []
  for (const line of raw.split('\n').reverse()) {
    // Return only an exact known literal prefix via its enum. A suffix, even
    // one that appears harmless, may contain a path, credential or payload.
    const known = fragments.find(([, text]) => line.startsWith(text))
    if (!known) continue
    entries.push(known[0])
  }
  return { status: entries.length ? 'available' : 'filtered', truncated: false, entries }
}
