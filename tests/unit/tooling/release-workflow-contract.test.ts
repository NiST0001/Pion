import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import { describe, expect, it } from 'vitest'
import { parse } from 'yaml'
import { RELEASE_NOTES } from '../../../src/shared/release-notes'

// Source contracts only: no workflow or shell execution.
const repo = new URL('../../../', import.meta.url)
const read = (path: string) => readFileSync(new URL(path, repo), 'utf8')
interface Step { run?: string; if?: string; with?: Record<string, string | boolean>; 'continue-on-error'?: boolean }
interface Job { needs?: string[]; if?: string; 'runs-on': string; steps: Step[]; 'continue-on-error'?: boolean }
interface Workflow { on: unknown; permissions: Record<string, string>; jobs: Record<string, Job> }
const qualitySource = read('.github/workflows/quality.yml')
const quality = parse(qualitySource) as Workflow
const notesSource = read('.github/workflows/release-notes.yml')
const notes = parse(notesSource) as Workflow
const candidate = parse(read('.github/workflows/native-candidate.yml')) as Workflow
const { version, scripts } = JSON.parse(read('package.json')) as { version: string; scripts: Record<string, string> }

function checkNotes(env: Record<string, string>, bundled: unknown = RELEASE_NOTES, packageVersion: unknown = version): void {
  const run = notes.jobs.notes.steps.find(step => step.run?.includes('RELEASE_NOTES'))?.run ?? ''
  const js = /^node --input-type=module <<'NODE'\n([\s\S]*?)\nNODE\n/m.exec(run)?.[1]
  assert.ok(js, 'Missing bundled notes check')
  runInNewContext(js.replace(/^import .+\n/gm, ''), {
    assert, process: { env }, RELEASE_NOTES: bundled,
    readFileSync(path: string, encoding: string) {
      assert.equal(path, 'package.json')
      assert.equal(encoding, 'utf8')
      return JSON.stringify({ version: packageVersion })
    }
  }, { timeout: 1_000 })
}

describe('GPUI-only quality and bundled notes workflows', () => {
  it('keeps both same-revision quality jobs mandatory on push and PR', () => {
    expect(quality.on).toEqual({ push: { branches: ['**'] }, pull_request: null })
    expect(quality.permissions).toEqual({ contents: 'read' })
    const { gate, test: linux, windows } = quality.jobs
    expect([...gate.needs!].sort()).toEqual(['test', 'windows'])
    expect(gate.if).toBeUndefined()
    expect(gate['continue-on-error']).toBeUndefined()
    expect(linux['runs-on']).toBe('ubuntu-latest')
    expect(windows['runs-on']).toBe('windows-latest')
    for (const job of [linux, windows]) {
      expect(job.if).toBeUndefined()
      expect(job['continue-on-error']).toBeUndefined()
      expect(job.steps.every(step => step['continue-on-error'] === undefined)).toBe(true)
      expect(job.steps.some(step => step.with?.ref === '${{ github.sha }}' && step.with['persist-credentials'] === false)).toBe(true)
      const commands = job.steps.filter(step => step.run && step.if === undefined).map(step => step.run)
      expect(commands.slice(0, 3)).toEqual([
        'npm ci --ignore-scripts --no-audit --no-fund',
        'node scripts/apply-sdk-patches.mjs',
        'npm run typecheck'
      ])
    }
    expect(linux.steps.filter(step => !step.if).map(step => step.run)).toEqual(expect.arrayContaining([
      'npm run test:coverage', 'npm run test:native', 'npm run build -- --node-only'
    ]))
    expect(windows.steps.find(step => !step.if && step.run?.startsWith('npm run test:backend -- '))?.run)
      .toContain('--outputFile.json=vitest-windows.json')
    expect(qualitySource).not.toMatch(/secrets\.|workflow_run|test:e2e|rpc-smoke|gui-cdp-test|xvfb-run|playwright|electron-builder/)
  })

  it('wires npm and the manual candidate job to the retained backend and native test runners', () => {
    expect(scripts).toMatchObject({
      dev: 'node scripts/dev.mjs', 'dev:native': 'node scripts/dev.mjs', start: 'node scripts/dev.mjs',
      build: 'node scripts/build-native.mjs', postinstall: 'node scripts/apply-sdk-patches.mjs',
      typecheck: 'tsc --noEmit -p tsconfig.node.json && tsc --noEmit -p tsconfig.test.json',
      test: 'npm run test:backend && npm run test:native', 'test:backend': 'vitest run',
      'test:native': 'node --test "tests/native/*.test.mjs"',
      'test:coverage': 'vitest run --config vitest.coverage.config.ts --coverage'
    })
    expect(Object.keys(scripts).filter(name => /^dist(?:$|:)|^test:(?:e2e|legacy-ui)$/.test(name))).toEqual([])
    expect(candidate.on).toMatchObject({ workflow_dispatch: { inputs: { authorize_ci_dependencies: { default: false } } } })
    const source = candidate.jobs['source-quality']
    expect(source.if).toBe('inputs.authorize_ci_dependencies')
    expect(source.steps.filter(step => /npm (?:test|run test:)|node --test/.test(step.run ?? '')))
      .toMatchObject([{ if: 'inputs.run_node_tests', run: 'npm test' }])
  })

  it('keeps notes read-only and checks the checked-out version without a publishing workflow', () => {
    expect(notes.on).toMatchObject({ push: { tags: ['v*'] }, pull_request: {} })
    expect(notes.permissions).toEqual({ contents: 'read' })
    expect(notes.jobs.notes.steps.some(step => step.with?.ref === '${{ github.sha }}' && step.with['persist-credentials'] === false)).toBe(true)
    expect(notesSource).not.toMatch(/secrets\.|contents: write|npm (?:ci|run build)|--publish/)
    expect(existsSync(new URL('.github/workflows/release.yml', repo))).toBe(false)
    expect(() => checkNotes({ GITHUB_REF_TYPE: 'branch' })).not.toThrow()
    expect(() => checkNotes({ GITHUB_REF_TYPE: 'tag', GITHUB_REF: `refs/tags/v${version}` })).not.toThrow()
    expect(() => checkNotes({ GITHUB_REF_TYPE: 'tag', GITHUB_REF: 'refs/tags/v999.0.0' })).toThrow()
    for (const bundled of [[], [{ version: 'old', changes: ['change'] }], [{ version, changes: [] }], [{ version, changes: [' '] }]]) {
      expect(() => checkNotes({}, bundled)).toThrow()
    }
    expect(() => checkNotes({}, RELEASE_NOTES, '')).toThrow()
  })
})
