import { adaptive, extend, hd, image, imageBatch, mediaSeconds, referenceSeconds, refs, sd, seconds, standard, video, videoFormat, type Route } from '../profile'

export const wanImages = [
  image('Wan', 'wan2.5-text-to-image', 'Wan 2.5 · 文生图', 0, {
    sizes: ['768x768', '1024x1024', '1280x1280', '1440x1440', '1280x720', '720x1280', '1536x1024', '1024x1536'],
    options: { ...extend, ...imageBatch(4) }
  }),
  image('Wan', 'wan2.5-image-to-image', 'Wan 2.5 · 图生图', 2, { references: refs(2, 0, 0, 1), options: imageBatch(4) })
]

const wanReference: Route['check'] = (input, assets) => {
  const seconds = mediaSeconds(assets, 'video')
  if (seconds + (input.duration ?? 5) > 30 || seconds > 15 || mediaSeconds(assets, 'audio') > 15) {
    throw new Error('Wan 3.0 参考视频、音频分别至多 15 秒，参考视频加输出至多 30 秒')
  }
}

const wan27Reference: Route['check'] = (input, assets) => {
  const visual = assets.filter(a => a.kind !== 'audio')
  if (visual.length > 5 || assets.length > visual.length * 2) throw new Error('Wan 2.7 最多 5 份图像与视频，每份至多绑定一段声音')
  if (visual.some(a => a.kind === 'video') && (input.duration ?? 5) > 10) throw new Error('Wan 2.7 含参考视频时最长 10 秒')
}

function modern(family: 'Wan' | 'HappyWan', prime: boolean) {
  const happy = family === 'HappyWan'
  const prefix = (happy ? 'happywan-1.0-' : 'wan3.0-') + (prime ? 'prime-' : '')
  const options: Partial<Route> = happy ? { options: videoFormat } : { seedRange: [0, 2147483647] }
  const route = (suffix: string, mode: 't2v' | 'i2v' | 'm2v', more: Partial<Route> = {}) =>
    video(family, prefix + suffix, mode, seconds(2, happy ? 45 : 30), sd, happy ? adaptive : ['adaptive', ...standard],
      { ...options, generateAudio: true, ...more })
  return [route('text-to-video', 't2v'), route('image-to-video', 'i2v', { wire: { images: 'frames' } }),
    route('reference-video', 'm2v', { references: happy ? refs(50, 10, 10, 0) : refs(10, 5, 5, 0),
      wire: { tags: 'english' }, check: happy ? referenceSeconds(45) : wanReference })]
}

const wan27 = { options: extend, seedRange: [1, 2147483647] as [number, number] }
const shots = { shot_type: ['single', 'multi'] }
const wan26: Partial<Route> = {
  options: { ...extend, ...shots }, wire: { soundTrack: 'audio_url' },
  conflicts: shots.shot_type.map(shot => ['shot_type', shot, 'prompt_extend', 'false'])
}
export const happyWan = [false, true].flatMap(prime => modern('HappyWan', prime))
export const wan = [
  ...[false, true].flatMap(prime => modern('Wan', prime)),
  video('Wan', 'wan2.7-text-to-video', 't2v', seconds(2, 15), hd, standard, { ...wan27, references: refs(0, 0, 1, 0) }),
  video('Wan', 'wan2.7-image-to-video', 'i2v', seconds(2, 15), hd, [], {
    ...wan27, wire: { images: 'wanFrames' }, references: { ...refs(2, 0, 1), requireAnyOfTypes: ['image'] }
  }),
  video('Wan', 'wan2.7-reference-video', 'm2v', seconds(2, 15), hd, standard, {
    ...wan27, wire: { tags: 'english' }, check: wan27Reference, references: { ...refs(5, 5, 5, 1, 10), requireAnyOfTypes: ['image', 'video'] }
  }),
  video('Wan', 'wan2.6-text-to-video', 't2v', seconds(2, 15), hd, standard, { ...wan26, references: refs(0, 0, 1, 0) }),
  ...['', '-flash'].flatMap(suffix => [
    video('Wan', 'wan2.6-image-to-video' + suffix, 'i2v', seconds(2, 15), hd, [], {
      ...wan26, generateAudio: !!suffix, references: { ...refs(1, 0, 1), requireAnyOfTypes: ['image'] }
    }),
    video('Wan', 'wan2.6-reference-video' + suffix, 'm2v', seconds(2, 10), hd, standard,
      { generateAudio: !!suffix, references: refs(0, 3), options: shots })
  ]),
  video('Wan', 'wan2.5-text-to-video', 't2v', [5, 10], sd, standard, {
    options: extend, conflicts: [['resolution', '480p', 'ratio', '4:3'], ['resolution', '480p', 'ratio', '3:4']]
  }),
  video('Wan', 'wan2.5-image-to-video', 'i2v', [5, 10], sd, [], { options: extend, references: refs(1) })
]
