import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { build } from 'esbuild'
import { expect, it } from 'vitest'
import { createNodeAgentRuntime } from '../../../../src/host/agent-runtime'
import { attachPolicyOwnerPipe } from '../../../../src/host/policy-pipe'
import { ToolPermissionStore } from '../../../../src/main/tool-permissions'
import { VerificationService } from '../../../../src/main/verification'
import { PiWorkflowWorkerRunner } from '../../../../src/main/workflow/runners'

it('runs the real workflow SDK worker, preserves its explicit tool subset and closes its policy owner', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-workflow-g1-')))
  const project = join(root, 'project'), sdk = join(root, 'sdk'), profile = join(root, 'profile'), policy = join(root, 'policy')
  const store = new ToolPermissionStore(() => profile)
  try {
    await Promise.all([mkdir(project), mkdir(sdk), mkdir(profile), mkdir(policy)])
    await symlink(await realpath(resolve('node_modules')), join(root, 'node_modules'), 'dir')
    await writeFile(join(project, 'fixture.txt'), 'P1 fixture input\n')
    await writeFile(join(sdk, 'auth.json'), '{"pion-sentinel":{"type":"api_key","key":"synthetic-fixture-only"}}\n')
    await writeFile(join(sdk, 'settings.json'), JSON.stringify({ defaultProvider: 'pion-p1-fixture', defaultModel: 'pion-p1-fixture',
      defaultTools: ['read', 'write', 'bash'], enabledModels: ['pion-p1-fixture/pion-p1-fixture'], cacheWarming: 'off' }))
    await build({ entryPoints: { 'p1-agent-runtime': resolve('tests/fixtures/p1-agent-runtime.ts'),
      'policy-client': resolve('src/host/policy-client.ts') }, outdir: root, outExtension: { '.js': '.mjs' }, splitting: true,
      bundle: true, packages: 'external', platform: 'node', format: 'esm', target: 'node22', logLevel: 'silent' })
    const rules = { read: 'allow', write: 'allow', shell: 'allow', network: 'deny', external: 'deny' } as const
    await store.setPolicy(project, rules)
    const permissionConfigPath = join(policy, 'permissions.json')
    await writeFile(permissionConfigPath, JSON.stringify({ version: 1, projects: { [project]: rules } }))
    const admissions: Array<{ tool: string; hasPermission: boolean; error?: string }> = []
    const worker = new PiWorkflowWorkerRunner(() => store.ensureExtension(), {
      runtimeFactory: createNodeAgentRuntime({ nodeExecutable: process.execPath, cliPath: join(root, 'p1-agent-runtime.mjs') }),
      sdkAgentDir: sdk,
      attachPolicyPipe: (stream, options) => attachPolicyOwnerPipe(stream, { ...options, store, questions: async () => ({ timeoutMinutes: null }),
        authorize: async request => {
          const admission = { tool: request.toolName, hasPermission: !!request.permission, error: undefined as string | undefined }
          admissions.push(admission)
          try { return await options.authorize(request) } catch (error) { admission.error = String(error); throw error }
        } })
    })
    const progress: string[] = []
    const result = await worker.run({ id: 'g1-worker', workflowId: 'g1-workflow', role: 'implementer', cwd: project,
      prompt: 'Run the fixture tools.', permissionConfigPath, signal: new AbortController().signal }, message => progress.push(message))
    expect(result.output).toContain('P1 fixture complete')
    expect(() => worker.assertWorktreeDeletionIdle(project)).not.toThrow()
    expect(await readFile(join(project, 'result.txt'), 'utf8')).toBe('P1 fixture result\n')
    expect(result.sessionPath).toBeTruthy()
    const session = await readFile(result.sessionPath!, 'utf8')
    const records = session.trim().split('\n').map(line => JSON.parse(line))
    for (const name of ['read', 'write']) {
      const result = records.find(record => record.message?.role === 'toolResult' && record.message.toolName === name)
      expect(result?.message, `actual ${name} result: ${JSON.stringify(result?.message)}; admissions: ${JSON.stringify(admissions)}`).toMatchObject({ toolName: name, isError: false })
      if (name !== 'write') expect(JSON.stringify(result.message.content)).toContain('P1 fixture input')
    }
    const excluded = records.find(record => record.message?.role === 'toolResult' && record.message.toolName === 'bash')
    expect(excluded?.message).toMatchObject({ toolName: 'bash', isError: true })
    expect(JSON.stringify(excluded.message.content)).toContain('Tool bash not found')
    // Role policy allowing shell still intersects the explicit SDK tool ceiling.
    expect(admissions.map(item => item.tool)).toEqual(['read', 'write'])
    expect(progress).toEqual(expect.arrayContaining(['运行工具：read', '运行工具：write']))
  } finally {
    await store.shutdown()
    await rm(root, { recursive: true, force: true })
  }
}, 120_000)

it('discovers and executes a local Node verification command and waits for actual shutdown', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-verification-g1-')))
  const project = join(root, 'project')
  const service = new VerificationService(join(root, 'verification.json'))
  try {
    await mkdir(project)
    await writeFile(join(project, 'package.json'), JSON.stringify({ name: 'pion-verification-fixture', private: true,
      scripts: { test: 'node check.cjs' } }))
    await writeFile(join(project, 'check.cjs'), "require('node:fs').writeFileSync('verified.txt', 'local verification\\n'); console.log('fixture verification passed')\n")
    const plan = await service.discover(project)
    expect(plan.steps).toEqual([expect.objectContaining({ id: 'package:test', cwd: project, args: ['run', 'test'] })])
    expect(service.getPolicy(project).autoRepair).toBe(false)
    const started = await service.start(project, { kinds: ['test'] })
    await service.waitForRun(started.id)
    const result = service.listRuns(project).find(run => run.id === started.id)
    expect(result).toMatchObject({ state: 'passed', steps: [{ state: 'passed', exitCode: 0 }] })
    expect(result!.steps[0].outputTail).toContain('fixture verification passed')
    expect(await readFile(join(project, 'verified.txt'), 'utf8')).toBe('local verification\n')
    expect(() => service.assertWorktreeDeletionIdle(project)).not.toThrow()
  } finally {
    await service.shutdown()
    await rm(root, { recursive: true, force: true })
  }
}, 60_000)
