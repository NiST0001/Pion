import { EventEmitter } from 'node:events'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import type { RpcClient } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import type { PolicyExecutionRequest } from '../../../src/shared/desktop-protocol/policy-runtime'
import { PiWorkflowWorkerRunner } from '../../../src/main/workflow/runners'

describe('workflow fixed Node runtime', () => {
  it('rejects dispatch when the runtime factory has not been injected', async () => {
    const runner = new PiWorkflowWorkerRunner(async () => '/fixture/permission.ts')
    const progress = vi.fn()
    await expect(runner.run({
      id: 'one', workflowId: 'workflow', role: 'planner', cwd: '/fixture',
      prompt: 'plan', permissionConfigPath: '/fixture/permissions.json'
    }, progress)).rejects.toThrow('runtime')
    expect(progress).not.toHaveBeenCalled()
    expect(() => runner.assertWorktreeDeletionIdle('/fixture')).not.toThrow()
  })

  it('uses the inherited policy port and checks risks from the shared permission schema', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-workflow-policy-'))
    try {
      const config = join(directory, 'permissions.json')
      await writeFile(config, JSON.stringify({ version: 1, projects: { [directory]: {
        read: 'allow', write: 'deny', shell: 'deny', network: 'deny', external: 'deny'
      } } }))
      class Child extends EventEmitter {
        exitCode: number | null = null
        signalCode: string | null = null
        stdio = Array.from({ length: 4 }, () => ({ closed: false }))
      }
      const child = new Child()
      let authorize!: (request: PolicyExecutionRequest) => Promise<() => void>
      const confirm = vi.fn(async () => {
        expect(child.exitCode).toBe(0)
        expect(child.stdio.every((stream) => stream.closed)).toBe(true)
      })
      const request: PolicyExecutionRequest = {
        toolCallId: 'call', toolName: 'read', cwd: directory, categories: ['read'],
        permission: { toolName: 'read', category: 'read', policyCategories: ['read'],
          summary: 'read', detail: 'read', risks: [], canRemember: false }
      }
      const client = {
        process: null as Child | null,
        start: vi.fn(async () => {}),
        stop: vi.fn(async () => {
          child.exitCode = 0
          child.emit('exit')
          child.stdio.forEach((stream) => { stream.closed = true })
          child.emit('close')
          client.process = null
        }),
        abort: vi.fn(async () => {}),
        onEvent: vi.fn(() => () => {}),
        getState: vi.fn(async () => ({ sessionFile: null })),
        getStderr: vi.fn(() => ''),
        prompt: vi.fn(async () => {
          const release = await authorize(request)
          release()
          await expect(authorize({ ...request, permission: { ...request.permission!, risks: ['sensitive-path'] } })).rejects.toThrow(/风险/)
          await expect(authorize({ ...request, permission: undefined })).rejects.toThrow(/风险/)
          await expect(authorize({ ...request, categories: ['write'] })).rejects.toThrow(/策略拒绝/)
          return 'handled' as const
        })
      }
      const runner = new PiWorkflowWorkerRunner(async () => '/fixture/permission.ts', {
        sdkAgentDir: '/fixture/agent',
        runtimeFactory: {
          cliPath: () => '/fixture/cli.js',
          createClient(options) {
            client.start.mockImplementationOnce(async () => {
              client.process = child
              options.onHostPipe?.(new PassThrough())
            })
            return client as unknown as RpcClient
          }
        },
        attachPolicyPipe(stream, options) {
          authorize = options.authorize
          return { ready: Promise.resolve(), retire: vi.fn(), readNativeTasks: () => undefined,
            confirmProcessExit: async () => { await confirm(); stream.destroy() } }
        }
      })
      await expect(runner.run({ id: 'one', workflowId: 'workflow', role: 'planner', cwd: directory,
        prompt: 'plan', permissionConfigPath: config }, vi.fn())).resolves.toMatchObject({ output: 'Agent 已完成，但没有返回文本输出。' })
      expect(client.start).toHaveBeenCalledOnce()
      expect(client.stop).toHaveBeenCalledOnce()
      expect(confirm).toHaveBeenCalledOnce()
      expect(() => runner.assertWorktreeDeletionIdle(directory)).not.toThrow()
    } finally {
      await rm(directory, { recursive: true, force: true })
    }
  })
})
