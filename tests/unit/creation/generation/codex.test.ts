import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { expect, it, onTestFinished, vi } from 'vitest'
import * as transport from '../../../../src/main/agent/codex-image-transport'
import { runCodex } from '../../../../src/main/creation/providers/codex'
import type { GenerationJob, OpenProject } from '../../../../src/shared/creation'
import { makeStaticPng } from '../../../fixtures/static-png'

async function fixture() {
  const parent = await mkdtemp(join(tmpdir(), 'oneiron-creation-codex-'))
  onTestFinished(() => rm(parent, { recursive: true, force: true }))
  const root = join(parent, 'project'), agentDir = join(parent, 'sdk')
  await mkdir(root)
  const job: GenerationJob = { id: 'job-1', createdAt: 1, status: 'submitted',
    input: { provider: 'codex', kind: 'image', prompt: '蓝色小船', assetIds: [] } }
  const open: OpenProject = {
    entry: { id: 'p', name: '绘本', file: join(root, 'project.oneironproj'), openedAt: 1 },
    project: { version: 1, id: 'p', name: '绘本', revision: 1, updatedAt: 1,
      assets: [], types: [], entities: [], sequences: [], jobs: [job] }
  }
  const bytes = makeStaticPng()
  const runtime = { getAuth: vi.fn(), settleCredentialWrites: vi.fn() }
  const create = vi.spyOn(ModelRuntime, 'create').mockResolvedValue(runtime as unknown as ModelRuntime)
  const generate = vi.fn<transport.CodexImageGenerator>().mockResolvedValue({ bytes, width: 1, height: 1 })
  vi.spyOn(transport, 'createCodexImageGenerator').mockImplementation(({ getAuth }) => async (request, signal) => {
    await getAuth({ signal, minOAuthValidityMs: 300_000 })
    return generate(request, signal)
  })
  return { root, agentDir, open, job, bytes, create, runtime, generate, run: () => runCodex(open, job, agentDir) }
}

it('uses the injected SDK root and saves a new project PNG without a chat session', async () => {
  const { root, agentDir, run, bytes, create, runtime, generate } = await fixture()
  const path = await run()
  expect(path).toBe(join(root, 'assets', '图像', '输出', 'job-1.png'))
  expect(await readFile(path)).toEqual(bytes)
  expect(await readdir(join(root, 'assets', '图像', '输出'))).toEqual(['job-1.png'])
  expect(create).toHaveBeenCalledExactlyOnceWith({ authPath: join(agentDir, 'auth.json'), modelsPath: join(agentDir, 'models.json'),
    modelsStorePath: join(agentDir, 'models-store.json'), allowModelNetwork: false, refreshOnCreate: false })
  expect(runtime.getAuth).toHaveBeenCalledExactlyOnceWith('openai-codex', { signal: expect.any(AbortSignal), minOAuthValidityMs: 300_000 })
  expect(runtime.settleCredentialWrites).toHaveBeenCalledOnce()
  expect(generate).toHaveBeenCalledExactlyOnceWith({ prompt: '蓝色小船', model: 'gpt-image-2', size: 'auto', quality: 'auto' }, expect.any(AbortSignal))
  await expect(run()).rejects.toThrow('已经存在')
  expect(create).toHaveBeenCalledOnce()
  expect(generate).toHaveBeenCalledOnce()
  expect(await readFile(path)).toEqual(bytes)
})

it('passes only confirmed originals in order, preserving model, size and quality', async () => {
  const { root, open, job, run, generate } = await fixture()
  const references = [makeStaticPng(2), makeStaticPng(3)]
  for (const [index, bytes] of references.entries()) {
    const id = String(index), path = `${id}.png`
    open.project.assets.push({ id, path, kind: 'image', name: id, tags: [], folder: '', updatedAt: 1, thumbnail: 'preview.png' })
    await writeFile(join(root, path), bytes)
  }
  job.input = { ...job.input, assetIds: ['1', '0'], model: 'gpt-image-2.5-flare', size: '1024x1536', quality: 'high' }
  await run()
  expect(generate.mock.calls[0][0]).toMatchObject({ model: 'gpt-image-2.5-flare', size: '1024x1536', quality: 'high',
    images: [{ bytes: references[1], width: 3 }, { bytes: references[0], width: 2 }] })
})

it('rejects missing references and unsupported settings before auth, and never retries a failed job', async () => {
  const { root, job, run, create, generate } = await fixture()
  job.input.assetIds = ['missing']
  await expect(run()).rejects.toThrow('参考图片')
  job.input.assetIds = []
  job.input.model = 'gpt-image-2.5'
  await expect(run()).rejects.toThrow('请求型号')
  expect(create).not.toHaveBeenCalled()
  delete job.input.model
  generate.mockRejectedValueOnce(new transport.CodexImageError('quota', '额度不足'))
  await expect(run()).rejects.toThrow('额度不足')
  expect(generate).toHaveBeenCalledOnce()
  expect(await readdir(root)).toEqual([])
})
