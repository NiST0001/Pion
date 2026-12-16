import type { Asset, GenerationInput, VisualModelSpec } from '../../../shared/creation'

export function inheritedRatio(ratios: string[] | undefined, ratio: string) {
  return !ratios || ratios.includes(ratio) ? ratio : ratios.find(r => r === 'adaptive' || r === 'auto')
}

export function checkOptions(input: GenerationInput, spec: VisualModelSpec, assets: Asset[]) {
  const lists = [
    ['ratio', '比例', spec.ratios], ['resolution', '分辨率', spec.resolutions], ['quality', '质量', spec.qualities],
    ['size', '尺寸', spec.sizes], ['effort', '推理档位', spec.efforts]
  ] as const
  for (const [key, title, list] of lists) {
    const value = input[key]
    if (!value) continue
    if (!list && spec.provider === 'jimeng-novel') continue
    const choice = list?.find(v => v.toLowerCase() === value.toLowerCase())
    if (!choice) throw new Error(list?.length ? `该模型支持的${title}：${list.join('、')}` : `该模型无需设置${title}`)
    input[key] = choice
  }
  if (input.generateAudio != null && (spec.generateAudio === false || spec.provider === 'evolink' && !spec.generateAudio)) throw new Error('该模型无需设置同步音频')
  const seed = input.seed
  if (seed != null && spec.provider === 'evolink' && (!spec.seedRange || !Number.isSafeInteger(seed) || seed < spec.seedRange[0] || seed > spec.seedRange[1])) {
    throw new Error(spec.seedRange ? `随机种子范围：${spec.seedRange.join('–')}` : '该模型无需设置随机种子')
  }
  const times = spec.durations
  if (input.duration != null && times?.length && !times.includes(input.duration)) {
    const span = times.every((v, i) => v === times[0] + i) ? `${times[0]}–${times.at(-1)}` : times.join('、')
    throw new Error(`该模型支持 ${span} 秒整数时长`)
  }
  for (const [name, value] of Object.entries(input.options ?? {})) {
    if (!spec.options?.[name]?.includes(value)) throw new Error(`请重新选择 ${spec.model} 的 ${name} 选项`)
  }
  const value = (key: string) => {
    if (key === 'imageCount' || key === 'videoCount') return String(assets.filter(a => a.kind + 'Count' === key).length)
    return String(input.options?.[key] ?? input[key as keyof GenerationInput] ?? '')
  }
  for (const [k, a, other, b] of spec.conflicts ?? []) {
    if (value(k) !== a || value(other) !== b) continue
    if (other === 'videoCount') throw new Error('保留原声需提供参考视频')
    if (other === 'imageCount') throw new Error(`${a} 仅适用于单张首帧图`)
    throw new Error(`${k}=${a} 与 ${other}=${b || '默认'} 无法同时使用`)
  }

  const refs = spec.references
  if (!refs) return
  if (assets.some(asset => !refs.types.some(t => t.mediaType === asset.kind))) {
    if (spec.mode === 't2v') throw new Error('文生视频模型只接受文字，请改选参考视频模型')
    if (spec.mode === 'i2v') throw new Error('请按首尾帧模型支持的类型添加素材')
    throw new Error(`请移除 ${spec.model} 未支持的参考素材类型`)
  }
  if (refs.requireAnyOfTypes && !assets.some(a => refs.requireAnyOfTypes!.includes(a.kind))) {
    if (refs.requireAnyOfTypes.length === 1) throw new Error('请添加参考图')
    throw new Error('参考音频需与图片或视频一起使用')
  }
  if (assets.length < refs.min) throw new Error('请添加参考素材或选择纯文字模型')
  if (refs.max != null && assets.length > refs.max) throw new Error(`参考素材总数最多 ${refs.max} 项`)
  for (const { mediaType, min, max } of refs.types) {
    const count = assets.filter(a => a.kind === mediaType).length
    if (count < min) throw new Error(`该模型的 ${mediaType} 参考素材至少 ${min} 项`)
    if (max != null && count > max) throw new Error(`该模型的 ${mediaType} 参考素材最多 ${max} 项`)
  }
}
