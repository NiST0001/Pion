import { expect, it } from 'vitest'
import { evoModels, videoRatio } from '../../../../src/main/creation/providers/evolink/catalog'
import { evoRequest } from '../../../../src/main/creation/providers/evolink/request'
import { prepareVisual } from '../../../../src/main/creation/providers'
import type { Asset, GenerationInput, MediaKind } from '../../../../src/shared/creation'

function request(model: string, fields: Partial<GenerationInput> = {}, kinds: MediaKind[] = []) {
  const kind = evoModels.image.some(s => s.model === model) ? 'image' : 'video'
  const assets = kinds.map((kind, i) => ({ id: String(i), kind, path: String(i), duration: 3 } as Asset))
  const input: GenerationInput = { kind, model, provider: 'evolink', prompt: '远景', assetIds: assets.map(a => a.id), ...fields }
  prepareVisual(input, assets)
  const { command, references, body } = evoRequest(input, assets, '/')
  expect(command).toBe(`/${kind}s/generations`)
  const urls: Record<string, string[]> = {}
  for (const [index, { name }] of references.entries()) (urls[name] ??= []).push('url' + index)
  return body(urls)
}

it('每条公开路由使用自己的枚举、参考素材和输出类型，目录省去传输细节', () => {
  const ids = new Set<string>()
  for (const kind of ['image', 'video'] as const) for (const spec of evoModels[kind]) {
    expect(ids.has(spec.model)).toBe(false)
    ids.add(spec.model)
    expect(spec).not.toHaveProperty('wire')
    expect(spec).not.toHaveProperty('check')
    expect(spec.family).toBeTruthy()
    const refs = spec.references!
    const materials = refs.min ? [refs.types[0].mediaType as MediaKind] : []
    const result = request(spec.model, { ratio: spec.ratios?.[0], resolution: spec.resolutions?.[0],
      duration: spec.durations?.[0], quality: spec.qualities?.[0], size: spec.sizes?.[0],
      generateAudio: spec.generateAudio ? false : undefined, seed: spec.seedRange?.[0] }, materials)
    expect(result.model).toBe(spec.model)
    expect(result).not.toHaveProperty('options')
    expect(result).not.toHaveProperty(kind === 'image' ? 'aspect_ratio' : 'size')
    expect(() => prepareVisual({ kind: kind === 'image' ? 'video' : 'image', model: spec.model,
      provider: 'evolink', prompt: '测试', assetIds: [] }, [])).toThrow('类型')
  }
})

it('图像家族分开处理像素、分辨率、渲染质量和专属参数', () => {
  expect(request('gpt-image-2.5-flare', { ratio: '16:9', resolution: '4k', quality: 'xhigh',
    options: { background: 'transparent', output_format: 'webp' } })).toEqual({
    model: 'gpt-image-2.5-flare', prompt: '远景', size: '16:9', resolution: '4K', quality: 'xhigh',
    background: 'transparent', output_format: 'webp'
  })
  expect(request('wan2.5-text-to-image', { size: '1280x720', options: { prompt_extend: 'false' } }))
    .toMatchObject({ size: '1280x720', prompt_extend: false })
  expect(request('gemini-nano-banana-3', { resolution: '8K', options: { thinking_level: 'high' } }))
    .toEqual({ model: 'gemini-nano-banana-3', prompt: '远景', quality: '8K', model_params: { thinking_level: 'high' } })
  expect(() => request('gpt-image-2', { quality: 'xhigh' })).toThrow('质量')
  expect(() => request('gpt-image-2', { options: { background: 'transparent', output_format: 'jpeg' } })).toThrow('同时')
  expect(() => request('gemini-3-pro-image-preview', { options: { thinking_level: 'high' } })).toThrow('thinking_level')
  expect(() => request('gemini-3.1-flash-image-preview', { resolution: '8K' })).toThrow('分辨率')
  expect(() => request('mj-v8.2', { quality: 'hd', options: { speed: 'draft' } })).toThrow('同时')
  expect(() => request('mj-v7', { ratio: '16:9', prompt: '城市 --ar 4:3' })).toThrow('比例')
})

it('多图数量按版本映射为整数，单图和仅标准提示优化的版本省去对应选项', () => {
  expect(request('gpt-image-2', { options: { n: '3' } })).toEqual({ model: 'gpt-image-2', prompt: '远景', n: 3 })
  expect(request('doubao-seedream-4.0', { options: { n: '15', prompt_priority: 'fast' } }))
    .toMatchObject({ n: 15, prompt_priority: 'fast' })
  expect(() => request('gpt-image-1.5', { options: { n: '2' } })).toThrow('选项')
  expect(() => request('wan2.5-text-to-image', { options: { n: '5' } })).toThrow('选项')
  expect(() => request('doubao-seedream-5.0-flash', { options: { prompt_priority: 'fast' } })).toThrow('选项')
})

it('Seedance 2.5 仅 480p 接受付费草稿，Wan 2.6 仅在适配模式传镜头结构', () => {
  expect(request('seedance-2.5-text-to-video', { options: { draft: 'true' } }))
    .toEqual({ model: 'seedance-2.5-text-to-video', prompt: '远景', draft: true })
  expect(request('seedance-2.5-image-to-video', { resolution: '480p', options: { draft: 'true' } }, ['image']))
    .toMatchObject({ quality: '480p', draft: true })
  expect(() => request('seedance-2.5-reference-to-video', { resolution: '4k', options: { draft: 'true' } }, ['image'])).toThrow('同时')
  expect(() => request('seedance-2.5-flash-text-to-video', { options: { draft: 'true' } })).toThrow('选项')
  expect(request('wan2.6-reference-video', { options: { shot_type: 'multi' } }, ['video']))
    .toMatchObject({ model_params: { shot_type: 'multi' } })
  expect(() => request('wan2.6-text-to-video', { options: { prompt_extend: 'false', shot_type: 'single' } })).toThrow('同时')
})

it('视频按具体模式选择首尾帧、音频、种子和比例，保留显式关和零', () => {
  const pair: MediaKind[] = ['image', 'image']
  expect(request('wan3.0-image-to-video', { seed: 0, generateAudio: false, duration: 30 }, pair))
    .toEqual({ model: 'wan3.0-image-to-video', prompt: '远景', seed: 0, generate_audio: false,
      duration: 30, image_start: 'url0', image_end: 'url1' })
  expect(request('wan2.7-image-to-video', {}, ['image', 'audio', 'image'])).toMatchObject({
    image_start: 'url0', image_end: 'url2', generation_mode: 'first_last_frame', audio_urls: ['url1'] })
  expect(request('happywan-1.0-prime-reference-video', { duration: 45, prompt: '@video1 和 @image1',
    options: { output_format: 'mov' } }, ['video', 'image'])).toMatchObject({
    prompt: 'Video 1 和 Image 1', duration: 45, video_urls: ['url0'], image_urls: ['url1'], output_format: 'mov' })
  expect(request('kling-v3-image-to-video', { generateAudio: false }, pair)).toEqual({
    model: 'kling-v3-image-to-video', prompt: '远景', sound: 'off', image_start: 'url0', image_end: 'url1'
  })
  expect(request('kling-o3-reference-to-video', { prompt: '@video1' }, ['video']))
    .toMatchObject({ prompt: '<<<video_1>>>', video_url: 'url0' })
  expect(request('kling-v4-reference-to-video', { prompt: '@image1' }, ['image'])).toMatchObject({ prompt: '@image_1' })
  expect(videoRatio('kling-v4-image-to-video', '16:9')).toBeUndefined()
  expect(videoRatio('seedance-2.5-image-to-video', '16:9')).toBe('adaptive')
  expect(() => request('seedance-2.5-image-to-video', { ratio: '16:9' }, pair)).toThrow('比例')
  expect(() => request('seedance-2.5-flash-text-to-video', { resolution: '1080p' })).toThrow('分辨率')
  expect(() => request('kling-v4-text-to-video', { generateAudio: true })).toThrow('音频')
  expect(() => request('kling-v4-text-to-video', { options: { dynamic_range: 'hdr' }, resolution: '720p' })).toThrow('同时')
  expect(() => request('happywan-1.0-text-to-video', { seed: 0 })).toThrow('种子')
  expect(() => request('wan2.7-reference-video', { duration: 11 }, ['video'])).toThrow('10 秒')
  expect(() => request('wan3.0-reference-video', { duration: 30 }, ['video'])).toThrow('30 秒')
  expect(() => request('kling-v4-flash-image-to-video', {}, pair)).toThrow('最多')
  expect(() => request('MiniMax-Hailuo-02', { resolution: '512p' }, pair)).toThrow('单张')
  expect(() => request('MiniMax-Hailuo-02', { resolution: '512p' })).toThrow('单张')
  expect(request('MiniMax-Hailuo-02', { resolution: '512p' }, ['image'])).toMatchObject({ quality: '512p' })
})
