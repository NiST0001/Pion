import { image, imageBatch, panoramic, type Route } from '../profile'

const quality = ['low', 'medium', 'high']
function gpt(version: string): Route {
  return image('GPT Image', 'gpt-image-' + version, 'GPT Image ' + version.replace('-', ' · '), 16, {
    ratios: panoramic, resolutions: ['1K', '2K', '4K'], wire: { resolution: 'resolution' },
    qualities: version === '2' ? quality : [...quality, 'xhigh', 'max'],
    options: { ...imageBatch(10), background: ['opaque', 'transparent'], output_format: ['png', 'jpeg', 'webp'] },
    conflicts: [['background', 'transparent', 'output_format', 'jpeg']]
  })
}

export const gptImages = [
  ...['2.6-flare', '2.6-sunburst', '2.5-flare', '2.5-sunburst', '2'].map(gpt),
  image('GPT Image', 'gpt-image-1.5', 'GPT Image 1.5', 16, { ratios: ['1:1', '2:3', '3:2'], qualities: quality })
]
