import type { Readable, Writable } from 'node:stream'
import { FrameDecoder, encodeFrame } from '../../../src/host/frame-codec'
import { PROFILE_FRAME_BYTES } from '../../../src/host/profile-pipe'
import { PROFILE_HELLO } from '../../../src/shared/desktop-protocol/profile'

/** Synthetic test peer; never selects a real profile or starts an SDK runtime. */
export class ProfilePipePeer {
  private readonly decoder: FrameDecoder
  private readonly messages: Record<string, unknown>[] = []
  private readonly waiters: { resolve(value: Record<string, unknown>): void; reject(error: Error): void }[] = []
  private error?: Error
  constructor(read: Readable, private readonly write: Writable, private readonly frameBytes = PROFILE_FRAME_BYTES) {
    this.decoder = new FrameDecoder(frameBytes)
    const fail = () => {
      this.error ??= new Error('Fixture peer closed')
      for (const waiter of this.waiters.splice(0)) waiter.reject(this.error)
    }
    read.on('error', fail); read.on('end', fail); read.on('close', fail)
    write.on('error', fail)
    read.on('data', (chunk: Buffer) => {
      try {
        let offset = 0
        while (offset < chunk.length) {
          const result = this.decoder.read(chunk.subarray(offset))
          offset += result.bytesRead
          if (result.frame) {
            const value = JSON.parse(Buffer.from(result.frame).toString('utf8')) as Record<string, unknown>
            const waiter = this.waiters.shift()
            if (waiter) waiter.resolve(value); else this.messages.push(value)
          }
        }
      } catch { fail() }
    })
  }
  next(): Promise<Record<string, unknown>> {
    const value = this.messages.shift()
    if (value) return Promise.resolve(value)
    if (this.error) return Promise.reject(this.error)
    return new Promise((resolve, reject) => this.waiters.push({ resolve, reject }))
  }
  text(text: string): Promise<void> {
    return new Promise((resolve, reject) => this.write.write(encodeFrame(Buffer.from(text), this.frameBytes), error => error ? reject(error) : resolve()))
  }
  send(value: unknown): Promise<void> { return this.text(JSON.stringify(value)) }
  async handshake(): Promise<void> {
    await this.text(PROFILE_HELLO)
    if ((await this.next()).kind !== 'desktop-hello') throw new Error('Fixture hello missing')
    const selected = await this.next()
    if (selected.kind !== 'desktop-selected' || selected.major !== 1 || selected.minor !== 0
      || JSON.stringify(selected.families) !== '["control","profile-settings"]') throw new Error('Fixture negotiation mismatch')
    await this.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['control', 'profile-settings'] })
    if ((await this.next()).kind !== 'ready') throw new Error('Fixture readiness missing')
  }
}
