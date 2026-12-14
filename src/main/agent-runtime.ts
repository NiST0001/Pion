import { runRpcMode } from '@earendil-works/pi-coding-agent'
import { NATIVE_STDERR_FRAGMENTS } from '../shared/desktop-protocol/native-command-diagnostics'
import { createPionRuntime } from './agent/runtime-host'
import { runRuntimeLifecycle } from './agent/runtime-lifecycle'

// stdout belongs exclusively to the RPC protocol, including during startup.
console.log = console.error
console.info = console.error
void runRuntimeLifecycle(
  () => createPionRuntime(process.argv.slice(2)),
  async (runtime) => {
    for (const diagnostic of runtime.diagnostics) console.error(`[oneiron runtime] ${diagnostic.message}`)
    await runRpcMode(runtime)
  }
).then((result) => {
  if (result.runFailed) console.error(NATIVE_STDERR_FRAGMENTS.startup, result.error)
  if (result.cleanupFailed) console.error(NATIVE_STDERR_FRAGMENTS.cleanup)
  // The owner has finished its shutdown attempt before any explicit exit.
  if (result.runFailed || result.cleanupFailed) process.exit(1)
})
