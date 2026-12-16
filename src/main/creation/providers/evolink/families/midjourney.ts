import { full, type Route } from '../profile'

// The API takes image URLs in the prompt, not in image_urls. V8 drafts return a batch.
export const midjourney = ['8.2', '8.1', '7'].map((version): Route => ({
  provider: 'evolink', family: 'Midjourney', model: 'mj-v' + version, name: 'Midjourney V' + version, mode: 'image',
  ratios: full.filter(r => r !== 'auto'), wire: { images: 'prompt' },
  references: { min: 0, types: [{ mediaType: 'image', min: 0 }] },
  check(input) {
    if (input.ratio && /(?:^|\s)--(?:ar|aspect)\s/i.test(input.prompt)) {
      throw new Error('请只在一处指定 Midjourney 画面比例：参数区或提示词 --ar')
    }
  },
  ...(version === '7' ? { options: { speed: ['draft', 'fast', 'turbo'] } } : {
    qualities: ['standard', 'hd'], options: { speed: ['fast', 'draft'] },
    conflicts: [['speed', 'draft', 'quality', 'hd']]
  })
}))
