import { isAbsolute } from 'node:path'
import type { AgentServicePaths } from './agent-service'
import { describeNativeCatalogSdkPaths } from './native/business/model-catalog'

/** Pure private CLI schema; all paths are lexical and no SDK files are opened. */
export function parseAgentSidecarOptions(args: readonly string[]): AgentServicePaths {
  let readOnly = false
  const values = new Map<string, string>()
  const optional = new Set(['--preview-executable', '--external-opener', '--catalog-coding-root', '--catalog-ai-root', '--node-pty-root', '--notification-executable'])
  for (let index = 8; index < args.length; index++) {
    const flag = args[index]
    if (flag === '--read-only' && !readOnly) readOnly = true
    else if (optional.has(flag) && !values.has(flag) && args[index + 1] && !args[index + 1].startsWith('--')) values.set(flag, args[++index])
    else throw new Error('Unsupported or duplicate host option')
  }
  if (args.length < 8 || args[0] !== '--user-data' || args[2] !== '--sdk-agent-dir' || args[4] !== '--node' || args[6] !== '--runtime-entry') throw new Error('Expected explicit host paths')
  const codingRoot = values.get('--catalog-coding-root'), aiRoot = values.get('--catalog-ai-root')
  if ((codingRoot === undefined) !== (aiRoot === undefined)) throw new Error('Paired model catalog library roots required')
  const catalogSdkPaths = codingRoot === undefined ? undefined : describeNativeCatalogSdkPaths({ codingRoot, aiRoot: aiRoot! })
  const previewExecutable = values.get('--preview-executable'), externalOpener = values.get('--external-opener')
  const nodePtyRoot = values.get('--node-pty-root'), notificationExecutable = values.get('--notification-executable')
  if (readOnly && (previewExecutable !== undefined || externalOpener !== undefined || nodePtyRoot !== undefined || notificationExecutable !== undefined)) throw new Error('Read-only host helper forbidden')
  for (const path of [args[1], args[3], args[5], args[7], ...values.values()]) {
    if (!isAbsolute(path) || path.includes('\0')) throw new Error('Explicit absolute host path required')
  }
  return { userData: args[1], sdkAgentDir: args[3], nodeExecutable: args[5], runtimeEntry: args[7], readOnly,
    previewExecutable, externalOpener, catalogSdkPaths, nodePtyRoot, notificationExecutable }
}
