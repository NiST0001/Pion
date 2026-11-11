// Internal entry for an explicitly launched, private-pipe profile-settings host.
// The native development launcher continues to use the independent diagnostic endpoint.
import { serveProfilePipe } from './profile-pipe'
import { describeProfilePaths } from './profile-paths'

async function main(): Promise<void> {
  const args = process.argv.slice(2)
  if (args.length !== 2 || args[0] !== '--user-data' || process.stdin.isTTY || process.stdout.isTTY) {
    throw new Error('Expected private pipes and one explicit profile root')
  }
  const { userData } = describeProfilePaths(args[1])
  await serveProfilePipe(process.stdin, process.stdout, userData)
}
void main().catch(() => {
  process.exitCode = 1
  process.stdin.destroy()
  process.stdout.destroy()
  process.stderr.write('Pion profile sidecar failed; retained writer markers require explicit diagnosis.\n')
})
