import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import { resolve } from 'node:path'
import {
  MAX_IMAGE_REFERENCE_BYTES, MAX_IMAGE_REFERENCE_TOTAL_BYTES, MAX_IMAGE_REFERENCE_TOTAL_PIXELS,
  MAX_IMAGE_REQUEST_DIMENSION, validateImageReferencePaths
} from '../../shared/image-generation'
import { inspectRasterImage } from '../../shared/tool-images'
import { checkImageAbort, CodexImageError, waitForImageOperation, type CodexImageReference } from './codex-image-transport'

/** Supplied by the tool's captured destination. */
export interface ImageReferenceRoot {
  cwd: string
  root: string
  rootIdentity: { dev: number | bigint; ino: number | bigint }
}
export interface ImageInputFileStat {
  dev: number | bigint
  ino: number | bigint
  size: number | bigint
  mtimeNs: number | bigint
  ctimeNs: number | bigint
  isDirectory(): boolean
  isFile(): boolean
  isSymbolicLink(): boolean
}
export interface ImageInputFileHandle {
  stat(): Promise<ImageInputFileStat>
  read(bytes: Uint8Array, offset: number, length: number, position: number): Promise<{ bytesRead: number }>
  close(): Promise<void>
}
export interface ImageInputFileSystem {
  realpath(path: string): Promise<string>
  lstat(path: string): Promise<ImageInputFileStat>
  open(path: string, flags: number): Promise<ImageInputFileHandle>
}
const localFiles: ImageInputFileSystem = {
  realpath: path => fs.realpath(path),
  lstat: path => fs.lstat(path, { bigint: true }),
  open: async (path, flags) => {
    const handle = await fs.open(path, flags)
    return { stat: () => handle.stat({ bigint: true }),
      read: (bytes, offset, length, position) => handle.read(bytes, offset, length, position), close: () => handle.close() }
  }
}

/** Ordinary local read. Follow the selected real path and join the actual FD close. */
export async function readImageInputFile(path: string, files: ImageInputFileSystem = localFiles,
  check: () => void = () => {}): Promise<Uint8Array> {
  const source = await files.realpath(path)
  check()
  let handle: ImageInputFileHandle | undefined
  try {
    handle = await files.open(source, constants.O_RDONLY)
    check()
    if (!(await handle.stat()).isFile()) throw new Error('Input is not a file')
    check()
    const chunks: Buffer[] = []
    let position = 0
    for (;;) {
      const buffer = Buffer.alloc(64 * 1024)
      const { bytesRead } = await handle.read(buffer, 0, buffer.length, position)
      check()
      if (!Number.isSafeInteger(bytesRead) || bytesRead < 0 || bytesRead > buffer.length) throw new Error('Invalid input read')
      if (!bytesRead) break
      chunks.push(buffer.subarray(0, bytesRead))
      position += bytesRead
    }
    return Buffer.concat(chunks, position)
  } finally {
    if (handle) await handle.close()
  }
}

const ERRORS = {
  paths: '参考图片须为项目相对 PNG/JPEG 路径。',
  bytes: '参考图片大小超出生成请求范围。',
  raster: '参考图片格式或尺寸无效。',
  aborted: '参考图片读取等待已中止，原操作继续收尾。',
  timeout: '参考图片读取等待超时，原操作继续收尾。',
  io: '参考图片读取失败，请检查文件和读取权限。'
} as const
export class ImageInputError extends Error {
  constructor(kind: keyof typeof ERRORS) {
    super(`${ERRORS[kind]} 尚未上传任何参考图片。`)
    this.name = 'ImageInputError'
  }
}
function safeError(error: unknown, signal: AbortSignal): ImageInputError {
  if (signal.aborted) {
    try { checkImageAbort(signal) }
    catch (abort) { return new ImageInputError(abort instanceof CodexImageError && abort.kind === 'timeout' ? 'timeout' : 'aborted') }
  }
  return error instanceof ImageInputError ? error : new ImageInputError('io')
}
async function readOperation(root: ImageReferenceRoot, paths: readonly string[], files: ImageInputFileSystem,
  signal: AbortSignal): Promise<CodexImageReference[]> {
  const images: CodexImageReference[] = []
  let totalBytes = 0, totalPixels = 0
  for (const path of paths) {
    const bytes = await readImageInputFile(resolve(root.root, path), files, () => checkImageAbort(signal))
    if (!bytes.length || bytes.length > MAX_IMAGE_REFERENCE_BYTES || bytes.length > MAX_IMAGE_REFERENCE_TOTAL_BYTES - totalBytes) throw new ImageInputError('bytes')
    totalBytes += bytes.length
    const mimeType = /\.png$/i.test(path) ? 'image/png' : 'image/jpeg'
    const remainingPixels = MAX_IMAGE_REFERENCE_TOTAL_PIXELS - totalPixels
    const dimensions = remainingPixels > 0 && inspectRasterImage(bytes, mimeType, {
      maxDimension: MAX_IMAGE_REQUEST_DIMENSION, maxPixels: remainingPixels, allowCompressedPngMetadata: true
    })
    if (!dimensions) throw new ImageInputError('raster')
    totalPixels += dimensions.width * dimensions.height
    images.push(Object.freeze({ bytes, mimeType, ...dimensions }))
  }
  checkImageAbort(signal)
  return images
}

/** Cancellation stops waiting; each original read/close Promise remains observed. */
export async function readImageReferences(root: ImageReferenceRoot, paths: readonly string[], signal: AbortSignal,
  options: { files?: ImageInputFileSystem } = {}): Promise<CodexImageReference[]> {
  let normalized: string[]
  try { normalized = validateImageReferencePaths(paths) } catch { throw new ImageInputError('paths') }
  if (!normalized.length) return []
  try {
    checkImageAbort(signal)
    const operation = readOperation({ ...root }, normalized, options.files ?? localFiles, signal)
      .catch((error: unknown) => { throw safeError(error, signal) })
    return await waitForImageOperation(operation, signal)
  } catch (error) { throw safeError(error, signal) }
}
