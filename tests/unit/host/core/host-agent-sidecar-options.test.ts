import { describe, expect, it, vi } from 'vitest'
import { parseAgentSidecarOptions } from '../../../../src/host/agent-sidecar-options'

// Parsing is lexical: accidental runtime imports or filesystem/process work fail
// here, without opening SDK code, credentials, a profile, or a child process.
const io = vi.hoisted(() => ({
  open: vi.fn(() => { throw new Error('Unexpected filesystem read') }),
  spawn: vi.fn(() => { throw new Error('Unexpected child process') })
}))
vi.mock('node:fs/promises', () => ({ open: io.open }))
vi.mock('node:child_process', () => ({ spawn: io.spawn }))
vi.mock('../../../../src/host/agent-service', () => { throw new Error('Unexpected Agent service import') })
vi.mock('../../../../src/host/agent-pipe', () => { throw new Error('Unexpected Agent pipe import') })

const base = ['--user-data', '/isolated/profile', '--sdk-agent-dir', '/isolated/agent', '--node', '/fixed/node', '--runtime-entry', '/fixed/runtime.mjs']
const catalog = ['--catalog-coding-root', '/missing/public/coding', '--catalog-ai-root', '/missing/public/ai']

describe('pure Agent sidecar CLI options', () => {
  it('preserves explicit root paths without defaulting native helpers or catalog libraries', () => {
    expect(parseAgentSidecarOptions(base)).toEqual({
      userData: base[1], sdkAgentDir: base[3], nodeExecutable: base[5], runtimeEntry: base[7], readOnly: false,
      previewExecutable: undefined, externalOpener: undefined, catalogSdkPaths: undefined
    })
    expect(parseAgentSidecarOptions([...base, '--read-only']).readOnly).toBe(true)
  })

  it('accepts independent helper paths and paired literal library paths without starting Agent', () => {
    const tail = ['--external-opener', '/missing/helper', ...catalog, '--preview-executable', '/missing/native']
    const parsed = parseAgentSidecarOptions([...base, ...tail])
    expect(parsed).toMatchObject({
      previewExecutable: '/missing/native', externalOpener: '/missing/helper',
      catalogSdkPaths: { codingRoot: catalog[1], aiRoot: catalog[3] }
    })
    expect(Object.isFrozen(parsed.catalogSdkPaths)).toBe(true)
    for (const helper of ['--preview-executable', '--external-opener']) {
      expect(parseAgentSidecarOptions([...base, helper, '/literal/../helper']).readOnly).toBe(false)
      expect(() => parseAgentSidecarOptions([...base, '--read-only', ...catalog, helper, '/helper'])).toThrow('Read-only host helper forbidden')
      expect(() => parseAgentSidecarOptions([...base, helper, '/helper', '--read-only'])).toThrow('Read-only host helper forbidden')
    }
    expect(parseAgentSidecarOptions([...base, ...catalog, '--read-only'])).toMatchObject({ readOnly: true, catalogSdkPaths: parsed.catalogSdkPaths })
    expect(io.open).not.toHaveBeenCalled()
    expect(io.spawn).not.toHaveBeenCalled()
  })

  it('rejects partial pairs, duplicate/missing/unknown flags and flags without explicit roots', () => {
    for (const tail of [catalog.slice(0, 2), catalog.slice(2), [...catalog, ...catalog], ['--read-only', '--read-only'],
      ['--preview-executable'], ['--external-opener', '--read-only'], ['--catalog-ai-root'], ['--catalog-sdk-paths', '{}'], ['--interactive'], ['--auth'], ['--portal']]) {
      expect(() => parseAgentSidecarOptions([...base, ...tail])).toThrow()
    }
    for (const flagsOnly of [[], catalog, ['--read-only'], ['--preview-executable', '/native'], ['--external-opener', '/helper']]) {
      expect(() => parseAgentSidecarOptions(flagsOnly)).toThrow('Expected explicit host paths')
    }
    expect(io.open).not.toHaveBeenCalled()
    expect(io.spawn).not.toHaveBeenCalled()
  })

  it('rejects relative, NUL, and vague object values rather than interpreting path descriptors', () => {
    for (const index of [1, 3, 5, 7]) {
      for (const value of ['', 'relative/path', 'file:///absolute/path', '/bad\0path', { path: '/absolute' }]) {
        const args = [...base] as unknown[]
        args[index] = value
        expect(() => parseAgentSidecarOptions(args as string[])).toThrow()
      }
    }
    for (const flag of ['--preview-executable', '--external-opener', '--catalog-coding-root', '--catalog-ai-root']) {
      for (const value of ['relative/path', '/bad\0path', { path: '/absolute' }]) {
        const otherRoot = flag === '--catalog-coding-root' ? ['--catalog-ai-root', '/ai'] : flag === '--catalog-ai-root' ? ['--catalog-coding-root', '/coding'] : []
        expect(() => parseAgentSidecarOptions([...base, flag, value, ...otherRoot] as string[])).toThrow()
      }
    }
  })
})
