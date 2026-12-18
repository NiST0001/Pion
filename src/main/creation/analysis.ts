import { randomUUID } from 'node:crypto'
import { rm } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import type { OpenProject } from '../../shared/creation'
import { CommandRunner } from '../command-runner'
import { reportItem, type ItemProgress } from './assets'
import { renderPreview, renderSequence } from './render'

const runner = new CommandRunner()
type Region = { x: number; y: number; width: number; height: number }
type Motion = { frame: number; x: number; y: number; error: number }

// The pipe has arbitrary chunk boundaries. Reuse one RGB frame, even for a long selection.
async function decode(file: string, width: number, height: number, count: number, sample: (rgb: Buffer, index: number) => void) {
  const pixels = Buffer.allocUnsafe(width * height * 3)
  let used = 0, frames = 0
  const result = await runner.run(randomUUID(), {
    executable: process.env.PION_CREATION_FFMPEG || '/usr/bin/ffmpeg', cwd: dirname(file), inheritEnv: false, env: { LC_ALL: 'C' },
    args: ['-nostdin', '-v', 'error', '-protocol_whitelist', 'file', '-i', `file:${file}`, '-map', '0:V:0',
      '-vf', `scale=${width}:${height}:flags=area`, '-fps_mode', 'passthrough', '-pix_fmt', 'rgb24', '-f', 'rawvideo', 'pipe:1']
  }, () => {}, chunk => {
    let at = 0
    while (at < chunk.length) {
      const length = chunk.copy(pixels, used, at)
      at += length
      used += length
      if (used === pixels.length) {
        sample(pixels, frames++)
        used = 0
      }
    }
  })
  if (result.spawnNotExecuted) throw new Error('画面分析需要本机 FFmpeg')
  if (result.spawnError || result.exitCode !== 0 || used || frames !== count) throw new Error('画面分析未能读完整个选区')
}

function scopeMap(columns: number, rows: number) {
  return { columns, counts: new Array<number>(columns * rows).fill(0) }
}

function histogramBins() {
  const bins = () => new Array<number>(256).fill(0)
  return { luma: bins(), red: bins(), green: bins(), blue: bins() }
}

// Keep the first template fixed. Sample up to 24×24 positions including both edges,
// preferring the smallest displacement on equal RGB sum of absolute differences.
function tracker(width: number, height: number, region: Region) {
  const { x, y, width: w, height: h } = region
  const stride = width * 3
  const offsets: number[] = []
  const grid = (n: number) => Array.from({ length: Math.min(n, 24) }, (_, i) => n <= 24 ? i : Math.round(i * (n - 1) / 23))
  const columns = grid(w)
  for (const row of grid(h)) for (const column of columns) offsets.push(row * stride + column * 3)
  let template: Buffer, left = x, top = y
  return (rgb: Buffer, index: number) => {
    if (index === 0) {
      template = Buffer.allocUnsafe(offsets.length * 3)
      const base = y * stride + x * 3
      offsets.forEach((offset, i) => rgb.copy(template, i * 3, base + offset, base + offset + 3))
      return { x: 0, y: 0, error: 0 }
    }
    let best = Infinity, distance = Infinity, nextX = left, nextY = top
    for (let v = Math.max(0, top - 16); v <= Math.min(height - h, top + 16); v++) {
      for (let u = Math.max(0, left - 16); u <= Math.min(width - w, left + 16); u++) {
        const base = v * stride + u * 3
        let cost = 0
        for (let i = 0; i < offsets.length && cost <= best; i++) {
          const k = base + offsets[i], t = i * 3
          cost += Math.abs(rgb[k] - template[t]) + Math.abs(rgb[k + 1] - template[t + 1]) + Math.abs(rgb[k + 2] - template[t + 2])
        }
        const step = (v - top) ** 2 + (u - left) ** 2
        if (cost < best || (cost === best && step < distance)) {
          best = cost; distance = step; nextX = u; nextY = v
        }
      }
    }
    left = nextX; top = nextY
    return { x: left - x, y: top - y, error: Math.round(best / (offsets.length * 3) * 100) / 100 }
  }
}

/** frame: sequence frame. Optional region: sequence pixels, top-left origin; end: exclusive.
 * Motion is relative to the first box, in sequence pixels. No edit or media path leaves this read. */
export async function analyzeFrames(open: OpenProject, args: Record<string, unknown>, progress?: ItemProgress) {
  const sequence = open.project.sequences.find(s => s.id === args.sequenceId)
  if (!sequence) throw new Error('请选择视频')
  const { width, height, id: sequenceId } = sequence
  const frame = args.frame as number, end = args.end as number
  if (!Number.isSafeInteger(frame) || frame < 0) throw new Error('分析起点须为非负整数帧')
  const region = args.region as Region | undefined
  if (region !== undefined) {
    if (!region || ![region.x, region.y, region.width, region.height].every(Number.isSafeInteger)
      || region.x < 0 || region.y < 0 || region.width < 1 || region.height < 1
      || region.x + region.width > width || region.y + region.height > height) throw new Error('请在画面内框选跟踪区域（整数像素）')
    if (!Number.isSafeInteger(end) || end <= frame + 1) throw new Error('跟踪出点需晚于起始帧')
  }
  // Scopes use the exact saved composite, before video compression or tracking downsampling.
  const still = await renderPreview(open, sequenceId, frame)
  const histogram = histogramBins()
  // Row zero is the bottom. Use an odd chroma grid so grey has a unique centre.
  const scopes = args.scopes === true ? {
    waveform: scopeMap(Math.min(width, 256), 256), vectorscope: scopeMap(129, 129)
  } : undefined
  await decode(still, width, height, 1, rgb => {
    for (let i = 0; i < rgb.length; i += 3) {
      const r = rgb[i], g = rgb[i + 1], b = rgb[i + 2]
      histogram.red[r]++; histogram.green[g]++; histogram.blue[b]++
      const y = 0.2126 * r + 0.7152 * g + 0.0722 * b
      const level = Math.round(y)
      histogram.luma[level]++
      if (scopes) {
        const { waveform, vectorscope } = scopes
        const column = Math.floor((i / 3 % width) * waveform.columns / width)
        waveform.counts[level * waveform.columns + column]++
        const cb = Math.round(64 + 64 * (b - y) / (255 * (1 - 0.0722)))
        const cr = Math.round(64 + 64 * (r - y) / (255 * (1 - 0.2126)))
        vectorscope.counts[cr * vectorscope.columns + cb]++
      }
    }
  })
  const motion: Motion[] = []
  if (region) {
    const scale = Math.min(1, 640 / Math.max(width, height))
    const w = Math.max(1, Math.round(width * scale)), h = Math.max(1, Math.round(height * scale))
    const x = Math.floor(region.x * w / width), y = Math.floor(region.y * h / height)
    const match = tracker(w, h, { x, y, width: Math.ceil((region.x + region.width) * w / width) - x,
      height: Math.ceil((region.y + region.height) * h / height) - y })
    // One silent range export preserves the compositor's clock, cuts, captions and effects.
    const sequences = open.project.sequences.map(s => ({ ...s, tracks: s.tracks.map(t =>
      t.kind === 'audio' || t.kind === 'aiAudio' ? { ...t, muted: true } : t) }))
    const movie = join(dirname(open.entry.file), 'Cache', `tracking-${randomUUID()}.mp4`)
    try {
      await renderSequence({ ...open, project: { ...open.project, sequences } }, sequenceId, movie, { start: frame, end })
      await decode(movie, w, h, end - frame, (rgb, i) => {
        reportItem(progress, i, end - frame)
        const point = match(rgb, i)
        motion.push({ frame: frame + i, x: Math.round(point.x * width / w), y: Math.round(point.y * height / h), error: point.error })
      })
    } finally {
      await rm(movie, { force: true })
    }
  }
  return { projectId: open.project.id, revision: open.project.revision, sequenceId, frame, width, height, histogram, scopes,
    region: region && { x: region.x, y: region.y, width: region.width, height: region.height }, motion }
}
