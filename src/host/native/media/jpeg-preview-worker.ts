import { Buffer } from 'node:buffer'
import { spawn } from 'node:child_process'
import { isAbsolute } from 'node:path'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS as L } from '../../../shared/desktop-protocol/native-attachment-preview'

/** Explicit composition only. No environment/PATH/executable discovery. */
export interface NativeAttachmentJpegPreviewEncoder {
  encode(owner: object, bytes: Uint8Array, guard: () => void): Promise<Uint8Array>
  retire(): void
  shutdown(): Promise<void>
}

/** One private process per explicit preview. A kill/cancel/deadline requests
 * termination; the original operation remains held until actual child, stdio,
 * reads and input callbacks close. No retry, fallback, filesystem or SDK calls.
 * Linux worker uses RLIMIT_AS=768MiB, CPU=8s before reading/decode. */
export class NativeJpegPreviewWorker implements NativeAttachmentJpegPreviewEncoder {
  private retired = false
  private pending: Promise<Uint8Array> | undefined
  private stop: (() => void) | undefined
  get actualPending(): boolean { return this.pending !== undefined }
  constructor(private readonly owner: object, private readonly executablePath?: string) {
    if (!owner || typeof owner !== 'object') throw new Error('Invalid JPEG preview owner')
    if (executablePath !== undefined && (!isAbsolute(executablePath) || executablePath.includes('\0'))) {
      throw new Error('Invalid JPEG preview executable path')
    }
  }
  private check(owner: object, guard: () => void): void {
    if (owner !== this.owner || this.retired || typeof guard !== 'function') throw new Error('JPEG preview owner retired')
    guard()
    if (this.retired) throw new Error('JPEG preview owner retired')
  }
  encode(owner: object, bytes: Uint8Array, guard: () => void): Promise<Uint8Array> {
    this.check(owner, guard)
    if (!this.executablePath || process.platform !== 'linux') throw new Error('Native attachment preview unsupported: JPEG helper unavailable')
    if (this.pending) throw new Error('JPEG preview operation pending')
    if (!(bytes instanceof Uint8Array) || bytes.length === 0 || bytes.length > L.sourceBytes) throw new Error('Invalid JPEG preview source budget')
    const source = Buffer.from(bytes)
    const executable = this.executablePath
    // Hold a real slot before an injected guard or spawn can reenter.
    const operation = Promise.resolve().then(() => {
      this.check(owner, guard)
      return new Promise<Uint8Array>((resolve, reject) => {
        const child = spawn(executable, ['--jpeg-preview-worker'], {
          stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true,
          // Helper never needs app/user roots, auth, proxy or loader injection.
          env: {}
        })
        let failure = false, childClosed = false, exitOk = false
        let inputClosed = false, outputClosed = false, errorClosed = false, outputEnded = false
        let writes = 2, inputEnded = false, outputBytes = 0
        const output: Buffer[] = []
        const fail = (): void => {
          failure = true
          // Never resolve/reject on kill's boolean or on a signal alone.
          if (!childClosed) { try { child.kill('SIGKILL') } catch { /* retain the original slot */ } }
        }
        const finish = (): void => {
          if (!childClosed || !inputClosed || !outputClosed || !errorClosed || writes !== 0 || !inputEnded) return
          clearTimeout(deadline)
          if (this.stop === stop) this.stop = undefined
          try {
            this.check(owner, guard)
            if (failure || !exitOk || !outputEnded) throw new Error('JPEG preview helper failed')
            const receipt = Buffer.concat(output, outputBytes)
            if (receipt.length < 20 || receipt.toString('ascii', 0, 4) !== 'PJP1'
              || receipt.readUInt32BE(4) !== source.length) throw new Error('Invalid JPEG preview receipt')
            const width = receipt.readUInt32BE(8), height = receipt.readUInt32BE(12), size = receipt.readUInt32BE(16)
            if (width < 1 || height < 1 || width > L.dimension || height > L.dimension
              || size === 0 || size > L.bytes || receipt.length !== size + 20) throw new Error('Invalid JPEG preview receipt budget')
            const png = receipt.subarray(20)
            if (!png.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
              || png.length < 33 || png.readUInt32BE(16) !== width || png.readUInt32BE(20) !== height) {
              throw new Error('Invalid JPEG preview PNG receipt')
            }
            // Service performs the full independent CRC/decode/metadata check.
            resolve(Uint8Array.from(png))
          } catch { reject(new Error('Native attachment JPEG preview failed')) }
        }
        const stop = (): void => { fail(); finish() }
        this.stop = stop
        const deadline = setTimeout(stop, 12_000)
        child.on('error', () => { fail(); finish() })
        child.on('close', (code, signal) => { childClosed = true; exitOk = code === 0 && signal === null; finish() })
        child.stdin.on('error', () => { fail(); finish() })
        child.stdout.on('error', () => { fail(); finish() })
        child.stderr.on('error', () => { fail(); finish() })
        child.stdin.on('close', () => { inputClosed = true; finish() })
        child.stdout.on('close', () => { outputClosed = true; finish() })
        child.stderr.on('close', () => { errorClosed = true; finish() })
        child.stdout.on('end', () => { outputEnded = true; finish() })
        child.stdout.on('data', (chunk: Buffer) => {
          if (failure) return
          if (chunk.length > L.bytes + 20 - outputBytes) { fail(); return }
          outputBytes += chunk.length
          output.push(Buffer.from(chunk))
        })
        // Never log or retain helper diagnostics (including original bytes).
        child.stderr.on('data', () => { fail() })
        const inputCallback = (error?: Error | null): void => {
          writes--
          if (error) fail()
          finish()
        }
        const length = Buffer.alloc(4); length.writeUInt32BE(source.length)
        try {
          child.stdin.write(length, inputCallback)
          child.stdin.write(source, inputCallback)
          child.stdin.end(() => { inputEnded = true; finish() })
        } catch {
          // Unknown input callback state stays held even after a kill request.
          // Never let an executor throw discard a running child/stdio slot.
          fail()
        }
      })
    })
    this.pending = operation
    void operation.then(() => { if (this.pending === operation) this.pending = undefined }, () => { if (this.pending === operation) this.pending = undefined })
    return operation
  }
  retire(): void { this.retired = true; this.stop?.() }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled(this.pending ? [this.pending] : [])
  }
}
