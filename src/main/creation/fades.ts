import type { Clip } from '../../shared/creation'

type Fades = Pick<Clip, 'fadeIn' | 'fadeOut' | 'fadeInElapsed' | 'fadeOutTail'>
type Span = { type: 'in' | 'out'; start: number; end: number }

// Keep both ends of each original ramp, even when neither falls in the visible cut.
function spans(clip: Fades & { duration: number }, position = (at: number) => at) {
  const result: Span[] = []
  if (clip.fadeIn) {
    const start = -(clip.fadeInElapsed ?? 0)
    result.push({ type: 'in', start: position(start), end: position(start + clip.fadeIn) })
  }
  if (clip.fadeOut) {
    const end = clip.duration + (clip.fadeOutTail ?? 0)
    // A regular fade-out is capped by the original clip, never by a shorter slice.
    const length = clip.fadeOutTail === undefined ? Math.min(clip.fadeOut, clip.duration) : clip.fadeOut
    result.push({ type: 'out', start: position(end - length), end: position(end) })
  }
  return result
}

export function sliceFades(clip: Fades & { duration: number }, first: number, last: number, position?: (at: number) => number) {
  const out: Fades = {}
  for (const { type, start, end } of spans(clip, position)) {
    if (type === 'in') {
      out.fadeIn = end > first ? end - start : undefined
      out.fadeInElapsed = end > first && first > start ? first - start : undefined
    } else {
      out.fadeOut = start < last ? end - start : undefined
      out.fadeOutTail = start < last && (last < end || start < first) ? end - last : undefined
    }
  }
  return out
}

// FFmpeg takes nonnegative start times. Shift only the two fade filters together,
// leaving the animation, incoming transition and timeline on their own clocks.
export function fadeClock(clip: Clip, position?: (at: number) => number) {
  const ramps = spans(clip, position)
  const shift = -Math.min(0, ...ramps.map(ramp => ramp.start))
  return { shift, ramps: ramps.map(({ type, start, end }) => ({ type, start: start + shift, duration: end - start })) }
}
