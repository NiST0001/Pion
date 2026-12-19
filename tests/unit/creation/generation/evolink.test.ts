import { readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { mediaRoot } from '../fixtures'
import { copyContents, importAssets } from '../../../../src/main/creation/assets'
import { runGeneration } from '../../../../src/main/creation/generation'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { prepareVisual, providerModels } from '../../../../src/main/creation/providers'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'
import type { Asset, GenerationInput } from '../../../../src/shared/creation'

vi.mock('../../../../src/main/creation/media', () => ({
  describeMedia: async (_root: string, path: string) => path.endsWith('.wav') ? { kind: 'audio', duration: 4 }
    : path.endsWith('.mp4') ? { kind: 'video', duration: 5 } : { kind: 'image' }
}))

const guard = () => {}
const picture: GenerationInput = { provider: 'evolink', kind: 'image', prompt: '河岸', model: 'doubao-seedream-5.5',
  ratio: '3:4', resolution: '1.5k', assetIds: [] }
const clip: GenerationInput = { provider: 'evolink', kind: 'video', prompt: '过桥', model: 'seedance-2.0-reference-to-video',
  ratio: '16:9', resolution: '720p', duration: 5, assetIds: [] }

async function fixture() {
  const root = await mediaRoot('oneiron-evolink-')
  const store = new CreationProjects(join(root, 'profile'))
  let open = await store.create(root, '片场')
  const sources = ['声.wav', '图一.png', '片.mp4', '图二.png'].map(file => join(root, file))
  for (const path of sources) await writeFile(path, path)
  const assets = await importAssets(open, sources)
  const edits = (edits: { op: string; args: Record<string, unknown> }[]) =>
    applyTimelineEdit(open.project, 'timeline.edit', { sequenceId: 'film', edits })
  const call = async (op: string, args: Record<string, unknown>, actor = 'window') => {
    open = await runGeneration(store, open, 'generate.' + op, args, actor, join(root, 'sdk'), guard)
    return open.project
  }
  const request = vi.fn<typeof fetch>()
  vi.stubEnv('EVOLINK_API_KEY', 'fixture-secret')
  vi.stubGlobal('fetch', request)
  onTestFinished(() => { vi.unstubAllGlobals() })
  return { request, sources, assets, call, edits, open, reopen: async () => { open = await store.open(open.project.id) } }
}

it('图像建稿和目录仅读本地，图像比例与分辨率分别发送 size 和 quality，按原任务取回原件', async () => {
  const { call, request, open, reopen } = await fixture()
  const catalog = await providerModels('evolink', 'image', guard)
  expect(catalog.models.map(m => m.model)).toContain(picture.model)
  expect(new Set(catalog.models.map(m => m.mode))).toEqual(new Set(['image']))
  const video = await providerModels('evolink', 'video', guard)
  expect(new Set(video.models.map(m => m.mode))).toEqual(new Set(['t2v', 'i2v', 'm2v', 'video']))
  const { jobs: [draft] } = await call('prepare', { inputs: [picture] }, 'session:1')
  const args = { ids: [draft.id, draft.id] }
  expect(draft).toMatchObject({ status: 'draft', input: { resolution: '1.5K' }, remote: { mode: 't2i' } })
  await expect(call('confirm', args, 'session:1')).rejects.toThrow('窗口')
  expect(request).not.toHaveBeenCalled()
  const id = 'task/123', url = 'https://example.invalid/result?signature=temporary'
  const result = { id, type: 'image', status: 'completed', progress: 100, results: [url] }
  request.mockResolvedValueOnce(Response.json({ id, status: 'pending', progress: 0 }))
    .mockResolvedValueOnce(Response.json({ id, status: 'processing', progress: 35 }))
    .mockResolvedValueOnce(Response.json(result)).mockResolvedValueOnce(Response.json(result))
    .mockResolvedValueOnce(new Response('png', { headers: { 'content-type': 'image/png' } }))
  expect((await call('confirm', args)).jobs[0].remote?.progress).toBe('0')
  await reopen()
  await call('confirm', args)
  expect(request).toHaveBeenCalledOnce()
  const [endpoint, options] = request.mock.calls[0]
  expect(endpoint).toBe('https://api.evolink.ai/v1/images/generations')
  expect(options).toMatchObject({ method: 'POST', headers: { Authorization: 'Bearer fixture-secret' } })
  expect(JSON.parse(String(options!.body))).toEqual({ model: picture.model, prompt: picture.prompt, quality: '1.5K', size: '3:4' })
  expect((await call('status', args)).jobs[0].remote).toEqual({ taskId: id, mode: 't2i', progress: '35' })
  const ready = await call('status', args, 'session:1')
  expect(ready.assets).toHaveLength(4)
  expect(ready.jobs[0].remote).toEqual({ taskId: id, mode: 't2i', progress: '100', ready: 'true' })
  expect(request).toHaveBeenCalledTimes(3)
  const done = await call('confirm', args)
  await call('confirm', args)
  expect(request.mock.calls.slice(1, 4).map(([path]) => path)).toEqual(Array(3).fill('https://api.evolink.ai/v1/tasks/task%2F123'))
  expect(request.mock.calls[4]).toEqual([url])
  expect(request).toHaveBeenCalledTimes(5)
  const asset = done.assets.at(-1)!
  expect(await readFile(join(dirname(open.entry.file), asset.path), 'utf8')).toBe('png')
  expect(done.jobs[0]).toMatchObject({ outputId: asset.id, status: 'done' })
  expect(JSON.stringify(done)).not.toMatch(/temporary|fixture-secret/)
})

it('同一任务重复地址只下载一次，不同地址交付相同图片只入库一次', async () => {
  const { call, request } = await fixture()
  const url = 'https://example.invalid/result'
  const task = { id: 'one', type: 'image', status: 'completed', results: [url, url, url + '?copy'] }
  request.mockResolvedValueOnce(Response.json({ id: task.id }))
    .mockResolvedValueOnce(Response.json(task)).mockResolvedValueOnce(Response.json(task))
    .mockResolvedValueOnce(new Response('same')).mockResolvedValueOnce(new Response('same'))
  const { jobs: [job] } = await call('confirm', { image: picture })
  const args = { ids: [job.id] }
  await call('status', args)
  const done = await call('confirm', args)
  expect(request.mock.calls.slice(3)).toEqual([[url], [url + '?copy']])
  const images = done.assets.filter(a => a.jobId === job.id)
  expect(images).toHaveLength(1)
  expect(done.jobs[0]).toMatchObject({ status: 'done', outputId: images[0].id, remote: { count: '1' } })
  expect(done.jobs[0].outputIds).toBeUndefined()
})

it('Midjourney 参考图进入提示词，多图一次取回、关联同一任务，复制后保留整组', async () => {
  const { call, request, assets, reopen } = await fixture()
  const { jobs: [job] } = await call('prepare', { inputs: [{ ...picture, model: 'mj-v8.2', resolution: undefined,
    quality: 'hd', options: { speed: 'fast' }, assetIds: [assets[1].id, assets[3].id] }] })
  const ids = { ids: [job.id] }
  for (const url of ['first', 'next']) request.mockResolvedValueOnce(Response.json({ success: true, data: { file_url: url } }))
  const results = [1, 2, 3, 4].map(i => 'https://example.invalid/take-' + i)
  const task = { id: 'mj', type: 'image', status: 'completed', results }
  request.mockResolvedValueOnce(Response.json({ id: 'mj' })).mockResolvedValueOnce(Response.json(task))
    .mockResolvedValueOnce(Response.json(task))
  for (const url of results) request.mockResolvedValueOnce(new Response(url, { headers: { 'content-type': 'image/png' } }))
  await call('confirm', ids)
  expect(JSON.parse(String(request.mock.calls[2][1]!.body))).toEqual({
    model: 'mj-v8.2', prompt: 'first next 河岸 --ar 3:4', quality: 'hd', model_params: { speed: 'fast' }
  })
  expect((await call('status', ids)).jobs[0].remote).toMatchObject({ count: '4', ready: 'true' })
  expect(request).toHaveBeenCalledTimes(4)
  await reopen()
  const done = await call('confirm', ids)
  const pictures = done.assets.filter(a => a.jobId === job.id)
  expect(pictures).toHaveLength(4)
  expect(pictures.every(a => a.folderId === 'output:image' && a.folder === '图像/输出')).toBe(true)
  expect(done.jobs[0]).toMatchObject({ outputId: pictures[0].id, outputIds: pictures.map(a => a.id), status: 'done' })
  const copy = copyContents(done)
  expect(copy.assets.filter(a => a.jobId === copy.jobs[0].id)).toHaveLength(4)
  expect(JSON.stringify(done)).not.toContain('example.invalid')
})

it('同服务切换模型退休旧参数，首帧路由跳过短片比例，过期草案在上传前提示', async () => {
  const { open, edits, call, assets, request } = await fixture()
  applyTimelineEdit(open.project, 'sequences.save', { sequence: { id: 'film', fps: 24,
    tracks: [{ id: 'lane', kind: 'video', clips: [] }] } })
  edits([{ op: 'generation.add', args: { trackId: 'lane', id: 'g', provider: 'evolink', duration: 120,
    model: 'wan3.0-image-to-video', ratio: '16:9', resolution: '1080p', seed: 0, generateAudio: false,
    options: { output_format: 'mov' }, director: { prompt: '雨', assetIds: [assets[1].id] } } },
    { op: 'track.set', args: { trackId: 'g', model: 'kling-v4-flash-image-to-video', resolution: '720p' } }])
  const { jobs: [job] } = await call('prepare', { inputs: [{ ...clip, sequenceId: 'film', trackId: 'g' }] })
  expect(job.input.resolution).toBe('720p')
  for (const key of ['options', 'seed', 'generateAudio', 'ratio'] as const) expect(job.input[key]).toBeUndefined()
  job.input.generateAudio = true
  const refused = await call('confirm', { ids: [job.id] })
  expect(refused.jobs[0]).toMatchObject({ status: 'draft', error: expect.stringContaining('音频') })
  expect(request).not.toHaveBeenCalled()
})

it('切换服务清除旧种子，按生成片段帧率、素材类型和用户顺序发送，显式静音保留', async () => {
  const { open, edits, call, assets, sources, request } = await fixture()
  applyTimelineEdit(open.project, 'sequences.save', { sequence: { id: 'film', width: 1920, height: 1080, fps: 30000, fpsDen: 1001,
    tracks: [{ id: 'lane', kind: 'video', clips: [] }] } })
  const order = [2, 3, 0, 1]
  edits([{ op: 'generation.add', args: { trackId: 'lane', id: 'g', duration: 150, provider: 'jimeng-novel', seed: -1, model: 'old' } },
    { op: 'track.set', args: { trackId: 'g', provider: 'evolink', model: clip.model, generateAudio: false, resolution: '720P',
      director: { prompt: '过桥', assetIds: order.map(i => assets[i].id) } } }])
  const { jobs: [job] } = await call('prepare', { inputs: [{ ...clip, sequenceId: 'film', trackId: 'g' }] })
  expect(job.input.seed).toBeUndefined()
  expect(job.input.prompt).toContain('@video1；@image1；@audio1；@image2；过桥')
  for (const i of order) request.mockResolvedValueOnce(Response.json({ success: true, data: { file_url: 'url-' + i } }))
  request.mockResolvedValueOnce(Response.json({ status: 'processing', id: 'movie' }))
  const result = await call('confirm', { ids: [job.id] })
  expect(result.jobs[0].remote).toMatchObject({ taskId: 'movie', mode: 'm2v' })
  for (const [n, i] of order.entries()) {
    const [path, options] = request.mock.calls[n]
    expect(path).toBe('https://files-api.evolink.ai/api/v1/files/upload/stream')
    expect(options).toMatchObject({ method: 'POST', headers: { Authorization: 'Bearer fixture-secret' } })
    expect(await ((options!.body as FormData).get('file') as File).text()).toBe(sources[i])
  }
  const [path, options] = request.mock.calls[4]
  expect(path).toBe('https://api.evolink.ai/v1/videos/generations')
  expect(JSON.parse(String(options!.body))).toEqual({ model: clip.model, prompt: job.input.prompt, aspect_ratio: '16:9',
    duration: 5, quality: '720p', generate_audio: false, image_urls: ['url-3', 'url-1'], video_urls: ['url-2'], audio_urls: ['url-0'] })
})

it('首尾帧与普通参考路由独立，参数冲突在本地说明', () => {
  const images = [{ kind: 'image' }, { kind: 'image' }] as Asset[]
  const sound = { kind: 'audio' } as Asset
  const firstLast = { ...clip, model: 'seedance-2.0-image-to-video' }
  expect(prepareVisual(firstLast, images)).toBe('i2v')
  expect(prepareVisual(clip, images)).toBe('m2v')
  expect(() => prepareVisual(firstLast, [...images, sound])).toThrow('首尾帧')
  expect(() => prepareVisual({ ...clip, model: 'seedance-2.0-text-to-video' }, images)).toThrow('文生视频')
  expect(() => prepareVisual(clip, [sound])).toThrow('参考音频')
  expect(() => prepareVisual({ ...clip, duration: 16 }, images)).toThrow('4–15')
  expect(prepareVisual({ ...clip, model: 'seedance-2.5-reference-to-video', duration: 30 }, images)).toBe('m2v')
  expect(() => prepareVisual({ ...picture, resolution: '4K' }, [])).toThrow('分辨率')
  expect(() => prepareVisual({ ...picture, ratio: '4:1' }, [])).toThrow('比例')
  expect(() => prepareVisual({ ...clip, seed: 0 }, images)).toThrow('种子')
})

it('上传失败保留草案，提交回执丢失则停在原任务，旧画布记录只读', async () => {
  const { open, call, request, assets } = await fixture()
  open.project.jobs.push({ id: 'old', createdAt: 1, status: 'submitted', input: { ...picture, provider: 'dreamina' } })
  const args = { inputs: [{ ...picture, assetIds: [assets[1].id] }] }
  const { jobs: [, job] } = await call('prepare', args)
  const ids = { ids: ['old', job.id] }
  request.mockResolvedValueOnce(new Response(null, { status: 403 }))
  expect((await call('confirm', ids)).jobs[1].status).toBe('draft')
  request.mockResolvedValueOnce(Response.json({ success: true, data: { file_url: 'ref' } }))
    .mockRejectedValueOnce(new Error('fixture-secret'))
  const lost = await call('confirm', ids)
  expect(lost.jobs[1].status).toBe('unknown')
  expect(JSON.parse(String(request.mock.calls[2][1]?.body)).image_urls).toEqual(['ref'])
  expect(JSON.stringify(lost)).not.toContain('fixture-secret')
  await call('confirm', ids)
  const checked = await call('status', ids)
  expect(checked.jobs[0]).toEqual(open.project.jobs[0])
  await expect(call('attach', { id: 'old', path: 'unused.png' })).rejects.toThrow('先查询')
  expect(checked.jobs[1].status).toBe('unknown')
  expect(request).toHaveBeenCalledTimes(3)
})
