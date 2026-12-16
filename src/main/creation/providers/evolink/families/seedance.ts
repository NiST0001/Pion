import { adaptive, referenceSeconds, refs, seconds, uhd, video, videoFormat, type Route } from '../profile'

function edition(version: string) {
  const id = 'seedance-' + version
  const modern = version.startsWith('2.5')
  const lite = version.includes('-')
  const delivery: Partial<Route> = !modern ? {} : lite ? { options: videoFormat } : {
    options: { ...videoFormat, draft: ['true', 'false'] },
    conflicts: uhd.filter(size => size !== '480p').map(size => ['draft', 'true', 'resolution', size])
  }
  const count = modern ? (lite ? refs(10, 5, 5, 0) : refs(30, 10, 10))
    : { ...refs(9, 3, 3), requireAnyOfTypes: ['image', 'video'] }
  const route = (suffix: string, mode: 'i2v' | 't2v' | 'm2v', ratios: string[], references?: Route['references']) =>
    video('Seedance', id + '-' + suffix, mode, seconds(4, modern ? 30 : 15), lite ? ['480p', '720p'] : uhd, ratios,
      { ...delivery, generateAudio: true, ...(references && { references, check: referenceSeconds(modern ? 30 : 15) }) })
  return [route('text-to-video', 't2v', adaptive), route('image-to-video', 'i2v', modern ? ['adaptive'] : adaptive),
    route('reference-to-video', 'm2v', adaptive, count)]
}

export const seedance = ['2.5', '2.5-flash', '2.0', '2.0-fast', '2.0-mini'].flatMap(edition)
