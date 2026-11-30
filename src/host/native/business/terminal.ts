import { randomUUID } from 'node:crypto'
import type { TerminalService } from '../../../main/terminal-service'
import type { TerminalSnapshot } from '../../../shared/terminal'
import { NATIVE_P6_TERMINAL_OPERATIONS, NATIVE_TERMINAL_PAGE_BYTES, parseNativeTerminalInput,
  type NativeTerminalOperation, type NativeTerminalOperations, type NativeTerminalOutput,
  type NativeTerminalResponse, type NativeTerminalSummary } from '../../../shared/desktop-protocol/native-p6-terminal'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'

export interface NativeP6TerminalPorts {
  service: TerminalService
  available?: boolean
  ownerId: number
  assertCurrent(): void
  assertCwd(cwd: string): void | (() => void) | Promise<void | (() => void)>
}
interface Replay {
  token: string; after: number; sequence: number; data: string; offset: number; exitCode: number | null
  reset: boolean; lostOutput: boolean
}
const summary = (s: TerminalSnapshot): NativeTerminalSummary => ({ terminalId: s.id, cwd: s.cwd,
  shell: s.shell, sequence: s.sequence, exitCode: s.exitCode ?? null })

/** Composition binds a private owner sink (never forwards TerminalData to G1),
 * and later calls service.shutdown(). This adapter owns only pull cursors/work.
 * Each lane remains occupied until its original admitted Promise settles.
 */
export function createNativeP6TerminalDomain(ports: NativeP6TerminalPorts): NativeBusinessDomain {
  let retired = false
  const replays = new Map<string, Replay>()
  const lanes = new Set<string>()
  const pending = new Set<Promise<unknown>>()
  function live(context: NativeBusinessContext): void {
    if (retired || context.target !== null || context.ownerId !== ports.ownerId) throw new Error('terminal.retired-or-owner')
    context.assertCurrent(); ports.assertCurrent()
  }
  function page(terminalId: string, replay: Replay, initial: boolean): NativeTerminalOutput {
    // Leave envelope headroom under the 96 KiB business budget even when
    // every byte needs six JSON escape bytes (terminal control characters).
    // Iterate code points, not UTF-16 units. An update may span many packets.
    const pageBytes = NATIVE_TERMINAL_PAGE_BYTES - 1024
    let data = '', bytes = 0, consumed = 0
    for (const char of replay.data.slice(replay.offset)) {
      const length = Buffer.byteLength(char, 'utf8')
      if (bytes + length > pageBytes) break
      data += char; bytes += length; consumed += char.length
    }
    replay.offset += consumed
    replays.delete(terminalId)
    let cursor: string | null = null
    if (replay.offset < replay.data.length) {
      replay.token = randomUUID(); cursor = replay.token
      replays.set(terminalId, replay)
      // Match the core's 8 live + 8 exited bound; stale LRU receipts never
      // accumulate across natural-exit/reopen cycles. Eviction is explicit:
      // an old cursor fails and the caller starts a fresh reset replay.
      if (replays.size > 16) replays.delete(replays.keys().next().value!)
    }
    return { kind: 'output', terminalId, sequence: replay.sequence, data, reset: initial && replay.reset,
      lostOutput: initial && replay.lostOutput, exitCode: replay.exitCode, cursor }
  }
  async function run(operation: NativeTerminalOperation, input: unknown, context: NativeBusinessContext): Promise<NativeTerminalResponse> {
    live(context)
    const args = parseNativeTerminalInput(operation, input)
    if (operation === 'snapshot') {
      return { kind: 'snapshot', available: ports.available !== false, terminals: ports.service.snapshots(ports.ownerId).map(summary) }
    }
    if (operation !== 'read' && ports.available === false) throw new Error('terminal.unavailable: PTY runtime unavailable')
    if (operation === 'open') {
      const v = args as NativeTerminalOperations['open']
      let capturedCwd: (() => void) | undefined
      const terminal = await ports.service.open(ports.ownerId, v.cwd, v.cols, v.rows, {
        assertCwd: async cwd => {
          const guard = await ports.assertCwd(cwd)
          if (typeof guard === 'function') capturedCwd = guard
        },
        assertCurrent: () => { live(context); capturedCwd?.() }
      })
      live(context)
      return { kind: 'opened', terminal: summary(terminal) }
    }
    const terminalId = (args as { terminalId: string }).terminalId
    if (operation === 'read') {
      const v = args as NativeTerminalOperations['read']
      // Ownership/existence is rechecked even while continuing a frozen replay.
      if (v.cursor) {
        ports.service.snapshot(ports.ownerId, terminalId)
        const replay = replays.get(terminalId)
        if (!replay || replay.token !== v.cursor || replay.after !== v.after) throw new Error('terminal.invalid-cursor')
        return page(terminalId, replay, false)
      }
      if (replays.has(terminalId)) throw new Error('terminal.cursor-required')
      const result = ports.service.readSince(ports.ownerId, terminalId, v.after)
      // Freeze this exact delta/reset and its flags until every suffix is consumed.
      return page(terminalId, { token: '', after: v.after, sequence: result.sequence,
        data: result.data, offset: 0, exitCode: result.exitCode ?? null,
        reset: result.reset, lostOutput: result.lostOutput }, true)
    }
    if (operation === 'write') {
      ports.service.write(ports.ownerId, terminalId, (args as NativeTerminalOperations['write']).data)
      return { kind: 'written', terminalId }
    }
    if (operation === 'resize') {
      const v = args as NativeTerminalOperations['resize']
      ports.service.resize(ports.ownerId, terminalId, v.cols, v.rows)
      return { kind: 'resized', terminalId }
    }
    await ports.service.closeAndWait(ports.ownerId, terminalId)
    replays.delete(terminalId)
    live(context)
    return { kind: 'closed', terminalId }
  }
  return {
    domain: 'terminal', operations: NATIVE_P6_TERMINAL_OPERATIONS,
    captureLane(operation, args) {
      ports.assertCurrent()
      if (retired) throw new Error('terminal.retired-or-owner')
      const input = parseNativeTerminalInput(operation as NativeTerminalOperation, args)
      if (!('terminalId' in input)) return `terminal:${operation}`
      const source = ports.service.snapshot(ports.ownerId, input.terminalId)
      return `terminal:${operation}:${source.id}`
    },
    parse(operation, args) { return parseNativeTerminalInput(operation as NativeTerminalOperation, args) },
    execute(operation, args, context) {
      live(context)
      const parsed = parseNativeTerminalInput(operation as NativeTerminalOperation, args)
      // Read/input/resize/close are separate lanes. A real pending close never
      // blocks another terminal's input or consumes a synthetic completion.
      const key = operation === 'open' ? 'open' : `${operation}:${'terminalId' in parsed ? parsed.terminalId : ''}`
      if (lanes.has(key)) throw new Error('terminal.pending')
      lanes.add(key)
      const task = run(operation as NativeTerminalOperation, parsed, context)
        .then(result => { live(context); return result })
        .finally(() => { lanes.delete(key) })
      pending.add(task)
      void task.then(() => pending.delete(task), () => pending.delete(task))
      return task
    },
    retire() { retired = true; replays.clear() },
    async shutdown() {
      retired = true; replays.clear()
      await Promise.allSettled([...pending])
    }
  }
}
