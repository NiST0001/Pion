import { createHash } from 'node:crypto'
import { accessSync, constants, createReadStream, statSync } from 'node:fs'
import { isAbsolute } from 'node:path'
import type { Duplex, Readable } from 'node:stream'
import { RpcClient, type RpcClientOptions } from '@earendil-works/pi-coding-agent'
import { SdkHostPatchError } from './sdk-host-patch-error'
import { attachJsonlLineReader } from './jsonl-reader'

/** SDK 1.4/1.5 hostPatchVersion 1 instance port, from modes/rpc/rpc-client.js. */
type SdkStdoutReaderPort = {
  process: { stdout: Readable } | null
  stopReadingStdout: (() => void) | null
  handleLine(line: string): void
}

function useHostJsonlReader(client: RpcClient): void {
  const port = client as unknown as SdkStdoutReaderPort
  let detach: (() => void) | null = null
  Object.defineProperty(port, 'stopReadingStdout', {
    configurable: true,
    enumerable: true,
    get: () => detach,
    set(sdkDetach: (() => void) | null) {
      // SDK start assigns synchronously, before its first await and stdout delivery.
      // Retire that just-installed listener before any partial record is consumed.
      sdkDetach?.()
      detach = sdkDetach === null ? null : attachJsonlLineReader(port.process!.stdout, line => port.handleLine(line))
    }
  })
}

export type HostRpcClientOptions = RpcClientOptions & { onHostPipe?: (stream: Duplex) => void }
export interface AgentRuntimeFactory {
  cliPath(): string
  createClient(options: HostRpcClientOptions): RpcClient
  didNotSpawn?(client: RpcClient): boolean
}
export interface NodeAgentRuntimePaths { nodeExecutable: string; cliPath: string; nodeSha256?: string }

function validateFile(path: string, label: string, executable: boolean): void {
  if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) {
    throw new Error(`${label} must be an absolute path without NUL`)
  }
  if (!statSync(path).isFile()) throw new Error(`${label} must be a regular file`)
  accessSync(path, executable ? constants.X_OK : constants.R_OK)
}

/** Paths are selected by the composition root; filesystem access is deferred to start(). */
export function createNodeAgentRuntime(pathsOrGetter: NodeAgentRuntimePaths | (() => NodeAgentRuntimePaths)): AgentRuntimeFactory {
  const getPaths = typeof pathsOrGetter === 'function' ? pathsOrGetter : () => pathsOrGetter
  const unspawned = new WeakSet<RpcClient>()
  return {
    didNotSpawn: client => unspawned.has(client),
    cliPath: () => getPaths().cliPath,
    createClient(options) {
      // Resolve and freeze the owner-selected paths for this client, without probing the OS.
      const { nodeExecutable, cliPath, nodeSha256 } = getPaths()
      const client = new RpcClient({ ...options, cliPath, nodeExecutable } as RpcClientOptions)
      useHostJsonlReader(client)
      const start = client.start.bind(client), stop = client.stop.bind(client)
      const getState = client.getState.bind(client)
      client.getState = async () => {
        const state = await getState()
        const model = state.model
        // Pi 1.4 exposes pi-agent-core's DEFAULT_MODEL in get_state when model
        // resolution finds no usable model. Normalize only that sentinel before
        // admission; errors from any invoked mutation remain delivery-unknown.
        if (model?.id === 'unknown' && model.provider === 'unknown' && model.api === 'unknown'
          && model.name === 'unknown' && model.baseUrl === '' && model.contextWindow === 0 && model.maxTokens === 0) {
          return { ...state, model: undefined }
        }
        return state
      }
      unspawned.add(client)
      let retired = false
      client.stop = async () => { retired = true; await stop() }
      client.start = async () => {
        if (retired) throw new Error('Agent runtime retired before start')
        if ((RpcClient as typeof RpcClient & { pionHostVersion?: number }).pionHostVersion !== 1) {
          throw new SdkHostPatchError()
        }
        validateFile(nodeExecutable, 'Node executable', true)
        validateFile(cliPath, 'Agent entry', false)
        if (nodeSha256 !== undefined) {
          if (!/^[a-f0-9]{64}$/.test(nodeSha256)) throw new Error('Invalid Node sha256')
          const hash = createHash('sha256')
          for await (const chunk of createReadStream(nodeExecutable)) hash.update(chunk)
          if (hash.digest('hex') !== nodeSha256) throw new Error('Node sha256 mismatch')
        }
        if (retired) throw new Error('Agent runtime retired during preflight')
        unspawned.delete(client)
        await start()
      }
      return client
    }
  }
}
