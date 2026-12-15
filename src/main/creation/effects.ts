import type { Clip, EffectKey, Sequence } from '../../shared/creation'
import { framesToSeconds } from './timeline'

type Property = keyof NonNullable<Clip['animation']>

function numeric(value: number): number {
  if (!Number.isFinite(value)) throw new Error('片段动画与效果参数须为数值')
  return value
}

export function animated(clip: Clip, property: Property, clock: number | string, position?: (frame: number) => number): number | string {
  const keys = clip.animation?.[property]
  if (!keys?.length) return numeric(clip[property] ?? (property === 'x' || property === 'y' || property === 'rotation' ? 0 : 1))
  return curve(clip, keys, clock, position)
}

// Coordinates use sequence pixels; scale is relative to the fitted source.
export function mapAnimation(keys: NonNullable<Clip['animation']>, ratio: number, fit = 1, scale = 1) {
  return Object.fromEntries(Object.entries(keys).map(([name, points]) => {
    const factor = name === 'x' || name === 'y' ? fit : name === 'scale' ? scale : 1
    return [name, points.map(p => ({ ...p, at: Math.round(p.at * ratio), value: p.value * factor }))]
  }))
}

// Convert source-frame keys to the filter's clip-local clock. An outgoing key owns
// the easing up to the next key; hold the endpoint values outside the keyed range.
function curve(clip: Clip, keys: EffectKey[], clock: number | string, position = (frame: number) => frame): number | string {
  const offset = clip.offset + (clip.animationShift ?? 0)
  const points = keys.map(({ at, value, ease }) => {
    if (!Number.isSafeInteger(at) || at < 0) throw new Error('动画位置须为非负整数帧')
    return { at: position(at - offset), value: numeric(value), ease }
  }).sort((a, b) => a.at - b.at).filter((p, i, all) => p.at !== all[i + 1]?.at)
  if (points.length === 1) return points[0].value

  // A balanced expression keeps evaluation logarithmic, including per-sample audio.
  function interval(lo: number, hi: number): number | string {
    if (lo < hi) {
      const mid = Math.floor((lo + hi) / 2)
      return `if(lt(${clock},${points[mid].at}),${interval(lo, mid)},${interval(mid + 1, hi)})`
    }
    const a = points[lo - 1], b = points[lo]
    if (!a) return b.value
    if (!b || a.ease === 'hold') return a.value
    const u = `((${clock}-(${a.at}))/${b.at - a.at})`
    const amount = a.ease === 'smooth' ? `${u}*${u}*(3-2*${u})` : u
    return `lerp(${a.value},${b.value},${amount})`
  }
  // Only emit segments touched by this cut, or the single segment under the preview cursor.
  const segment = (time: number) => points.findLastIndex(p => p.at <= time) + 1
  if (typeof clock === 'number') {
    const i = segment(clock)
    return interval(i, i)
  }
  return interval(segment(0), segment(position(clip.duration) - 1))
}

function checkUnit(value: number): void {
  if (numeric(value) < 0 || value > 1) throw new Error('蒙版与抠像参数范围为 0–1')
}

// Points are relative to the whole fitted source, independent of the stored box/ellipse.
// FFmpeg's geq scratch registers are local to this channel and pixel evaluation.
function polygonCoverage({ points, feather = 0 }: NonNullable<Clip['mask']>): string {
  if (!points || points.length < 3) throw new Error('路径蒙版至少需要三个顶点')
  const crossings: string[] = [], distances: string[] = []
  for (const p of points) { checkUnit(p.x); checkUnit(p.y) }
  for (let i = 0; i < points.length; i++) {
    let a = points[i], b = points[(i + 1) % points.length]
    if (a.y > b.y) [a, b] = [b, a]
    const dx = b.x - a.x, dy = b.y - a.y
    // Even-odd fill. A scanline through a shared endpoint counts just the outgoing edge.
    if (dy) crossings.push(`gte(ld(1),${a.y})*lt(ld(1),${b.y})*lt(ld(0),${a.x}+(ld(1)-${a.y})*${dx / dy})`)
    if (!feather || (!dx && !dy)) continue
    // Project onto each finite edge in pixel space for a uniform feather on non-square clips.
    distances.push(`st(3,(ld(0)-${a.x})*W);st(4,(ld(1)-${a.y})*H);st(5,${dx}*W);st(6,${dy}*H);`
      + 'st(7,clip((ld(3)*ld(5)+ld(4)*ld(6))/(ld(5)^2+ld(6)^2),0,1));'
      + 'st(2,min(ld(2),hypot(ld(3)-ld(7)*ld(5),ld(4)-ld(7)*ld(6))))')
  }
  if (!crossings.length) return '0'
  const inside = `mod(${crossings.join('+')},2)`
  const amount = feather ? `if(${inside},(st(2,min(W,H));${distances.join(';')};min(1,ld(2)/(${feather / 2}*min(W,H)))),0)` : inside
  return `(st(0,(X+0.5)/W);st(1,(Y+0.5)/H);${amount})`
}

// Clip-local mattes use pixel centres in the fitted image, before its rotation and offset.
function maskCoverage(mask: NonNullable<Clip['mask']>): string {
  const { shape, x, y, width, height, feather = 0, invert } = mask
  checkUnit(feather)
  if (shape === 'polygon') {
    const coverage = polygonCoverage(mask)
    return invert ? `(1-${coverage})` : coverage
  }
  if (shape !== 'box' && shape !== 'ellipse') throw new Error('请选择矩形、椭圆或路径蒙版')
  for (const value of [x, y, width, height]) checkUnit(value)
  if (!width || !height) return invert ? '1' : '0'
  const dx = `(2*((X+0.5)/W-${x})/${width}-1)`
  const dy = `(2*((Y+0.5)/H-${y})/${height}-1)`
  const radius = shape === 'box' ? `max(abs(${dx}),abs(${dy}))` : `hypot(${dx},${dy})`
  const coverage = feather ? `clip((1-${radius})/${feather},0,1)` : `lte(${radius},1)`
  return invert ? `(1-${coverage})` : coverage
}

function keyCoverage(key: NonNullable<Clip['key']>): string {
  const { color, similarity, blend } = key
  if (typeof color !== 'string' || !/^#[\da-f]{6}$/i.test(color)) throw new Error('抠像颜色请用 #RRGGBB')
  checkUnit(similarity); checkUnit(blend)
  const rgb = parseInt(color.slice(1), 16)
  const squared = `(r(X,Y)-${rgb >> 16})^2+(g(X,Y)-${rgb >> 8 & 255})^2+(b(X,Y)-${rgb & 255})^2`
  const distance = `sqrt((${squared})/(3*255*255))`
  return blend ? `clip((${distance}-${similarity})/${blend},0,1)` : `gt(${distance},${similarity})`
}

function masterCurve(text: string): string {
  const points = text.trim().split(/\s+/)
  let previous = -1
  const coordinates = points.map(point => {
    const [a, b, extra] = point.split('/')
    const x = Number(a), y = Number(b)
    // FFmpeg indexes the curve by the input's 8-bit component value.
    const index = Math.floor(x * 255)
    if (!a || !b || extra !== undefined || !(x >= 0 && x <= 1 && y >= 0 && y <= 1) || index <= previous || points.length < 2) {
      throw new Error('调色曲线请按输入递增填写 0–1 控制点，例如 0/0 0.5/0.6 1/1')
    }
    previous = index
    return `${x}/${y}`
  })
  return `curves=master='${coordinates.join(' ')}'`
}

// All three channels use the same source luma. Interpolate adjacent wheel offsets
// between black, middle grey and white, without moving the source alpha or the key.
function wheelChannels(grade: NonNullable<Clip['grade']>): string[] | undefined {
  const neutral = [0, 0, 0]
  const { shadows = neutral, midtones = neutral, highlights = neutral } = grade
  const offsets = [shadows, midtones, highlights]
  if (offsets.some(v => !Array.isArray(v) || v.length !== 3 || v.some(n => Math.abs(numeric(n)) > 1))) {
    throw new Error('色轮请填写三个 −1 至 1 的 RGB 偏移量')
  }
  if (offsets.every(v => v.every(n => n === 0))) return
  const luma = '(0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y))/127.5'
  return ['r', 'g', 'b'].map((channel, i) => {
    const shift = `if(lt(ld(0),1),lerp(${shadows[i]},${midtones[i]},ld(0)),lerp(${midtones[i]},${highlights[i]},ld(0)-1))`
    return `st(0,${luma});round(clip(${channel}(X,Y)+255*${shift},0,255))`
  })
}

function gradeFilters(grade: NonNullable<Clip['grade']>): string[] {
  const { lift = 0, gamma = 1, gain = 1, temperature = 0, tint = 0, curve } = grade
  for (const value of [lift, gamma, gain, temperature, tint]) numeric(value)
  if (gamma <= 0 || gain < 0) throw new Error('伽马须大于 0，增益须大于等于 0')
  if ([lift, temperature, tint].some(n => Math.abs(n) > 1)) throw new Error('黑位、色温和色调范围为 -1 至 1')
  const filters: string[] = []
  if (lift || gamma !== 1 || gain !== 1 || temperature || tint) {
    // One RGB lookup table: lift sets black, gain sets white. Warmth shifts red vs blue,
    // positive tint shifts magenta vs green. Gamma acts on the balanced signal.
    const channel = (shift: number) => `'round(maxval*pow(clip(lerp(${lift},${gain}*${1 + shift / 2},val/maxval),0,1),1/${gamma}))'`
    filters.push(`lutrgb=r=${channel(temperature + tint)}:g=${channel(-tint)}:b=${channel(tint - temperature)}`)
  }
  if (curve?.trim()) filters.push(masterCurve(curve))
  return filters
}

function active<T extends object>(effect: T | undefined): effect is T {
  return !!effect && !('enabled' in effect && effect.enabled === false)
}

// An explicit elapsed (including zero) marks a slice whose original span is already known.
// Quantize both ends on the destination timeline before cutting the visible interval.
export function entrance(clip: Pick<Clip, 'transition' | 'duration'>, position = (frame: number) => frame, first = 0) {
  const { transition } = clip
  if (!transition) return
  const { duration, elapsed } = transition
  if (active(transition) && (!Number.isSafeInteger(duration) || duration < 1)) throw new Error('转场时长须为正整数帧')
  const start = position(-(elapsed ?? 0))
  const end = position(elapsed === undefined ? Math.min(duration, clip.duration) : duration - elapsed)
  if (end > first) return { ...transition, duration: end - start, elapsed: first - start }
}

// Animate only the incoming layer. The existing composite supplies the picture
// underneath on each frame, including gaps and cuts within the transition.
export function transitionFilters(clip: Clip, _index: number, local: number, still: boolean, sequence: Sequence): string[] {
  const entry = entrance(clip)
  const filters: string[] = []
  const factors: (number | string)[] = []
  let clock = `round(t*${sequence.fps}/${sequence.fpsDen})`
  if (active(entry) && local + entry.elapsed < entry.duration && entry.kind !== 'pushLeft' && entry.kind !== 'pushRight') {
    if (entry.elapsed) filters.push(`setpts=PTS+${entry.elapsed}`)
    filters.push(`fade=t=in:d=${framesToSeconds(sequence, entry.duration).toFixed(6)}:alpha=1`)
    if (entry.kind === 'zoom') {
      factors.push(`(0.5+0.5*min(1,${still ? local + entry.elapsed : clock}/${entry.duration}))`)
    } else if (entry.kind !== 'dissolve') throw new Error('未知的入场转场')
    if (entry.elapsed) clock = `(${clock}-${entry.elapsed})`
  }
  // Combine entrance zoom and scale in the last resize. Rotation, masks and
  // temporal effects above it always get a fixed-size picture.
  if (clip.animation?.scale?.length) factors.push(animated(clip, 'scale', still ? local : clock))
  if (!factors.length) return filters
  const size = (axis: string) => `'max(1,round(${axis}*${factors.join('*')}))'`
  return [...filters, `scale=${size('iw')}:${size('ih')}:eval=frame`, 'setsar=1']
}

export function transitionX(clip: Clip, clock: string | number): string | number {
  const entry = entrance(clip)
  if (!active(entry) || (entry.kind !== 'pushLeft' && entry.kind !== 'pushRight')) return 0
  if (entry.elapsed) clock = typeof clock === 'number' ? clock + entry.elapsed : `(${clock})+${entry.elapsed}`
  if (typeof clock === 'number' && clock >= entry.duration) return 0
  // Keep the original entrance's X anchor even if a camera cut hid its first frames.
  const edge = entry.kind === 'pushLeft' ? '(W+w)/2' : '-(W+w)/2'
  return `(${edge}-(${animated(clip, 'x', -entry.elapsed)}))*clip(1-(${clock})/${entry.duration},0,1)`
}

// Blend against the opaque RGB timeline, retaining the exact normal overlay placement,
// animated straight alpha and before/after behaviour. Screen's neutral is black;
// multiply's is white. Overlaying onto it first gives (1-alpha)*base + alpha*blend.
export function compositeFilter(clip: Clip, i: number, x: string | number, y: string | number): string {
  const { blend = 'normal' } = clip
  const overlay = `[layer${i}]overlay=x='(W-w)/2+${x}':y='(H-h)/2+${y}':format=rgb:alpha=straight:eof_action=pass`
  if (blend === 'normal') return `[v${i}]${overlay}[v${i + 1}]`
  if (blend !== 'multiply' && blend !== 'screen') throw new Error('未知的图层混合模式')
  const neutral = blend === 'multiply' ? 255 : 0
  return `[v${i}]split[base${i}][canvas${i}];[canvas${i}]lutrgb=r=${neutral}:g=${neutral}:b=${neutral}[neutral${i}];`
    + `[neutral${i}]${overlay},format=gbrp[top${i}];[base${i}]format=gbrp[lower${i}];`
    + `[lower${i}][top${i}]blend=all_mode=${blend},format=rgb24[v${i + 1}]`
}

export function hasAnimatedEffects(clip: Clip): boolean {
  return !!clip.effects?.some(effect => active(effect) && effect.keys?.length)
}

export function effectFilters(clip: Clip, index = 0, local = 0, still = false): string[] {
  const filters: string[] = []
  // Sample the original RGB for keying. colorkey alone replaces source alpha; evaluate
  // both mattes together so translucent pixels keep their straight colour and coverage.
  const mattes: string[] = []
  if (active(clip.key)) mattes.push(keyCoverage(clip.key))
  if (active(clip.mask)) mattes.push(maskCoverage(clip.mask))
  const wheels = active(clip.grade) ? wheelChannels(clip.grade) : undefined
  if (mattes.length || wheels) {
    const [r, g, b] = wheels ?? ['r(X,Y)', 'g(X,Y)', 'b(X,Y)']
    const alpha = mattes.length ? `round(alpha(X,Y)*${mattes.join('*')})` : 'alpha(X,Y)'
    filters.push('format=gbrap', `geq=r='${r}':g='${g}':b='${b}':a='${alpha}':i=nearest`)
  }
  if (active(clip.grade)) filters.push(...gradeFilters(clip.grade))
  for (const [slot, { kind, value, enabled, keys }] of (clip.effects ?? []).entries()) {
    if (enabled === false) continue
    numeric(value)
    switch (kind) {
      case 'brightness': case 'contrast': case 'saturation': case 'grayscale': {
        const param = kind === 'grayscale' ? 'saturation' : kind
        if (keys?.length) {
          const v = curve(clip, keys, still ? local : `n+${local}`)
          // Even at a neutral key, keep the same colour conversion for preview and export.
          filters.push(`eq=${param}='${kind === 'grayscale' ? `1-(${v})` : v}':eval=frame`)
        } else {
          const v = kind === 'grayscale' ? 1 - value : value
          if (v !== (param === 'brightness' ? 0 : 1)) filters.push(`eq=${param}=${v}`)
        }
        break
      }
      case 'blur': {
        if (!keys?.length) {
          if (value) filters.push(`gblur=sigma=${value}`)
          break
        }
        // sendcmd counts the current frame in N. gblur copies sigma to sigmaV only
        // at initialization, so update both axes on this particular layer and slot.
        const target = `gblur@fx${index}_${slot}`
        const v = String(curve(clip, keys, still ? local : `N-1+${local}`)).replaceAll(',', '\\\\,')
        filters.push(`sendcmd='0 [expr] ${target} sigma ${v},[expr] ${target} sigmaV ${v}'`, `${target}=sigma=0`)
        break
      }
      default: throw new Error('未知的片段效果')
    }
  }
  if (filters.length) filters.push('format=rgba')
  return filters
}
