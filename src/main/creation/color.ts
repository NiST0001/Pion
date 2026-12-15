import type { Asset } from '../../shared/creation'

export const colorProbeFields = 'codec_name,pix_fmt,color_primaries,color_transfer,color_space,color_range,alpha_mode:stream_tags=alpha_mode,ALPHA_MODE'
export interface ColorStream {
  codec_name?: string; pix_fmt?: string; color_primaries?: string; color_transfer?: string; color_space?: string; color_range?: string
  alpha_mode?: string; tags?: { alpha_mode?: string; ALPHA_MODE?: string }
}

export function alphaTagged({ alpha_mode, tags }: ColorStream): boolean {
  return alpha_mode === 'straight' || alpha_mode === 'premultiplied' || alpha_mode === '1'
    || tags?.alpha_mode === '1' || tags?.ALPHA_MODE === '1'
}

// FFmpeg's native VP8/VP9 decoders skip WebM's additional alpha bitstream.
export function videoDecoder(stream: ColorStream): Asset['videoDecoder'] {
  if (!alphaTagged(stream)) return
  if (stream.codec_name === 'vp9') return 'libvpx-vp9'
  if (stream.codec_name === 'vp8') return 'libvpx'
}

export function decoderArgs(decoder: Asset['videoDecoder']): string[] {
  return decoder === 'libvpx-vp9' || decoder === 'libvpx' ? ['-c:v', decoder] : []
}

// colorspace accepts planar YUV without alpha. WebM can signal an extra alpha plane on yuv420p.
export function videoColor(stream: ColorStream): Asset['color'] {
  const { color_primaries: primaries, color_transfer: transfer, color_space: matrix, color_range: range } = stream
  if (!primaries || !transfer || !matrix || !range || alphaTagged(stream)) return
  if (!/^yuvj?(420|422|444)p(10le|12le)?$/.test(stream.pix_fmt ?? '')) return
  return { primaries, transfer, matrix, range }
}

// FFmpeg colorspace requires even dimensions, including in 4:4:4. Restore the original
// edges immediately; a downscaled proxy already fits inside the original's dimensions.
function evenSize(filter: string, width?: number, height?: number): string[] {
  if (!width || !height || !(width % 2 || height % 2)) return [filter]
  return ['pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0', filter, `crop='min(iw,${width})':'min(ih,${height})':0:0:exact=1`]
}

// Insert after retiming, before the existing scale → RGBA and all clip effects.
export function sourceColorFilters({ kind, color, width, height }: Pick<Asset, 'kind' | 'color' | 'width' | 'height'>): string[] {
  if (kind !== 'video' || color?.primaries !== 'bt709' || color.transfer !== 'bt709' || color.matrix !== 'bt709'
    || (color.range !== 'tv' && color.range !== 'pc')) return []
  return evenSize(`colorspace=iall=bt709:irange=${color.range}:all=bt709:trc=iec61966-2-1:range=tv:format=yuv444p`, width, height)
}

// Apply once to the finished RGB canvas. The playback proxy uses the same 4:2:0 recipe.
export function outputColor(colorSpace: unknown, { width, height }: { width: number; height: number }, format: string) {
  if (colorSpace === undefined || colorSpace === 'default') return { filters: [], args: [] }
  if (colorSpace !== 'bt709') throw new Error('导出色彩可选：默认、BT.709')
  const target = format === 'yuv422p10le' ? 'yuv422p10' : format
  const filters = [`scale=${width}:${height}:out_color_matrix=bt709:out_range=tv`, 'setsar=1',
    format === 'yuv422p10le' ? 'format=yuv444p12le' : 'format=yuv444p',
    ...evenSize(`colorspace=iall=bt709:itrc=iec61966-2-1:all=bt709:format=${target}`, width, height)]
  const args = ['-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv']
  return { filters, args }
}
