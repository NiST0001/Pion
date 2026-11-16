import { describe, expect, it } from 'vitest'
import { openAgentService } from '../../../../src/host/agent-service'

// Admission failures precede ProfileWriter.acquire: no SDK or child is needed.
const paths = {
  userData: '/fixture/unopened-profile', sdkAgentDir: '/fixture/unopened-sdk',
  nodeExecutable: '/fixture/node', runtimeEntry: '/fixture/runtime'
}

describe('native JPEG preview path admission', () => {
  it('rejects relative, empty and NUL executable paths before profile acquisition', async () => {
    for (const previewExecutable of ['pion', '', '/fixture/pion\0suffix']) {
      await expect(openAgentService({ ...paths, previewExecutable }, () => {}))
        .rejects.toThrow('Explicit absolute host path required')
    }
  })
  it('rejects explicit helper configuration in read-only mode before profile acquisition', async () => {
    await expect(openAgentService({ ...paths, readOnly: true, previewExecutable: '/fixture/native' }, () => {}))
      .rejects.toThrow('Read-only preview executable forbidden')
  })
})
