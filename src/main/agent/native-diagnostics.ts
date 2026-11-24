import { NATIVE_DIAGNOSTICS_LIMIT, NATIVE_STDERR_FRAGMENTS, type NativeRuntimeDiagnostics, type NativeStderrCategory } from '../../shared/desktop-protocol/native-command-diagnostics'

type Stderr = NativeRuntimeDiagnostics['stderr']
const INPUT_LIMIT = 8192 // UTF-16 code units of the already-collected SDK string
const fragments = Object.entries(NATIVE_STDERR_FRAGMENTS) as [NativeStderrCategory, string][]
export const unavailableStderr = (): Stderr => ({ status: 'unavailable', truncated: false, entries: [] })

export function projectRuntimeStderr(read: () => string): Stderr {
  let raw: string
  try { raw = read() } catch { return unavailableStderr() }
  if (typeof raw !== 'string') return unavailableStderr()
  if (!raw.length) return { status: 'empty', truncated: false, entries: [] }
  let truncated = raw.length > INPUT_LIMIT
  let tail = raw.slice(-INPUT_LIMIT)
  if (truncated && raw[raw.length - INPUT_LIMIT - 1] !== '\n') {
    const boundary = tail.indexOf('\n')
    tail = boundary < 0 ? '' : tail.slice(boundary + 1)
  }
  const entries: NativeStderrCategory[] = []
  for (const line of tail.split('\n').reverse()) {
    // Return only an exact known literal prefix via its enum. A suffix, even
    // one that appears harmless, may contain a path, credential or payload.
    const known = fragments.find(([, text]) => line.startsWith(text))
    if (!known) continue
    if (entries.length === NATIVE_DIAGNOSTICS_LIMIT) { truncated = true; break }
    entries.push(known[0])
  }
  return { status: entries.length ? 'available' : 'filtered', truncated, entries }
}
