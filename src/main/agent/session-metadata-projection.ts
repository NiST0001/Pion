import { StringDecoder } from 'node:string_decoder'

type RecordValue = Record<string, unknown>
const record = (value: unknown): value is RecordValue => !!value && typeof value === 'object' && !Array.isArray(value)
const text = (value: unknown): value is string => typeof value === 'string' && value.length > 0

export const metadataFileStamp = (value: { dev: bigint; ino: bigint; size: bigint; mtimeNs: bigint; ctimeNs: bigint }): string =>
  [value.dev, value.ino, value.size, value.mtimeNs, value.ctimeNs].join(':')

/** Sidebar projection only: skip transcript strings before decoding or parsing. */
export class MetadataLine {
  private offset = 0
  constructor(private readonly bytes: Buffer) {}
  private space() { while (this.offset < this.bytes.length && this.bytes[this.offset] <= 32) this.offset++ }
  private stringEnd() {
    const bytes = this.bytes
    let end = this.offset
    for (;;) {
      // Keys and quoted source code have short runs. Walk escapes directly
      // here; use native byte search for long text and base64 payloads.
      const stop = Math.min(end + 64, bytes.length - 1)
      while (end < stop) {
        const byte = bytes[++end]
        if (byte === 34) return end + 1
        if (byte === 92) end++
      }
      end = bytes.indexOf(34, end + 1)
      if (end < 0) throw new Error('metadata string')
      let slash = end - 1
      while (bytes[slash] === 92) slash--
      if ((end - slash) % 2 === 1) return end + 1
    }
  }
  private skip() {
    this.space()
    const start = this.offset, first = this.bytes[start]
    if (first === 34) { this.offset = this.stringEnd(); return }
    if (first === 123 || first === 91) {
      let depth = 0
      while (this.offset < this.bytes.length) {
        const byte = this.bytes[this.offset]
        if (byte === 34) { this.offset = this.stringEnd(); continue }
        this.offset++
        if (byte === 123 || byte === 91) depth++
        if ((byte === 125 || byte === 93) && --depth === 0) return
      }
      throw new Error('metadata value')
    }
    while (this.offset < this.bytes.length && ![44, 125, 93].includes(this.bytes[this.offset])) this.offset++
    if (start === this.offset) throw new Error('metadata value')
  }
  private value() {
    this.space()
    const start = this.offset
    this.skip()
    return JSON.parse(this.bytes.toString('utf8', start, this.offset)) as unknown
  }
  private object(select: (key: string) => unknown): RecordValue {
    this.space()
    if (this.bytes[this.offset++] !== 123) throw new Error('metadata object')
    const result: RecordValue = {}
    this.space()
    if (this.bytes[this.offset] === 125) { this.offset++; return result }
    for (;;) {
      this.space()
      if (this.bytes[this.offset] !== 34) throw new Error('metadata key')
      const key = this.value()
      this.space()
      if (this.bytes[this.offset++] !== 58) throw new Error('metadata field')
      result[key as string] = select(key as string)
      this.space()
      const separator = this.bytes[this.offset++]
      if (separator === 125) return result
      if (separator !== 44) throw new Error('metadata separator')
    }
  }
  /** JSON's longest scalar spelling is a pair of six-byte Unicode escapes. */
  private previewString(remaining: number, endOffset: number): string | undefined {
    this.space()
    if (this.bytes[this.offset] !== 34) { this.offset = endOffset; return }
    const start = this.offset + 1, end = endOffset - 1
    this.offset = end + 1
    const stop = Math.min(end, start + 12 * remaining)
    const bytes = this.bytes.subarray(start, stop)
    let encoded = stop === end ? bytes.toString('utf8') : new StringDecoder('utf8').write(bytes)
    // A bounded slice may stop within a JSON escape; leave complete escapes intact.
    encoded = encoded.replace(/(\\+)(u[0-9a-fA-F]{0,3})?$/, (suffix, slashes: string) =>
      slashes.length % 2 ? slashes.slice(0, -1) : suffix)
    const decoded = JSON.parse(`"${encoded}"`) as string
    let prefix = ''
    for (const point of decoded) {
      if (!remaining--) break
      prefix += point.replace(/[\uD800-\uDFFF]/u, '\uFFFD')
    }
    return prefix
  }
  private content(endOffset: number): string | undefined {
    this.space()
    if (this.bytes[this.offset] !== 91) return this.previewString(120, endOffset)
    this.offset++
    let prefix = '', remaining = 120, blocks = 0
    this.space()
    if (this.bytes[this.offset] === 93) { this.offset++; return prefix }
    for (;;) {
      this.space()
      if (remaining && this.bytes[this.offset] === 123) {
        let textRange: [number, number] | undefined
        const block = this.object(key => {
          if (key === 'widgetKey' || key === 'widgetLines') { this.skip(); return true }
          if (key === 'type' || key === 'redacted') return this.value()
          const start = this.offset
          this.skip()
          if (key === 'text') textRange = [start, this.offset]
        })
        if (textRange !== undefined && block.type === 'text' && block.redacted !== true
          && !Object.hasOwn(block, 'widgetKey') && !Object.hasOwn(block, 'widgetLines')) {
          const end = this.offset
          this.offset = textRange[0]
          // Non-string text fields contribute neither text nor a separator.
          this.space()
          if (this.bytes[this.offset] === 34) {
            if (blocks++ > 0) { prefix += ' '; remaining-- }
            if (remaining) {
              const value = this.previewString(remaining, textRange[1])!
              prefix += value
              for (const _point of value) remaining--
            }
          }
          this.offset = end
          // project() already scanned the entire content range before selecting role.
          if (!remaining) { this.offset = endOffset; return prefix }
        }
      } else this.skip()
      this.space()
      const separator = this.bytes[this.offset++]
      if (separator === 93) return prefix
      if (separator !== 44) throw new Error('metadata content')
    }
  }
  private usage(): unknown {
    this.space()
    if (this.bytes[this.offset] !== 123) return this.value()
    return this.object(key => {
      if (key === 'totalTokens') return this.value()
      this.skip()
    })
  }
  project(capturePreview: boolean): RecordValue {
    return this.object(key => {
      if (['type', 'version', 'id', 'cwd', 'timestamp', 'name'].includes(key)) return this.value()
      if (key === 'usage') return this.usage()
      if (key === 'message') {
        let content: [number, number] | undefined
        const message = this.object(field => {
          if (['role', 'timestamp', 'provider', 'api', 'responseId', 'toolCallId', 'widgetKey', 'widgetLines'].includes(field)) {
            if (field === 'widgetKey' || field === 'widgetLines') { this.skip(); return true }
            return this.value()
          }
          if (field === 'usage') return this.usage()
          const start = this.offset
          this.skip()
          if (field === 'content' && capturePreview) content = [start, this.offset]
        })
        if (content && message.role === 'user' && !Object.hasOwn(message, 'widgetKey') && !Object.hasOwn(message, 'widgetLines')) {
          const end = this.offset
          this.offset = content[0]
          message.content = this.content(content[1])
          this.offset = end
        }
        return message
      }
      this.skip()
    })
  }
}

/** SDK whole-file reported total, using only usage-bearing native identities.
 * Independent usage/summary entries stay distinct; provider responses and tool
 * results use their explicit IDs. Transcript content never enters a digest.
 */
export class MetadataTokens {
  private readonly entries = new Map<string, string>()
  private readonly events = new Map<string, number | undefined>()
  private total = 0
  private known = true
  private header = false

  consume(entry: RecordValue): void {
    if (entry.type === 'session') {
      if (this.header || (entry.version !== 2 && entry.version !== 3)
        || !text(entry.id) || !text(entry.cwd) || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) this.known = false
      this.header = true
      return
    }
    let usage: unknown, event: string | undefined, required = false
    if (entry.type === 'message' && record(entry.message)) {
      const message = entry.message
      if (message.role === 'assistant') {
        required = true
        usage = message.usage
        if (text(message.responseId) && text(message.provider) && text(message.api)) {
          event = JSON.stringify(['assistant', message.provider, message.api, message.responseId])
        } else if (message.responseId !== undefined) this.known = false
      } else if (message.role === 'toolResult') {
        usage = message.usage
        if (text(message.toolCallId)) event = JSON.stringify(['toolResult', message.toolCallId])
        else if (usage !== undefined) this.known = false
      } else if (message.usage !== undefined) this.known = false
    } else if (entry.type === 'usage' || entry.type === 'compaction' || entry.type === 'branch_summary') {
      required = entry.type === 'usage'
      usage = entry.usage
    } else if (entry.usage !== undefined) this.known = false
    if (usage === undefined && !required && !event) return
    const count = record(usage) ? usage.totalTokens : undefined
    if (usage !== undefined || required) {
      if (typeof count !== 'number' || !Number.isSafeInteger(count) || count < 0) { this.known = false; return }
    }
    if (!text(entry.id)) { this.known = false; return }
    const signature = JSON.stringify([entry.type, record(entry.message) ? entry.message.role : null, event ?? null, count ?? null])
    const previous = this.entries.get(entry.id)
    if (previous !== undefined) {
      if (previous !== signature) this.known = false
      return
    }
    this.entries.set(entry.id, signature)
    if (event) {
      if (this.events.has(event)) {
        if (this.events.get(event) !== count) this.known = false
        return
      }
      this.events.set(event, count as number | undefined)
    }
    this.total += (count as number | undefined) ?? 0
    if (!Number.isSafeInteger(this.total)) this.known = false
  }

  value(): number | undefined { return this.header && this.known ? this.total : undefined }
}

/** One physical traversal, linear concatenation for giant physical lines. */
export async function scanMetadataLines(
  handle: { read(buffer: Buffer, offset: number, length: number, position: null): Promise<{ bytesRead: number }> },
  consume: (line: Buffer) => void, yieldRead?: () => Promise<void>
): Promise<{ bytes: number; complete: boolean }> {
  let chunk = Buffer.allocUnsafe(256 * 1024)
  const pending: Buffer[] = []
  let pendingBytes = 0, bytes = 0
  for (;;) {
    const { bytesRead } = await handle.read(chunk, 0, chunk.length, null)
    if (!bytesRead) break
    bytes += bytesRead
    const data = chunk.subarray(0, bytesRead)
    let start = 0
    for (let end = data.indexOf(10); end !== -1; end = data.indexOf(10, start)) {
      const segment = data.subarray(start, end)
      const line = pendingBytes ? Buffer.concat([...pending, segment], pendingBytes + segment.length) : segment
      if (line.length && line.some(byte => byte > 32)) consume(line)
      pending.length = 0; pendingBytes = 0; start = end + 1
    }
    if (start < data.length) {
      // A whole block inside one giant line can move directly to the join.
      if (!start && bytesRead === chunk.length) {
        pending.push(chunk)
        chunk = Buffer.allocUnsafe(chunk.length)
      } else pending.push(Buffer.from(data.subarray(start)))
      pendingBytes += data.length - start
    }
    await yieldRead?.()
  }
  if (pendingBytes) consume(Buffer.concat(pending, pendingBytes))
  return { bytes, complete: pendingBytes === 0 }
}
