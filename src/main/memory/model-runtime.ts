import { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { describeAgentSdkPaths } from '../../host/agent-sdk-paths'

export async function withMemoryModels<T>(agentDir: string, run: (runtime: ModelRuntime) => Promise<T>, refreshOnCreate = true) {
  const paths = describeAgentSdkPaths(agentDir)
  const runtime = await ModelRuntime.create({ authPath: paths.auth, modelsPath: paths.models,
    modelsStorePath: paths.modelsStore, allowModelNetwork: false, refreshOnCreate })
  try { return await run(runtime) } finally { await runtime.settleCredentialWrites() }
}
