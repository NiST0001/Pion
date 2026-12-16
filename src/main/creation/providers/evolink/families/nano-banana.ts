import { image, still } from '../profile'

const ratios = [...still, '1:4', '4:1', '1:8', '8:1']
const thinking = { thinking_level: ['auto', 'min', 'high'] }
const expanded = { thinking_level: ['auto', 'min', 'medium', 'high'] }
const resolutions = ['1K', '2K', '4K']

export const nanoBanana = [
  image('Nano Banana', 'gemini-nano-banana-3', 'Nano Banana 3', 14, {
    ratios, resolutions: [...resolutions, '8K'], options: { ...expanded, background: ['auto', 'transparent', 'opaque'] }
  }),
  image('Nano Banana', 'gemini-nano-banana-2.1', 'Nano Banana 2.1', 14, { ratios, resolutions, options: expanded }),
  image('Nano Banana', 'gemini-3.1-flash-image-preview', 'Nano Banana 2', 14,
    { ratios, resolutions: ['0.5K', ...resolutions], options: thinking }),
  image('Nano Banana', 'gemini-3.1-flash-lite-image', 'Nano Banana 2 Lite', 14, { ratios, resolutions: ['1K'], options: thinking }),
  image('Nano Banana', 'gemini-3-pro-image-preview', 'Nano Banana Pro', 14, { ratios: still, resolutions }),
  image('Nano Banana', 'nano-banana-beta', 'Nano Banana · Beta', 5,
    { ratios: ['auto', '1:1', '2:3', '3:2', '4:3', '3:4', '16:9', '9:16'] })
]
