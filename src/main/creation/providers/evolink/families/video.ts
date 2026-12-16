import { adaptive, hd, refs, sd, seconds, standard, video, wide, type Route } from '../profile'

function happyHorse(version: string) {
  const id = 'happyhorse-' + version + '-'
  const ratios = [...wide, '4:5', '5:4', '9:21']
  const seedRange: [number, number] = [1, 2147483647]
  return [
    video('HappyHorse', id + 'text-to-video', 't2v', seconds(3, 15), hd, ratios, { seedRange }),
    video('HappyHorse', id + 'image-to-video', 'i2v', seconds(3, 15), hd, [], { seedRange, references: refs(1) }),
    video('HappyHorse', id + 'reference-to-video', 'm2v', seconds(3, 15), hd, ratios, { seedRange, references: refs(9) })
  ]
}

function miniMax(suffix: string) {
  const id = 'minimax-h3' + suffix + '-'
  const sizes = suffix ? ['480p', '768p'] : ['768p', '2k']
  const lengths = seconds(suffix ? 5 : 4, 15)
  const entries = [
    video('MiniMax', id + 'text-to-video', 't2v', lengths, sizes, wide),
    video('MiniMax', id + 'image-to-video', 'i2v', lengths, sizes, [], { wire: { images: 'frames' } })
  ]
  if (suffix !== '-max-turbo') entries.push(video('MiniMax', id + 'reference-to-video', 'm2v', lengths, sizes, adaptive,
    { wire: { tags: 'english' }, references: { ...refs(9, 3, 3, 1, 12), ...(suffix && { requireAnyOfTypes: ['image', 'video'] }) } }))
  return entries
}

const px = [...sd, '2k']
const pix = [...wide, '3:2', '2:3']
const gemini = ['360p', ...hd, '4k']
const screen = ['auto', '16:9', '9:16']
const seedRange: [number, number] = [0, 4294967295]
const grok = ['16:9', '9:16', '1:1', '3:2', '2:3']
const audio = { generateAudio: true }

export const videos: Route[] = [
  ...['1.1', '1.0'].flatMap(happyHorse),
  ...['', '-max', '-max-turbo'].flatMap(miniMax),
  ...['2.3', '2.3-Fast', '02'].map(v => video('Hailuo', 'MiniMax-Hailuo-' + v, v.endsWith('Fast') ? 'i2v' : 'video',
    [6, 10], v === '02' ? ['768p', '1080p', '512p'] : ['768p', '1080p'], [], {
      references: refs(v === '02' ? 2 : 1, 0, 0, v.endsWith('Fast') ? 1 : 0),
      conflicts: [['duration', '10', 'resolution', '1080p'], ['resolution', '512p', 'imageCount', '0'],
        ['resolution', '512p', 'imageCount', '2']]
    })),
  video('PixVerse', 'pixverse-v7-text-to-video', 't2v', seconds(3, 60), px, pix, audio),
  video('PixVerse', 'pixverse-v7-image-to-video', 'i2v', seconds(3, 60), px, [], { ...audio, references: refs(1) }),
  video('PixVerse', 'pixverse-v7-reference-to-video', 'm2v', seconds(3, 60), px, ['auto', ...pix],
    { ...audio, references: { ...refs(30, 5, 5), requireAnyOfTypes: ['image', 'video'] } }),
  video('Magi', 'magi-2-text-to-video', 't2v', seconds(4, 30), ['1080p'], wide, audio),
  video('Magi', 'magi-2-image-to-video', 'i2v', seconds(4, 30), ['1080p'], ['auto', ...standard], audio),
  video('Magi', 'magi-2-reference-to-video', 'm2v', seconds(4, 30), ['1080p'], wide, { ...audio, references: refs(10, 5, 5) }),
  video('Gemini Omni', 'gemini-omni-1.2-flash-text-to-video', 't2v', seconds(3, 15), gemini, screen, { seedRange }),
  video('Gemini Omni', 'gemini-omni-1.2-flash-image-to-video', 'i2v', seconds(3, 15), gemini, screen, { seedRange }),
  video('Gemini Omni', 'gemini-omni-1.2-flash-reference-to-video', 'm2v', seconds(3, 15), gemini, screen,
    { seedRange, references: { ...refs(10, 3), requireAnyOfTypes: ['image'] },
      check(input, assets) {
        if ((input.duration ?? 5) > 10 && assets.filter(a => a.kind === 'video').length > 1) {
          throw new Error('超过 10 秒时最多使用一段参考视频')
        }
      } }),
  ...['', '-fast', '-lite'].map(v => video('Veo', 'veo-3.1' + v + '-generate-preview', 'video', [4, 6, 8],
    v === '-lite' ? hd : [...hd, '4k'], screen, {
      ...audio, seedRange: [1, 4294967295], wire: { generationType: 'veo' }, references: refs(2, 0, 0, 0)
    })),
  video('Grok', 'grok-imagine-video-1.5-preview', 'video', seconds(1, 15), sd, ['auto', ...grok], { references: refs(7, 0, 0, 0) }),
  video('Grok', 'grok-imagine-video-1.5-lite', 'video', seconds(1, 15), sd, ['auto', ...grok, '4:3', '3:4'],
    { references: refs(1, 0, 0, 0) }),
  video('Grok', 'grok-imagine-video-1.0-t2v', 't2v', seconds(1, 15), ['480p', '720p'], [...grok, '4:3', '3:4']),
  video('Grok', 'grok-imagine-video-1.0-i2v', 'i2v', seconds(1, 15), ['480p', '720p'], [...grok, '4:3', '3:4'],
    { references: refs(7) })
]
