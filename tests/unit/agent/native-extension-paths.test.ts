import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { ensureNativePlanModeExtension, nativePlanModeExtensionSource } from '../../../src/main/agent/plan-mode'
import { ensureNativeTaskExtension, nativeTaskExtensionSource } from '../../../src/main/agent/task-planning'
import { ToolPermissionStore } from '../../../src/main/tool-permissions'

vi.mock('electron', () => { throw new Error('runtime extension paths must not load Electron') })

it('materializes plan, task and permission extensions in each explicit host root', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-host-extensions-'))
  try {
    for (const folder of ['first', 'second', 'first']) {
      const profile = join(root, folder)
      const plan = await ensureNativePlanModeExtension(profile)
      const tasks = await ensureNativeTaskExtension(profile)
      const permissions = new ToolPermissionStore(() => profile)
      const gate = await permissions.ensureExtension()
      expect(plan).toBe(join(profile, 'runtime/pion-plan-mode-extension.ts'))
      expect(tasks).toBe(join(profile, 'runtime/pion-native-task-extension.ts'))
      expect(gate).toBe(join(profile, 'runtime/pion-tool-permission-extension.ts'))
      expect(permissions.filePath).toBe(join(profile, 'pion-tool-permissions.json'))
      expect(await readFile(plan, 'utf8')).toBe(nativePlanModeExtensionSource())
      expect(await readFile(tasks, 'utf8')).toBe(nativeTaskExtensionSource())
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})
