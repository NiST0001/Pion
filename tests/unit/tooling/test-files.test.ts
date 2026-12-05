import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { discoverTestFiles, TEST_FILE_PATTERNS } from '../../test-files'
import normal from '../../../vitest.config'
import coverage from '../../../vitest.coverage.config'

describe('isolated coverage discovery', () => {
  it('discovers nested Node unit tests and excludes other runners and fixtures', () => {
    const root = mkdtempSync(join(tmpdir(), 'pion-test-discovery-'))
    try {
      const paths = ['tests/unit/nested/a.test.ts', 'tests/unit/b.test.ts',
        'tests/unit/b.test.tsx', 'tests/native/a.test.mjs', 'tests/fixtures/a.test.ts',
        'tests/renderer/a.test.ts', 'tests/e2e/a.spec.ts', 'tests/unit/helper.ts']
      for (const path of paths) {
        mkdirSync(dirname(join(root, path)), { recursive: true })
        writeFileSync(join(root, path), '')
      }
      expect(discoverTestFiles(root)).toEqual(paths.slice(0, 2).sort())
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  })

  it('gives every normally discovered file a unique, single-file coverage project', () => {
    expect(normal.test?.include).toEqual(TEST_FILE_PATTERNS)
    const files = discoverTestFiles()
    expect(normal.test?.environment).toBe('node')
    expect(normal.test?.setupFiles).toBeUndefined()
    const projects = coverage.test?.projects as Array<{ extends?: unknown; test: { name: string; include: string[]; pool: string; environment: string; setupFiles?: string[] } }>
    expect(projects.map(project => project.test.name)).toEqual(files)
    expect(new Set(projects.map(project => project.test.name)).size).toBe(files.length)
    for (const project of projects) {
      expect(project.extends).toBeUndefined()
      expect(project.test.include).toEqual([project.test.name])
      expect(project.test.pool).toBe('threads')
      expect(project.test.environment).toBe('node')
      expect(project.test.setupFiles).toBeUndefined()
    }
    expect(files).toContain('tests/unit/host/core/host-agent-service.test.ts')
  })

  it('measures retained shared, main and host TypeScript with the existing thresholds', () => {
    const scope = { provider: 'v8', include: ['src/{shared,main,host}/**/*.ts'], exclude: ['**/*.d.ts'] }
    expect(normal.test?.coverage).toMatchObject(scope)
    expect(coverage.test?.coverage).toMatchObject({
      ...scope,
      thresholds: { statements: 15, branches: 12, functions: 10, lines: 17 }
    })
  })
})
