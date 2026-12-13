import { randomUUID } from 'node:crypto'
import type { TerminalService } from '../../../main/terminal-service'
import type { TerminalSnapshot } from '../../../shared/terminal'
import { jsonStringEnd } from '../../../shared/json-string'
import { NATIVE_P6_TERMINAL_OPERATIONS, parseNativeTerminalInput,
  type NativeTerminalOperation, type NativeTerminalOperations, type NativeTerminalOutput,
  type NativeTerminalResponse, type NativeTerminalSummary } from '../../../shared/desktop-protocol/native-p6-terminal'
import { nativeBusinessHeadroom, type NativeBusinessContext, type NativeBusinessDomain } from './types'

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
  function page(context: NativeBusinessContext, terminalId: string, replay: Replay, initial: boolean): NativeTerminalOutput {
    const payload: NativeTerminalOutput = { kind: 'output', terminalId, sequence: replay.sequence, data: '',
      reset: initial && replay.reset, lostOutput: initial && replay.lostOutput, exitCode: replay.exitCode, cursor: null }
    // The final null replaces a quoted UUID. Small deltas always fit even
    // with six-byte escapes, so only scan larger ones.
    const cursorBytes = 36 + 2 - 'null'.length
    const available = nativeBusinessHeadroom(context, 'terminal', 'read', payload)
    const start = replay.offset
    const end = replay.data.length - start <= available / 6 ? replay.data.length
      : jsonStringEnd(replay.data, start, available - cursorBytes, cursorBytes)
    payload.data = replay.data.slice(start, end)
    if (end < replay.data.length) {
      replay.offset = end
      payload.cursor = replay.token = randomUUID()
      replays.set(terminalId, replay)
    } else replays.delete(terminalId)
    return payload
  }
  async function run(operation: NativeTerminalOperation, args: NativeTerminalOperations[NativeTerminalOperation], context: NativeBusinessContext): Promise<NativeTerminalResponse> {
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
      return { kind: 'opened', terminal: summary(terminal) }
    }
    const terminalId = (args as { terminalId: string }).terminalId
    if (operation === 'read') {
      const v = args as NativeTerminalOperations['read']
      // Ownership/existence is rechecked even while continuing a frozen replay.
      if (v.cursor) {
        ports.service.ownedId(ports.ownerId, terminalId)
        const replay = replays.get(terminalId)
        if (!replay || replay.token !== v.cursor || replay.after !== v.after) throw new Error('terminal.invalid-cursor')
        return page(context, terminalId, replay, false)
      }
      if (replays.has(terminalId)) throw new Error('terminal.cursor-required')
      const result = ports.service.readSince(ports.ownerId, terminalId, v.after)
      // Freeze this exact delta/reset and its flags until every suffix is consumed.
      return page(context, terminalId, { token: '', after: v.after, sequence: result.sequence,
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
    return { kind: 'closed', terminalId }
  }
  return {
    domain: 'terminal', operations: NATIVE_P6_TERMINAL_OPERATIONS,
    captureLane(operation, args) {
      ports.assertCurrent()
      if (retired) throw new Error('terminal.retired-or-owner')
      if (operation === 'open' || operation === 'snapshot') return `terminal:${operation}`
      const id = (args as { terminalId?: string } | null)?.terminalId
      if (!id) throw new Error('terminal.invalid-input')
      return `terminal:${operation}:${ports.service.ownedId(ports.ownerId, id)}`
    },
    execute(operation, args, context) {
      live(context)
      const parsed = parseNativeTerminalInput(operation as NativeTerminalOperation, args)
      // Read/input/resize/close are separate lanes. A real pending close never
      // blocks another terminal's input or consumes a synthetic completion.
      const key = operation === 'open' ? 'open' : `${operation}:${'terminalId' in parsed ? parsed.terminalId : ''}`
      if (lanes.has(key)) throw new Error('terminal.pending')
      lanes.add(key)
      const task = run(operation as NativeTerminalOperation, parsed, context)
        .then(result => { if (operation === 'read' || operation === 'snapshot') live(context); return result })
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
