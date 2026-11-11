import { isAbsolute, join } from 'node:path'

/** A lexical, immutable SDK root description; no I/O, credential migration or writer lock. */
export function describeAgentSdkPaths(agentDir: string) {
  if (typeof agentDir !== 'string' || !isAbsolute(agentDir) || agentDir.includes('\0')) {
    throw new Error('SDK agent directory must be an absolute path without NUL')
  }
  return Object.freeze({
    agentDir,
    auth: join(agentDir, 'auth.json'),
    models: join(agentDir, 'models.json'),
    modelsStore: join(agentDir, 'models-store.json'),
    sessions: join(agentDir, 'sessions')
  })
}

export type AgentSdkPaths = ReturnType<typeof describeAgentSdkPaths>
