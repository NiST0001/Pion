import { adaptive, hd, mediaSeconds, portrait, refs, seconds, video, wide, type Route } from '../profile'

function kling(version: string) {
  const id = 'kling-' + version + '-'
  const preview = version === 'v4.5-preview'
  const v4 = version === 'v4'
  const flash = version === 'v4-flash'
  const turbo = version === 'v3-turbo'
  const omni = version === 'o3'
  const durations = seconds(3, preview ? 45 : v4 ? 30 : flash ? 20 : 15)
  const sizes = preview ? ['480p', '1080p'] : flash ? ['720p'] : turbo ? hd : [...hd, '4k']
  const ratios = preview ? adaptive : v4 || flash ? wide : portrait
  const hdr: Partial<Route> = v4 ? { options: { dynamic_range: ['sdr', 'hdr'] },
    conflicts: [['dynamic_range', 'hdr', 'resolution', '720p'], ['dynamic_range', 'hdr', 'resolution', '']] } : {}
  const base: Partial<Route> = version === 'v3' || omni ? { generateAudio: true, wire: { audio: 'sound' } } : hdr
  const result = [
    video('Kling', id + 'text-to-video', 't2v', durations, sizes, ratios, base),
    video('Kling', id + 'image-to-video', 'i2v', durations, sizes, omni ? portrait : [], {
      ...base, references: refs(flash || turbo ? 1 : 2), wire: { ...base.wire, images: 'frames' }
    })
  ]
  if (v4 || flash || omni) result.push(video('Kling', id + 'reference-to-video', 'm2v', omni ? seconds(3, 10) : durations,
    omni ? hd : sizes, omni ? portrait : adaptive, {
      ...hdr, references: omni ? refs(4, 1) : refs(10, 5),
      wire: omni ? { video: 'video_url', tags: 'omni' } : { tags: 'kling' },
      options: { ...hdr.options, keep_original_sound: ['true', 'false'] },
      conflicts: [...(hdr.conflicts ?? []), ['keep_original_sound', 'true', 'videoCount', '0']],
      check(_, assets) {
        if (!omni && mediaSeconds(assets, 'video') > (flash ? 20 : 30)) throw new Error('参考视频总时长超过当前 Kling 版本上限')
      }
    }))
  return result
}

export const klingModels = [
  ...['v4.5-preview', 'v4', 'v4-flash', 'v3', 'v3-turbo', 'o3'].flatMap(kling),
  video('Kling', 'kling-o1-image-to-video', 'i2v', [5, 10], [], portrait)
]
