import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { expect, it } from 'vitest'
import { compose } from '../../src/main/creation/compositions'
import { animated, compositeFilter, effectFilters, hasAnimatedEffects, transitionFilters, transitionX } from '../../src/main/creation/effects'
import type { Clip, ClipEffect, Sequence } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg'
const local = it.runIf(existsSync(ffmpeg))
const clip: Clip = { id: 'a', assetId: 'a', start: 0, duration: 1, offset: 0 }
const box = { shape: 'box' as const, x: 0.25, y: 0, width: 0.5, height: 1 }
const green = { color: '#00ff00', similarity: 0.1, blend: 0.1 }
const polygon = { ...box, shape: 'polygon' as const, points: [
  { x: 0.125, y: 0 }, { x: 0.875, y: 0 }, { x: 0.875, y: 0.5 }, { x: 0.5, y: 0.5 },
  { x: 0.5, y: 1 }, { x: 0.125, y: 1 }
] }

// Keep one straight-RGBA frame in the pipes so we can inspect the matte before compositing.
function pixels(props: Partial<Clip>, source: (x: number) => number[]) {
  const input = Buffer.alloc(16 * 8 * 4)
  for (let i = 0; i < 16 * 8; i++) input.set(source(i % 16), 4 * i)
  const filters = effectFilters({ ...clip, ...props })
  const raw = execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'rawvideo', '-s', '16x8', '-pix_fmt', 'rgba',
    '-i', 'pipe:0', '-vf', filters.join(','), '-pix_fmt', 'rgba', '-f', 'rawvideo', 'pipe:1'], { input })
  return (x: number, y = 3) => {
    const offset = (y * 16 + x) * 4
    return [...raw.subarray(offset, offset + 4)]
  }
}

it('中性调色省去转换，三组独立旁路保留原效果链，曲线与颜色只接收对应参数', () => {
  expect(effectFilters({ ...clip, grade: { lift: 0, gamma: 1, gain: 1, temperature: 0, tint: 0 } })).toEqual([])
  const off = { enabled: false }
  const base: Clip = { ...clip, effects: [{ kind: 'contrast', value: 1.2 }] }
  expect(effectFilters({ ...base, grade: { gain: 0, ...off }, key: { ...green, ...off }, mask: { ...box, ...off } }))
    .toEqual(effectFilters(base))
  expect(() => effectFilters({ ...clip, grade: { gamma: 0 } })).toThrow('伽马')
  expect(() => effectFilters({ ...clip, grade: { curve: "0/0 1/1',negate" } })).toThrow('曲线')
  expect(() => effectFilters({ ...clip, grade: { curve: '0/0 0.5/1 0.5/0' } })).toThrow('曲线')
  expect(() => effectFilters({ ...clip, key: { ...green, color: '#ff0000,negate' } })).toThrow('颜色')
  expect(() => effectFilters({ ...clip, mask: { ...box, feather: -0.1 } })).toThrow('蒙版')
})

local('黑位、伽马、增益、冷暖和色调作用于 RGB，主曲线改变中间调并保留原透明度', () => {
  const ramp = (x: number) => [x * 17, x * 17, x * 17, 120]
  const graded = pixels({ grade: { lift: 0.1, gamma: 2, gain: 0.6, temperature: 0.6, tint: 0.2 } }, ramp)
  expect(graded(0)).toEqual([81, 81, 81, 120])
  expect(graded(15)).toEqual([234, 187, 177, 120])
  const curved = pixels({ grade: { curve: '0/0 0.5/0.75 1/1' } }, ramp)
  expect(curved(7)[0]).toBeGreaterThan(175)
  expect(curved(15)).toEqual([255, 255, 255, 120])
})

local('原色抠像与矩形羽化相乘，保留半透明像素；椭圆反选仅翻转蒙版', () => {
  const source = (x: number) => x === 1 || x === 6 ? [0, 255, 0, 200] : x === 5 ? [0, 189, 0, 200] : [255, 0, 0, 200]
  const matte = pixels({ grade: { gain: 0.5 }, key: green, mask: { ...box, feather: 0.5 } }, source)
  expect([3, 4, 5, 6, 7, 11, 12].map(x => matte(x)[3])).toEqual([0, 50, 74, 0, 200, 50, 0])
  expect(matte(7)).toEqual([128, 0, 0, 200])
  const inverted = pixels({ key: { ...green, similarity: 0, blend: 0 }, mask: { ...box, shape: 'ellipse', invert: true } }, source)
  expect([inverted(1)[3], inverted(4, 0)[3], inverted(5, 0)[3], inverted(8)[3], inverted(15, 7)[3]])
    .toEqual([0, 200, 200, 0, 200])
})

it('路径和色轮按片段旁路；三通道零偏移、普通混合沿用原滤镜图', () => {
  expect(effectFilters({ ...clip, grade: { midtones: [0, 0, 0] } })).toEqual([])
  expect(effectFilters({ ...clip, grade: { enabled: false, highlights: [0.2] }, mask: { ...polygon, enabled: false, points: [] } })).toEqual([])
  expect(() => effectFilters({ ...clip, mask: { ...polygon, points: polygon.points.slice(0, 2) } })).toThrow('顶点')
  expect(() => effectFilters({ ...clip, mask: { ...polygon, points: [...polygon.points, { x: 1.1, y: 1 }] } })).toThrow('蒙版')
  for (const shadows of [[1], [0, 0, 1.1]]) expect(() => effectFilters({ ...clip, grade: { shadows } })).toThrow('色轮')
  expect(compositeFilter({ ...clip, blend: 'normal' }, 1, 2, 3)).toBe(compositeFilter(clip, 1, 2, 3))
})

local('三段色轮按同一亮度插值，原色抠像先取样，叠加增益时保留透明度', () => {
  const grade = { shadows: [0.2, 0, 0], midtones: [0, 0.2, 0], highlights: [0, 0, -0.2] }
  const graded = pixels({ grade }, x => [17 * x, 17 * x, 17 * x, 128])
  expect(graded(0)).toEqual([51, 0, 0, 128])
  expect(graded(7)).toEqual([122, 167, 119, 128])
  expect(graded(15)).toEqual([255, 255, 204, 128])
  const keyed = pixels({ grade: { midtones: [0.5, -0.5, 0.5] }, key: green }, () => [0, 255, 0, 200])
  expect(keyed(4)).toEqual([73, 182, 73, 0])
  expect(pixels({ grade: { ...grade, gain: 0.5 } }, () => [0, 0, 0, 104])(2)).toEqual([26, 0, 0, 104])
})

local('凹形路径以原图为坐标，闭合边、反选、抠像和等像素羽化共同生效', () => {
  const source = (x: number) => x === 6 ? [0, 255, 0, 200] : [255, 0, 0, 200]
  const hard = pixels({ mask: polygon }, source)
  expect([hard(1), hard(2), hard(11), hard(14), hard(11, 5), hard(7, 5)].map(p => p[3])).toEqual([0, 200, 200, 0, 0, 200])
  const soft = pixels({ key: green, mask: { ...polygon, feather: 0.5 } }, source)
  expect([soft(2), soft(3), soft(4), soft(6), soft(11), soft(13)].map(p => p[3])).toEqual([50, 150, 200, 0, 50, 50])
  const triangle = pixels({ mask: { ...polygon, points: [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 0, y: 1 }] } }, source)
  expect([triangle(8)[3], triangle(9)[3]]).toEqual([200, 0])
  const invert = pixels({ key: green, mask: { ...polygon, points: polygon.points.toReversed(), invert: true, feather: 0.5 } }, source)
  expect([invert(1), invert(2), invert(4), invert(6), invert(11, 5)].map(p => p[3])).toEqual([200, 150, 0, 0, 200])
})

const sequence: Sequence = { id: 's', name: '', width: 16, height: 8, fps: 30000, fpsDen: 1001, sampleRate: 48000, tracks: [], updatedAt: 1 }
const incoming: Clip = { ...clip, start: 9, duration: 6, offset: 50 }

// Clone one still before the chain and compare decoded RGBA, including both blur axes.
function effectFrames(c: Clip, first = 0, still = false) {
  const graph = [`color=0x704020@0.6:s=64x48:r=${sequence.fps}/${sequence.fpsDen}`, 'format=rgba',
    'drawbox=x=14:y=12:w=24:h=20:c=0x305080:t=fill', 'trim=end_frame=1',
    `tpad=stop_mode=clone:stop=${still ? 0 : c.duration - first - 1}`, ...effectFilters(c, 7, first, still)]
  return execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-filter_complex', graph.join(','),
    '-pix_fmt', 'rgba', '-f', 'framemd5', 'pipe:1'], { encoding: 'utf8' }).split('\n')
    .filter(line => /^\d/.test(line)).map(line => line.split(',').at(-1))
}

local('亮度、对比度、饱和度和灰度逐项按原曲线采样，换序、旁路、截取和单帧沿同一时钟', () => {
  const effects: ClipEffect[] = [
    { kind: 'brightness', value: -1, keys: [{ at: 54, value: 0.2 }, { at: 50, value: 0, ease: 'smooth' }] },
    { kind: 'contrast', value: 0, keys: [{ at: 49, value: 0.5, ease: 'hold' }, { at: 53, value: 1.5 }] },
    { kind: 'saturation', value: 1, keys: [{ at: 50, value: 0.5 }, { at: 54, value: 1.5 }] },
    { kind: 'grayscale', value: 0, keys: [{ at: 51, value: 0.25 }, { at: 55, value: 1 }] },
    { kind: 'brightness', value: 0, keys: [{ at: 51, value: -0.1 }] }
  ]
  const c = { ...incoming, offset: 48.5, animationShift: 1.5, effects }
  const frames = effectFrames(c)
  expect(frames).toHaveLength(6)
  expect(effectFrames({ ...clip, effects: effects.map(({ kind }, i) => ({ kind, value: [0.03125, 0.5, 0.75, 0.25, -0.1][i] })) }))
    .toEqual([frames[1]])
  expect(effectFrames(c, 2)).toEqual(frames.slice(2))
  for (const at of [0, 1, 4, 5]) expect(effectFrames(c, at, true)).toEqual([frames[at]])
  expect(effectFrames({ ...c, effects: effects.toReversed() })).not.toEqual(frames)
  const off = { ...c, effects: effects.map(effect => ({ ...effect, enabled: false })) }
  expect(hasAnimatedEffects(off)).toBe(false)
  expect(effectFilters(off)).toEqual([])
  expect(hasAnimatedEffects(c)).toBe(true)
  expect(effectFrames({ ...c, effects: off.effects.map(effect => ({ ...effect, enabled: true })) })).toEqual(frames)
})

local('同一片段的两次模糊分别控制双轴，保持、归零与平滑和固定半径逐帧相同', () => {
  const c: Clip = { ...incoming, effects: [
    { kind: 'blur', value: 8, keys: [{ at: 50, value: 0 }, { at: 52, value: 4, ease: 'hold' }, { at: 54, value: 0 }] },
    { kind: 'blur', value: 0, keys: [{ at: 50, value: 1, ease: 'smooth' }, { at: 54, value: 3 }] }
  ] }
  const frames = effectFrames(c)
  expect(new Set(frames).size).toBe(5)
  for (const [at, a, b] of [[0, 0, 1], [1, 2, 1.3125], [3, 4, 2.6875], [4, 0, 3]]) {
    const fixed = effectFrames({ ...clip, effects: [{ kind: 'blur', value: a }, { kind: 'blur', value: b }] })
    expect(fixed).toEqual([frames[at]])
    expect(effectFrames(c, at, true)).toEqual(fixed)
  }
  expect(effectFrames(c, 2)).toEqual(frames.slice(2))
})

// Use the renderer's two clocks: clip-local PTS for alpha/zoom, timeline PTS for overlay.
function composite(c: Clip, first = 0, still = false) {
  const { fps, fpsDen, width, height } = sequence
  const rate = `${fps}/${fpsDen}`, origin = still ? 0 : c.start + first
  const source = `s=${width}x${height}:r=${rate}`
  const trim = `trim=end_frame=${still ? 1 : c.duration - first}`
  const layer = [...effectFilters(c, 0, first, still), `setpts=N+${first}`, ...transitionFilters(c, 0, first, still, sequence), `setpts=N+${origin}`]
  const clock = still ? first : `(round(t*${rate})-${c.start})`
  const [base, top] = c.blend === 'multiply' ? ['white', 'black'] : ['blue', 'red']
  const graph = [`color=${base}:${source},format=rgb24,${trim},setpts=N+${origin}[v0]`,
    `color=${top}@0.8:${source},format=rgba,${trim},${layer.join(',')}[layer0]`,
    compositeFilter(c, 0, `${animated(c, 'x', clock)}+${transitionX(c, clock)}`, 0), '[v1]setpts=N']
  const raw = execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-filter_complex', graph.join(';'), '-pix_fmt', 'rgb24', '-f', 'rawvideo', 'pipe:1'])
  return Array.from({ length: raw.length / (width * height * 3) }, (_, i) =>
    Array.from({ length: width }, (_, x) => raw[((i * height + 4) * width + x) * 3]))
}

local('滤色和正片叠底按实际 RGB 混合，保留平移、蒙版与半透明；片段范围外保持底层', () => {
  for (const blend of ['screen', 'multiply'] as const) {
    const c: Clip = { ...clip, mask: box, blend }
    const graph = ['color=0x804020:s=16x8:r=1,format=rgb24,trim=end_frame=3[v0]',
      `color=0x8080ff@0.5:s=16x8:r=1,format=rgba,${effectFilters(c).join(',')},trim=end_frame=1,setpts=N+1[layer0]`,
      compositeFilter(c, 0, 2, 0)]
    const raw = execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-filter_complex', graph.join(';'), '-map', '[v1]', '-pix_fmt', 'rgb24', '-f', 'rawvideo', 'pipe:1'])
    const base = [128, 64, 32], mixed = blend === 'screen' ? [160, 112, 144] : [96, 48, 32]
    const rows = Array.from({ length: 24 }, (_, y) => Array.from({ length: 16 }, (_, x) => y >= 8 && y < 16 && x >= 6 && x < 14 ? mixed : base))
    expect(raw).toEqual(Buffer.from(rows.flat(2)))
  }
})

it('无转场、旁路和已结束的入场保持原画面与位置，按整数帧计时', () => {
  for (const c of [incoming, { ...incoming, transition: { kind: 'zoom' as const, duration: 4, enabled: false } }]) {
    expect(transitionFilters(c, 0, 0, false, sequence)).toEqual([])
    expect(transitionX(c, 0)).toBe(0)
  }
  expect(transitionX({ ...incoming, transition: { kind: 'pushLeft', duration: 2 } }, 2)).toBe(0)
  expect(transitionFilters({ ...incoming, transition: { kind: 'zoom', duration: 2 } }, 0, 2, true, sequence)).toEqual([])
  expect(() => transitionFilters({ ...incoming, transition: { kind: 'dissolve', duration: 0.5 } }, 0, 0, false, sequence)).toThrow('正整数帧')
})

local('入场叠化与原透明度、蒙版相乘；缩放以画面中心为锚，区间和单帧沿用片段时钟', () => {
  const dissolve: Clip = { ...incoming, mask: box, transition: { kind: 'dissolve', duration: 4 } }
  const fade = composite(dissolve)
  expect(fade.map(row => row[8])).toEqual([0, 51, 102, 153, 204, 204])
  expect(fade.every(row => row[3] === 0 && row[12] === 0)).toBe(true)
  const zoom: Clip = { ...incoming, transition: { kind: 'zoom', duration: 4 } }
  const frames = composite(zoom)
  expect(frames.map(row => row.filter(Boolean).length)).toEqual([0, 10, 12, 14, 16, 16])
  expect(frames[2]).toEqual([0, 0, ...Array(12).fill(102), 0, 0])
  expect(composite(zoom, 2)).toEqual(frames.slice(2))
  expect(composite(zoom, 2, true)).toEqual([frames[2]])
})

local('路径羽化与混合层在入场中截取，叠化和缩放沿原进度，预览与成片一致', () => {
  for (const [kind, blend] of [['dissolve', 'screen'], ['zoom', 'multiply']] as const) {
    const c: Clip = { ...incoming, mask: { ...polygon, feather: 0.5 }, blend, transition: { kind, duration: 5 } }
    const cut = { ...c, duration: 2, offset: c.offset + 2, transition: { kind, duration: 5, elapsed: 2 } }
    const expected = composite(c).slice(2, 4)
    expect(new Set(expected[0]).size).toBeGreaterThan(2)
    expect(composite(cut)).toEqual(expected)
    expect(composite(cut, 1, true)).toEqual([expected[1]])
  }
})

local('慢放机位从转场中间切入，动画仍按原片段时钟插值', () => {
  const c: Clip = { ...clip, duration: 8, speed: 0.5, transition: { kind: 'pushLeft', duration: 8 },
    effects: [{ kind: 'brightness', value: 0, keys: [{ at: 0, value: 0 }, { at: 8, value: -0.5 }] }],
    animation: { x: [{ at: 0, value: -4, ease: 'smooth' }, { at: 8, value: 4 }] } }
  const source: Sequence = { ...sequence, tracks: [{ id: 't', kind: 'video', name: '', start: 0, duration: 8, clips: [c] }] }
  const root = { ...sequence, id: 'r', compositions: [{ id: 'n', name: '', start: 0, duration: 3,
    angles: [{ id: 'a', sequenceId: source.id, offset: 4 }], cuts: [] }] }
  const plan = compose({ id: 'p', name: '', version: 1, revision: 1, updatedAt: 0, types: [], assets: [], jobs: [], entities: [],
    sequences: [root, source] }, root)
  const cut = plan.tracks[0].clips[0]
  expect(cut.offset).toBe(2)
  const expected = composite(c).slice(4, 7)
  expect(composite(cut)).toEqual(expected)
  expect(composite(cut, 1, true)).toEqual([expected[1]])
})

local('左右推入从画外起步，保留原水平关键帧；首尾与单帧预览一致', () => {
  for (const kind of ['pushLeft', 'pushRight'] as const) {
    const c: Clip = { ...incoming, animation: { x: [{ at: 50, value: 2 }, { at: 58, value: 10 }] }, transition: { kind, duration: 4 } }
    const frames = composite(c)
    expect(frames[0].every(v => !v)).toBe(true)
    expect(frames[2]).toEqual(kind === 'pushLeft' ? [...Array(11).fill(0), ...Array(5).fill(204)] : [...Array(11).fill(204), ...Array(5).fill(0)])
    expect(frames[4]).toEqual([...Array(6).fill(0), ...Array(10).fill(204)])
    expect(composite(c, 2, true)).toEqual([frames[2]])
    const cut = { ...c, offset: c.offset + 2, duration: 2, transition: { kind, duration: 4, elapsed: 2 } }
    expect(composite(cut)).toEqual(frames.slice(2, 4))
    expect(composite(cut, 0, true)).toEqual([frames[2]])
  }
})
