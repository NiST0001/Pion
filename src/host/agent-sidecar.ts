// Explicit internal entry. The native launcher continues to use its diagnostic sidecar.
import { serveAgentPipe } from './agent-pipe'
import { parseAgentSidecarOptions } from './agent-sidecar-options'

// stdout is owned exclusively by framed desktop IPC, including Bridge logs.
console.log = console.error
console.info = console.error

async function main(): Promise<void> {
  const paths = parseAgentSidecarOptions(process.argv.slice(2))
  if (process.stdin.isTTY || process.stdout.isTTY) throw new Error('Expected private pipes and explicit host paths')
  await serveAgentPipe(process.stdin, process.stdout, paths)
}
void main().catch(() => {
  process.exitCode = 1
  process.stdin.destroy(); process.stdout.destroy()
  process.stderr.write('Oneiron Agent sidecar failed; diagnose retained resources before retrying.\n')
})
