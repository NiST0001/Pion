import { describe, expect, it, vi } from 'vitest'
import type { IpcMain } from 'electron'
import type { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import type { ProjectStore } from '../../../../src/main/projects'
import { registerAgentIpc } from '../../../../src/main/ipc/agent'
import { IPC } from '../../../../src/shared/ipc'

describe('policy IPC commit owner', () => {
  it('passes the original main-frame guard through the policy publication boundary', async () => {
    const handlers = new Map<string, (...args: any[]) => unknown>()
    const frame = { detached: false }
    const sender = { id: 1, mainFrame: frame, isDestroyed: () => false }
    let published = false
    let finish!: () => void
    const waiting = new Promise<void>(resolve => { finish = resolve })
    const setToolPermissionPolicy = vi.fn(async (_cwd: string, _rules: unknown, assertCurrent: () => void) => {
      await waiting
      assertCurrent()
      published = true
    })
    const bridge = { setToolPermissionPolicy, withSessionOperation: (fn: () => unknown) => fn() } as unknown as AgentBridge
    registerAgentIpc({ ipcMain: { handle: (channel: string, fn: (...args: any[]) => unknown) => { handlers.set(channel, fn) } } as Pick<IpcMain, 'handle'>,
      bridge, projects: {} as ProjectStore, pushProjects: async () => {}, getMainWindowId: () => 1 })
    const promise = handlers.get(IPC.ToolPermissionPolicySet)!({ sender, senderFrame: frame }, '/project', { write: 'deny' })
    frame.detached = true
    finish()
    await expect(promise).rejects.toThrow()
    expect(published).toBe(false)
    expect(setToolPermissionPolicy).toHaveBeenCalledWith('/project', { write: 'deny' }, expect.any(Function))
  })
})
