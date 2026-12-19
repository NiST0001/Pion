import { expect, it } from 'vitest'
import { applyEntityEdit, builtinTypes, resolveEntity, resolveGenerationInput } from '../../../../src/main/creation/entities'
import type { Asset, CreationProject, GenerationInput } from '../../../../src/shared/creation'

const asset = (id: string, kind: Asset['kind'] = 'image'): Asset => ({
  id, kind, name: id, path: `assets/${id}`, updatedAt: 1, tags: [], folder: ''
})
function project(): CreationProject {
  return {
    version: 1, id: 'project', name: '短片', revision: 1, updatedAt: 1, types: builtinTypes(),
    assets: [asset('portrait'), asset('winter'), asset('views'), asset('voice', 'audio'), asset('motion', 'video')],
    entities: [], sequences: [], jobs: []
  }
}
const actor = {
  id: 'actor', typeId: 'character', name: '小林', description: '常服', voice: '轻快', coverId: 'portrait',
  values: { 年龄: 20, 外貌: '短发', 三视图: 'views', 声音样本: 'voice' }, assetIds: ['portrait', 'motion'],
  variants: [{ id: 'coat', name: '冬装', description: '白色大衣', voice: '沉稳', values: { 年龄: 30 },
    assetIds: ['winter', 'voice'], coverId: 'winter' }]
}
const coat = { entityId: 'actor', variantId: 'coat' }
const image: GenerationInput = { kind: 'image', provider: 'codex', prompt: '让@小林·冬装穿过雪地，跟拍@小林·冬装。', assetIds: [] }

it('keeps directory links on rename and binds picker tokens to the chosen look despite a namesake', () => {
  const p = project()
  const links = ['image', 'canvas:default']
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, links } })
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, name: '林夏' } })
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, id: 'other' } })
  expect(p.entities[0].links).toEqual(links)
  const input = resolveGenerationInput(p, { ...image, prompt: '让@〔小林·冬装#actor/coat〕出门' })
  expect(input.entities).toEqual([coat])
  expect(input.prompt).toContain('让林夏·冬装出门')
  expect(input.prompt).not.toContain('actor')
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, links: [] } })
  expect(p.entities[0].links).toBeUndefined()
})

it('binds each character to numbered originals alongside manual inputs and reserves the animatic slot', () => {
  const p = project()
  applyEntityEdit(p, 'entities.save', { entity: actor })
  const video: GenerationInput = { provider: 'evolink', kind: 'video', prompt: '@小林 与 @小林·冬装', assetIds: ['views'] }
  const result = resolveGenerationInput(p, video)
  expect(result.assetIds).toEqual(['views', 'portrait', 'motion', 'voice', 'winter'])
  expect(result.prompt).toContain('【角色】小林\n描述：常服')
  expect(result.prompt).toContain('主参考图：@image2；视频：@video1；三视图：@image1；声音样本：@audio1')
  expect(result.prompt).toContain('音色：沉稳\n参考：主参考图：@image3；声音样本：@audio1；三视图：@image1')
  expect(resolveGenerationInput(p, { ...video, mode: 'animatic' }).prompt).toContain('视频：@video2')
})

it('keeps editable project-local templates, generated IDs and per-field variant inheritance', () => {
  const p = project()
  p.types[0].fields.length = 0
  expect(project().types[0].fields.length).toBeGreaterThan(0)
  const fields = [{ name: '天气', kind: 'choice', options: ['雪', '晴'] }, { name: '温度', kind: 'number' }]
  applyEntityEdit(p, 'types.save', { type: { name: '气候', fields } })
  const type = p.types.at(-1)!
  expect(type.id).toBeTruthy()
  applyEntityEdit(p, 'entities.save', { entity: { name: '清晨', typeId: type.id,
    values: { 天气: '雪', 温度: 0 }, variants: [{ name: '午后', values: { 天气: '晴' } }] } })
  const [entity] = p.entities
  const ref = { entityId: entity.id, variantId: entity.variants[0].id }
  expect(ref.entityId).toBeTruthy()
  expect(ref.variantId).toBeTruthy()
  applyEntityEdit(p, 'entities.save', { entity: { ...entity, name: '山谷' } })
  expect(resolveEntity(p, ref)).toEqual({ name: '山谷·午后', values: { 天气: '晴', 温度: 0 }, description: '', assetIds: [] })
  expect(() => applyEntityEdit(p, 'types.save', { type: { ...type, fields: [fields[1]] } })).toThrow('天气')
  expect(() => applyEntityEdit(p, 'entities.save', { entity: { ...entity, values: { 天气: '雨' } } })).toThrow('选项')
  expect(p.entities).toHaveLength(1)
  expect(resolveEntity(p, { entityId: entity.id }).values).toEqual({ 天气: '雪', 温度: 0 })
})

it('expands exact variant references once, freezes the result and respects manually selected media and voice', () => {
  const p = project()
  applyEntityEdit(p, 'entities.save', { entity: actor })
  const auto = resolveGenerationInput(p, image)
  expect(auto).toMatchObject({ entities: [coat], voice: '沉稳', assetIds: ['winter', 'views'] })
  expect(auto.prompt).toContain('让小林·冬装穿过雪地')
  expect(auto.prompt.match(/白色大衣/g)).toHaveLength(1)
  expect(auto.prompt).toContain('年龄：30')
  expect(auto.prompt).toContain('外貌：短发')
  expect(auto.prompt).not.toMatch(/常服|声音样本|views|voice/)
  expect(resolveGenerationInput(p, auto)).toEqual(auto)
  const manual = resolveGenerationInput(p, { ...image, assetIds: ['views', 'views'], voice: '旁白', entities: [coat] })
  expect(manual).toMatchObject({ entities: [coat], voice: '旁白', assetIds: ['views', 'winter'] })
  const look = resolveEntity(p, coat)
  look.values.外貌 = '更改'
  look.assetIds.pop()
  expect(resolveEntity(p, coat)).toMatchObject({ values: { 外貌: '短发' }, assetIds: ['winter', 'voice'] })
  applyEntityEdit(p, 'entities.remove', { id: actor.id })
  expect(auto.prompt).toContain('白色大衣')
  expect(image.assetIds).toEqual([])
})

it('matches the longest name, uses explicit IDs for duplicate names and keeps narration free of stage directions', () => {
  const p = project()
  applyEntityEdit(p, 'entities.save', { entity: actor })
  applyEntityEdit(p, 'entities.save', { entity: { ...actor, id: 'other', voice: '另一人' } })
  applyEntityEdit(p, 'entities.save', { entity: { typeId: 'prop', name: '小林的伞', id: 'umbrella' } })
  expect(() => resolveGenerationInput(p, image)).toThrow('重名')
  expect(resolveGenerationInput(p, { ...image, entities: [coat] }).entities).toEqual([coat])
  expect(resolveGenerationInput(p, { ...image, prompt: '@小林', entities: [coat] })).toMatchObject({
    entities: [coat], assetIds: ['winter', 'views'], voice: '沉稳'
  })
  expect(resolveGenerationInput(p, { ...image, prompt: '@小林的伞，mail@example.org' }).entities).toEqual([{ entityId: 'umbrella' }])
  expect(resolveGenerationInput(p, { kind: 'audio', provider: 'dreamina', mode: 'tts', entities: [coat],
    prompt: '@小林·冬装 下雪了。', assetIds: [] })).toMatchObject({ prompt: '下雪了。', voice: '沉稳', assetIds: [] })
})

it('rejects missing, mistyped and orphaned references without changing the draft on failure', () => {
  const p = project()
  applyEntityEdit(p, 'entities.save', { entity: actor })
  for (const patch of [{ coverId: 'voice' }, { assetIds: ['absent'] }, { values: { 三视图: 'motion' } },
    { typeId: 'gone' }, { variants: [actor.variants[0], actor.variants[0]] }]) {
    expect(() => applyEntityEdit(p, 'entities.save', { entity: { ...actor, ...patch } })).toThrow()
  }
  expect(() => resolveEntity(p, { ...coat, variantId: 'missing' })).toThrow('变体')
  expect(() => resolveGenerationInput(p, { ...image, prompt: '@小林·夏装' })).toThrow('变体')
  expect(() => resolveGenerationInput(p, { ...image, assetIds: ['absent'] })).toThrow('素材')
  expect(() => resolveGenerationInput(p, { ...image, assetIds: ['voice'] })).toThrow('类型')
  p.sequences.push({ id: 'seq', name: '雪景', fps: 25, fpsDen: 1, width: 800, height: 600, sampleRate: 48000, updatedAt: 1,
    tracks: [{ id: 'line', name: '对白', kind: 'aiAudio', clips: [], start: 0, duration: 25,
      cues: [{ id: 'cue', at: 0, text: '下雪了。', entity: coat }] }] })
  expect(() => applyEntityEdit(p, 'entities.remove', { id: actor.id })).toThrow('对白')
  expect(() => applyEntityEdit(p, 'entities.save', { entity: { ...actor, variants: [] } })).toThrow('对白')
  expect(resolveEntity(p, coat).description).toBe('白色大衣')
})
