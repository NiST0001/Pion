import { describe, expect, it } from 'vitest'
import { openAgentService } from '../../../../src/host/agent-service'

// Helper validation precedes root resolution and service construction.
const paths = {
  userData: '/fixture/unopened-profile', sdkAgentDir: '/fixture/unopened-sdk',
  nodeExecutable: '/fixture/node', runtimeEntry: '/fixture/runtime'
}

describe('native JPEG preview path admission', () => {
  it('rejects relative, empty and NUL executable paths before opening the service', async () => {
    for (const previewExecutable of ['pion', '', '/fixture/pion\0suffix']) {
      await expect(openAgentService({ ...paths, previewExecutable }, () => {}))
        .rejects.toThrow('Explicit absolute host path required')
    }
  })
  it('keeps clipboard transfer capabilities window-scoped and interactive only', async () => {
    for (const options of [{ clipboardWindow: '../bad' }, { clipboardWindow: 'a'.repeat(32), readOnly: true }]) {
      await expect(openAgentService({ ...paths, ...options }, () => {})).rejects.toThrow('Invalid clipboard window capability')
    }
  })
  it('rejects explicit helper configuration in read-only mode before opening the service', async () => {
    await expect(openAgentService({ ...paths, readOnly: true, previewExecutable: '/fixture/native' }, () => {}))
      .rejects.toThrow('Read-only preview executable forbidden')
  })
})
