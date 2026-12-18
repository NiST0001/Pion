import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { mediaRoot } from '../fixtures'
import { jimengArgs, jimengCapabilities, jimengModels, runJimeng } from '../../../../src/main/creation/providers/jimeng'
import { prepareVisual } from '../../../../src/main/creation/providers'
import type { GenerationJob, OpenProject } from '../../../../src/shared/creation'

const guard = () => {}
const reply = (data: unknown, status = 'success') => ({
  exitCode: 0, stdout: JSON.stringify({ status, data, context: { teamId: 0 } })
})

async function fixture() {
  const root = await mediaRoot('oneiron-jimeng-')
  const entry = { id: 'p', file: join(root, '片场.oneironproj'), name: '片场', openedAt: 0 }
  const assets = (['image', 'audio', 'video', 'image'] as const).map((kind, i) => ({
    id: String(i), kind, name: kind, path: ['尾帧.png', '配音.wav', '预演.mp4', '第一 张.jpg'][i], tags: [], folder: '', updatedAt: 0
  }))
  const open: OpenProject = { entry, project: { ...entry, version: 1, revision: 1, updatedAt: 0,
    assets, types: [], entities: [], sequences: [], jobs: [] } }
  const job: GenerationJob = { id: 'j', status: 'draft', createdAt: 0,
    input: { provider: 'jimeng-novel', kind: 'image', model: 'image-key', ratio: '3:2', resolution: '2K',
      prompt: '风起\n回头', effort: 'high', assetIds: ['3', '0'] } }
  return { root, open, job }
}

it('即梦返回混合目录时按输出类型筛选，保留原始模型 ID，版本检查只读本机', async () => {
  const run = vi.fn().mockResolvedValueOnce(reply({ version: '1.0.16' }))
    .mockResolvedValue(reply({ models: [
      { modelId: 'Mixed_Case', name: '图生视频', kind: 'video' },
      { modelId: 'still', name: '图像', kind: 'image' },
      { modelId: 'music', name: '音乐', kind: 'audio' },
      { modelId: 'unknown', name: '未分类' }
    ] }))
  expect(await jimengCapabilities(run)).toMatchObject({ version: '1.0.16', available: true })
  expect(await jimengModels('video', guard, run)).toEqual([
    { provider: 'jimeng-novel', model: 'Mixed_Case', name: '图生视频', mode: 'video' }
  ])
  expect(await jimengModels('image', guard, run)).toEqual([
    { provider: 'jimeng-novel', model: 'still', name: '图像', mode: 'image' }
  ])
  expect(run.mock.calls.map(([args]) => args)).toEqual([
    ['version', '--json', '--full'], ['model', 'list', '--type', 'video', '--json', '--full'],
    ['model', 'list', '--type', 'image', '--json', '--full']
  ])
})

it('即梦图像详情采用 type、网页选项和默认组合，比例代码只用于关联', async () => {
  const run = vi.fn().mockResolvedValue(reply({ modelId: 'still', type: 'image', ratios: ['16:9'], resolutions: ['2K', '3K'],
    ratioOptional: true, parameterConfig: {
      default_combination: { ratio: '2', resolution: '2K' },
      dimensions: [
        { key: 'ratio', label: '画幅比例', option_list: [{ value: '0', label: '原始比例' }, { value: '2', label: '16:9' }] },
        { key: 'resolution', label: '清晰度', option_list: [{ value: '2K', label: '2K' }, { value: '3K', label: '3K' }] },
        { key: 'effort', default_value: 'medium', option_list: [{ value: 'medium', label: '中等' }, { value: 'high', label: '高', disabled: true }] }
      ],
      available_combinations: [{ ratio: '0', resolution: '2K' }, { ratio: '2', resolution: '2K' }, { ratio: '2', resolution: '3K' }]
        .map(option_values => ({ option_values }))
    } }))
  expect(await jimengModels('image', guard, run, 'still')).toMatchObject([{
    ratios: ['', '16:9'], efforts: ['medium'], defaults: { ratio: '16:9', resolution: '2K', effort: 'medium' },
    labels: { 'ratio:': '原始比例', 'effort:medium': '中等', resolution: '清晰度' },
    conflicts: [['ratio', '', 'resolution', '3K']]
  }])
})

it('按当前即梦模型读取独立规格，按实际档位建稿，保留手填 ID', async () => {
  const run = vi.fn().mockResolvedValue(reply({ modelId: 'video-key', name: '样片', kind: 'video',
    ratios: ['16:9'], resolutions: ['480p'], durations: { min: 4, max: 6 }, supportsGenerateAudio: false }))
  const [spec] = await jimengModels('video', guard, run, 'video-key')
  expect(run.mock.calls[0][0]).toEqual(['model', 'describe', '--model-id', 'video-key', '--json', '--full'])
  expect(spec.durations).toEqual([4, 5, 6])
  const input = { provider: 'jimeng-novel', kind: 'video', model: spec.model, prompt: '风' } as const
  expect(() => prepareVisual({ ...input, assetIds: [], resolution: '1080p' }, [], spec)).toThrow('分辨率')
  expect(() => prepareVisual({ ...input, assetIds: [], generateAudio: true }, [], spec)).toThrow('音频')
  expect(prepareVisual({ ...input, assetIds: [], model: 'manual', duration: 7 }, [], spec)).toBe('t2v')
})

it('直出图像保留多行描述、档位和参考图顺序，提交一次，按原空间查询并单独取回', async () => {
  const { open, job, root } = await fixture()
  const run = vi.fn(async (args: string[]) => {
    if (args[0] === 'generate-image') return reply({ thread_id: 'th', run_id: 'r', submissionStatus: 'submitted' })
    if (args.includes('--out')) await writeFile(join(args[args.indexOf('--out') + 1], 'output.png'), 'fixture')
    return reply({ thread_id: 'th', run_id: 'r', completed: true })
  })
  const submitted = await runJimeng(open, job, 'confirm', guard, run)
  expect(run.mock.calls[0][0]).toEqual(['generate-image', '--no-canvas', '--model', 'image-key',
    '--prompt', '风起\n回头', '--ratio', '3:2', '--resolution', '2K', '--effort', 'high',
    '--image', join(root, '第一 张.jpg'), '--image', join(root, '尾帧.png'), '--json', '--full'])
  expect(submitted).toMatchObject({ status: 'submitted', remote: { threadId: 'th', runId: 'r', teamId: '0' } })
  const current = { ...job, ...submitted }
  const running = await runJimeng(open, current, 'status', guard, async () => reply({ completed: false }, 'running'))
  expect(running.remote?.ready).toBeUndefined()
  const sample = (progress: unknown) => runJimeng(open, current, 'status', guard, async () => reply({ completed: false, progress }, 'running'))
  expect((await sample('43%')).remote?.progress).toBe('43')
  expect((await sample(0)).remote?.progress).toBe('0')
  expect((await sample(101)).remote?.progress).toBeUndefined()
  const ready = await runJimeng(open, current, 'status', guard, run)
  const query = ['query-result', '--no-canvas', '--thread-id', 'th', '--run-id', 'r', '--team-id', '0']
  expect(run.mock.calls[1][0]).toEqual([...query, '--json', '--full'])
  expect(ready.remote?.ready).toBe('true')
  expect(ready.file).toBeUndefined()
  const result = await runJimeng(open, { ...job, ...ready }, 'confirm', guard, run)
  expect(run.mock.calls[2][0]).toEqual([...query, '--out', expect.any(String), '--json', '--full'])
  expect(await readFile(result.file!, 'utf8')).toBe('fixture')
  const batch = await runJimeng(open, { ...job, ...ready }, 'confirm', guard, async args => {
    const out = args[args.indexOf('--out') + 1]
    for (const name of ['10.png', '2.png', 'receipt.json']) await writeFile(join(out, name), 'fixture')
    return reply({ completed: true })
  })
  expect(batch.files).toEqual([expect.stringMatching(/2\.png$/), expect.stringMatching(/10\.png$/)])
})

it('视频参考参数、同步开关和种子保留类型及显式零值', async () => {
  const { open, job, root } = await fixture()
  job.input = { provider: 'jimeng-novel', kind: 'video', model: 'video-key', prompt: '回头', duration: 5, ratio: '16:9',
    resolution: '720p', seed: 0, generateAudio: false, assetIds: ['2', '3', '1', '0'] }
  const args = jimengArgs(open, job)
  expect(args).toEqual(['generate-video', '--no-canvas', '--model', 'video-key', '--prompt', '回头',
    '--ratio', '16:9', '--resolution', '720p', '--duration', '5', '--seed', '0', '--generate-audio=false',
    '--video', join(root, '预演.mp4'), '--image', join(root, '第一 张.jpg'), '--audio', join(root, '配音.wav'),
    '--image', join(root, '尾帧.png')])
  job.input.seed = -1
  delete job.input.generateAudio
  expect(jimengArgs(open, job)).toContain('-1')
  expect(jimengArgs(open, job).join(' ')).not.toContain('--generate-audio')
  expect(() => prepareVisual({ ...job.input, duration: 5.25 }, [])).toThrow('整数秒')
})

it('丢失回执后只核对原编号；缺号、错号和明确失败各自保留事实', async () => {
  const { open, job } = await fixture()
  const run = vi.fn().mockResolvedValueOnce({ exitCode: 0, stdout: '' })
  const lost = await runJimeng(open, job, 'confirm', guard, run)
  expect(lost.status).toBe('unknown')
  expect((await runJimeng(open, { ...job, ...lost }, 'status', guard, run)).status).toBe('unknown')
  expect(run).toHaveBeenCalledOnce()
  const active: GenerationJob = { ...job, status: 'submitted', remote: { threadId: 't', runId: 'a' } }
  run.mockResolvedValueOnce(reply({ run_id: 'b', completed: true })).mockResolvedValueOnce(reply({ status: 'failed', completed: true }))
  expect((await runJimeng(open, active, 'status', guard, run)).error).toContain('编号')
  expect((await runJimeng(open, active, 'status', guard, run)).status).toBe('failed')
})
