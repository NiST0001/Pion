import { extend, full, image, imageBatch, panoramic, standard, type Route } from '../profile'

const priority = { prompt_priority: ['standard', 'fast'] }

function seedream(version: string): Route {
  const latest = version === '5.5'
  return image('Seedream', 'doubao-seedream-' + version, 'Seedream ' + version.replace('-', ' '), 10, {
    ratios: full, resolutions: latest ? ['1K', '1.5K', '2K', '3K'] : ['1K', '1.5K', '2K'],
    options: { output_format: ['png', 'jpeg'], ...(version === '5.0-pro' && priority),
      ...(latest && { background: ['auto', 'opaque', 'transparent'] }) },
    ...(latest && { conflicts: [['background', 'transparent', 'output_format', 'jpeg']] })
  })
}

export const images = [
  ...['5.5', '5.0-pro', '5.0-flash'].map(seedream),
  image('Seedream', 'doubao-seedream-4.0', 'Seedream 4.0', 14, {
    ratios: full, resolutions: ['1K', '2K', '4K'], options: { ...imageBatch(15), ...priority }
  }),
  ...['', '-highspeed'].map(suffix => image('MiniMax', 'minimax-h3-image' + suffix, 'MiniMax H3' + (suffix ? ' 高速' : ''), 16, {
    ratios: panoramic, resolutions: ['1K', '2K', '4K'], wire: { resolution: 'resolution' },
    options: { ...extend, ...imageBatch(10), output_format: ['jpeg', 'png', 'webp'] }
  })),
  image('Grok', 'grok-imagine-image-2.0', 'Grok Imagine Image 2.0', 3, {
    ratios: ['auto', ...standard, '3:2', '2:3', '2:1', '1:2', '19.5:9', '9:19.5', '20:9', '9:20'],
    resolutions: ['1K', '2K'], qualities: ['low', 'medium'], options: imageBatch(10), wire: { resolution: 'resolution' }
  }),
  ...['', '-pro'].map(suffix => image('Qwen', 'qwen-image-3.0' + suffix, 'Qwen Image 3.0' + (suffix ? ' Pro' : ''), 3, {
    ratios: full, resolutions: ['1K', '2K'], seedRange: [0, 2147483647], options: { ...extend, ...imageBatch(6) }
  })),
  image('Krea', 'krea-2-turbo', 'Krea 2 Turbo', 0, {
    ratios: [...standard, '5:4', '4:5', '2:3', '3:2', '1:2', '2:1'], resolutions: ['1K', '2K'], seedRange: [0, 1048576]
  }),
  image('Z-Image', 'z-image-turbo', 'Z-Image Turbo', 0, {
    ratios: [...standard, '2:3', '3:2', '1:2', '2:1'], seedRange: [1, 2147483647]
  })
]
