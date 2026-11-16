import { EventEmitter } from 'node:events'
import { resolve } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import type { SettingsManager } from '@earendil-works/pi-coding-agent'

const mock = vi.hoisted(() => ({ execFile: vi.fn() }))
vi.mock('node:child_process', () => ({ execFile: mock.execFile }))
vi.mock('../../../src/main/pi-runtime', () => ({ piCliPath: () => '/fixture/cli.js' }))
import { PluginManager } from '../../../src/main/plugin-manager'

const settings = { getNpmCommand: () => ['npm'] } as unknown as SettingsManager
const dependencies = {
  getAgentDir: () => resolve('fixture-agent'),
  createSettingsManager: () => settings
}

describe('plugin fixed Node executable', () => {
  it('rejects missing and relative executables before spawning', async () => {
    mock.execFile.mockClear()
    await expect(new PluginManager(dependencies).uninstall('npm:fixture')).rejects.toThrow()
    await expect(new PluginManager({ ...dependencies, nodeExecutable: () => 'node' }).uninstall('npm:fixture')).rejects.toThrow()
    expect(mock.execFile).not.toHaveBeenCalled()
  })

  it('selects the explicit executable and waits for close', async () => {
    const child = new EventEmitter()
    let callback!: (error: Error | null, stdout: string, stderr: string) => void
    mock.execFile.mockImplementation((command, _args, _options, cb) => {
      expect(command).toBe(process.execPath)
      callback = cb
      return child
    })
    const manager = new PluginManager({ ...dependencies, nodeExecutable: () => process.execPath })
    let settled = false
    const operation = manager.uninstall('npm:fixture').finally(() => { settled = true })
    await vi.waitFor(() => expect(callback).toBeTypeOf('function'))
    callback(null, 'ok', '')
    await Promise.resolve()
    expect(settled).toBe(false)
    child.emit('close', 0, null)
    await expect(operation).resolves.toMatchObject({ output: 'ok' })
  })
})
