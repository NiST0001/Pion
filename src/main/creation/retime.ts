import type { Clip, Sequence } from '../../shared/creation'

type Timing = Pick<Clip, 'start' | 'duration' | 'offset' | 'speed' | 'speedKeys'>
type Span = { at: number; duration: number; speed: number; from: number; to: number }

// The MPEG-TS demuxer rebases to the first *selected* stream. Connect the
// remaining lanes to empty sinks for a common origin across isolated decodes.
export function clockPins(path: string, index: number, video: boolean, audioStreams: number) {
  const pins = new Map<string, string>()
  if (/\.(?:ts|mts|m2ts)$/i.test(path)) {
    if (video) pins.set(`${index}:V:0`, 'trim=end_frame=0,nullsink')
    for (let i = 0; i < audioStreams; i++) pins.set(`${index}:a:${i}`, 'atrim=end_sample=0,anullsink')
  }
  return pins
}

// Decimal rates can leave an edge a few ulps below zero or across an integer cut.
function boundary(at: number) {
  const whole = Math.round(at)
  return Math.abs(at - whole) <= 1e-9 ? whole || 0 : at
}

// Integrate signed speeds first, then pin the lowest source boundary to offset.
// A turn can revisit the same source frames. Keep subframes until sampling.
function integrate(clip: Pick<Timing, 'speed' | 'speedKeys'>, duration: number, available?: number) {
  const segments: Span[] = []
  let at = 0, speed = clip.speed ?? 1, from = 0, low = 0, high = 0
  function advance(end: number) {
    if (!Number.isFinite(speed) || !speed) throw new Error('片段倍速须为非零数值，负值表示倒放')
    if (available !== undefined) {
      // Without an explicit out-point, stop at the last whole tick that fits all turns.
      const used = speed > 0 ? from - low : high - from
      end = Math.min(end, at + Math.floor(boundary((available - used) / Math.abs(speed))))
    }
    if (end <= at) return
    const duration = end - at, to = from + duration * speed
    segments.push({ at, duration, speed, from, to })
    low = Math.min(low, to)
    high = Math.max(high, to)
    from = to
    at = end
  }
  for (const key of (clip.speedKeys ?? []).toSorted((a, b) => a.at - b.at)) {
    if (!Number.isSafeInteger(key.at) || key.at < 0) throw new Error('变速点须为片段内的整数帧')
    if (key.at >= duration) break
    advance(key.at)
    if (at < key.at) break
    speed = key.speed
  }
  advance(duration)
  return { segments, low, high, duration: at }
}

export function retimeDuration(available: number, rates: Pick<Timing, 'speed' | 'speedKeys'>) {
  return integrate(rates, Infinity, available).duration
}

export function retimePlan(clip: Timing) {
  const { segments, low, high } = integrate(clip, clip.duration)
  for (const seg of segments) {
    seg.from = boundary(clip.offset + (seg.from - low))
    seg.to = boundary(clip.offset + (seg.to - low))
  }
  return { segments, sourceEnd: boundary(clip.offset + (high - low)) }
}

/** `local` is the new head relative to the old one. Extend with the edge speed. */
export function retimeRange(clip: Timing, local: number, duration: number): Timing {
  if (!Number.isSafeInteger(duration) || duration < 1) throw new Error('片段时长须为大于等于 1 的整数帧')
  if (clip.speed === undefined && !clip.speedKeys?.length) return { start: clip.start + local, duration, offset: clip.offset + local }
  const { segments } = retimePlan(clip)
  const head = segments.findLast(s => s.at <= local) ?? segments[0]
  const keys = segments.filter(s => s.at > Math.max(0, local) && s.at < local + duration)
    .map(s => ({ at: s.at - local, speed: s.speed }))
  const range = { start: clip.start + local, duration, offset: 0,
    speed: head.speed === 1 ? undefined : head.speed, speedKeys: keys.length ? keys : undefined }
  // Slicing a reverse or mixed-direction span can move its minimum away from the head.
  range.offset = boundary(head.from + (local - head.at) * head.speed - retimePlan(range).segments[0].from)
  return range
}

// Curves run on the edit clock. A still, slow or reversed clip can change its
// media in-point by a different amount than the timeline cut.
export function animationClock(clip: Clip, offset: number, local: number, ratio = 1): Pick<Clip, 'animationShift'> {
  if (!clip.animation && !clip.effects?.some(effect => effect.keys?.length)) return {}
  const head = (clip.offset + (clip.animationShift ?? 0)) * ratio + local
  return { animationShift: boundary(head - offset) || undefined }
}

// Forward playback samples the left edge, reverse playback just inside the right edge.
export function sourceFrame(clip: Timing, local: number): number {
  const seg = retimePlan(clip).segments.findLast(s => s.at <= local)!
  const at = boundary(seg.from + (local - seg.at) * seg.speed)
  return seg.speed < 0 ? Math.ceil(at) - 1 : Math.floor(at)
}

// One resample, then branches per speed interval. The caller applies its effects,
// fades and timeline placement once, after the joined clip-local stream.
function join(parts: string[], kind: 'v' | 'a', index: number) {
  if (parts.length === 1) return parts[0]
  const label = (i: number, side: string) => `[rt${kind}${index}_${side}${i}]`
  const pads = (side: string) => parts.map((_, i) => label(i, side)).join('')
  const video = kind === 'v'
  return [`${video ? 'split' : 'asplit'}=${parts.length}${pads('in')}`,
    ...parts.map((part, i) => `${label(i, 'in')}${part}${label(i, 'out')}`),
    `${pads('out')}concat=n=${parts.length}:${video ? 'v=1:a=0' : 'v=0:a=1'}`].join(';')
}

export function videoRetime(seq: Pick<Sequence, 'fps' | 'fpsDen'>, clip: Timing, index: number, local?: number): string[] {
  const rate = `${seq.fps}/${seq.fpsDen}`
  // Keep the demuxer's common origin. When audio leads, hold the first picture until its PTS.
  const filters = [`fps=${rate}:start_time=0`]
  const trim = (a: number, b: number) => `trim=start_frame=${a}:end_frame=${b}`
  if (local !== undefined) {
    const frame = sourceFrame(clip, local)
    return [...filters, trim(frame, frame + 1), 'setpts=N']
  }
  const parts = retimePlan(clip).segments.map(({ from, to, speed, duration }) => {
    const lo = Math.floor(Math.min(from, to)), hi = Math.ceil(Math.max(from, to))
    const chain = [trim(lo, hi)]
    if (speed < 0) chain.push('reverse')
    const phase = speed < 0 ? hi - from : from - lo
    if (Math.abs(speed) !== 1 || phase) {
      // Timestamp each source frame at the first output tick that uses it. A terminal
      // clone supplies the last tick boundary even for a one-frame slow-motion hold.
      chain.push('tpad=stop_mode=clone:stop=1', `setpts='max(0,ceil((N-${phase}-1e-9)/${Math.abs(speed)}))'`,
        `fps=${rate}:start_time=0`, `trim=end_frame=${duration}`)
    }
    return [...chain, 'setpts=N'].join(',')
  })
  filters.push(join(parts, 'v', index))
  if (parts.length > 1) filters.push(`settb=${seq.fpsDen}/${seq.fps}`, 'setpts=N')
  return filters
}

// Keep each pitch-preserving WSOLA stage in [0.5, 2]; larger factors skip samples.
function tempo(speed: number) {
  const filters = []
  while (speed > 2) { filters.push('atempo=2'); speed /= 2 }
  while (speed < 0.5) { filters.push('atempo=0.5'); speed *= 2 }
  if (speed !== 1) filters.push(`atempo=${speed}`)
  return filters
}

export function audioRetime(seq: Pick<Sequence, 'fps' | 'fpsDen' | 'sampleRate'>, clip: Timing, index: number): string[] {
  const sample = (frame: number) => Math.round(frame * seq.sampleRate * seq.fpsDen / seq.fps)
  const parts = retimePlan(clip).segments.map(({ at, duration, from, to, speed }) => {
    const count = sample(clip.start + at + duration) - sample(clip.start + at)
    const first = sample(Math.min(from, to)), end = sample(Math.max(from, to))
    const chain = [`atrim=start_sample=${first}:end_sample=${end}`]
    if (speed < 0) chain.push('areverse')
    chain.push('asetpts=N/SR/TB')
    // Flush WSOLA's final overlap from this interval's own tail. Otherwise even a
    // multi-frame slow cut can end in a gap of several thousand silent samples.
    const rate = Math.abs(speed), overlap = Math.ceil(seq.sampleRate / 12)
    const size = Math.min(end - first, overlap)
    if (rate !== 1 && size > 0) {
      const loops = Math.ceil(overlap * Math.max(1, rate) / size)
      chain.push(`aloop=loop=${loops}:size=${size}:start=${end - first - size}`)
    }
    chain.push(...tempo(rate), `apad=whole_len=${count}`, `atrim=end_sample=${count}`)
    return chain.join(',')
  })
  // atrim counts decoded samples, not timestamps. Pad late starts or drop preroll
  // before splitting, including offsets below swresample's default 1 ms tolerance.
  return [`aresample=${seq.sampleRate}:first_pts=0:min_comp=0`, 'aformat=sample_fmts=fltp:channel_layouts=stereo',
    join(parts, 'a', index), 'asetpts=N/SR/TB']
}
