#!/usr/bin/env node
// Explicit candidate action only. Import and --plan never launch or inspect candidate bytes.
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { launchNativeCandidate, prepareNativeLaunch } from './native-launch.mjs'

export function parseNativeLaunchArgs(args) {
  const names = { '--candidate': 'candidate', '--user-data': 'userData', '--sdk-agent-dir': 'sdkAgentDir',
    '--legacy-root': 'legacyRoot', '--actual-home': 'actualHome', '--cwd': 'cwd', '--mode': 'mode',
    '--notification-executable': 'notificationExecutable' }
  const options = {}, seen = new Set()
  let action
  for (let index = 0; index < args.length; index++) {
    const flag = args[index]
    if (flag === '--plan' || flag === '--launch') {
      if (action) throw new Error('Exactly one explicit --plan or --launch action required')
      action = flag.slice(2)
    } else {
      const key = names[flag]
      if (!key || seen.has(key) || typeof args[index + 1] !== 'string' || args[index + 1].startsWith('--')) throw new Error('Unknown, duplicate or missing launch argument')
      seen.add(key); options[key] = args[++index]
    }
  }
  if (!action && args.length) throw new Error('Explicit --plan or --launch required with paths')
  return { action: action ?? 'pending', options }
}

export async function nativeLaunchCli(args, dependencies) {
  const { action, options } = parseNativeLaunchArgs(args)
  if (action === 'pending') return { action, status: 'pending', release: 'blocked', next: 'Explicit --plan or --launch with independent absolute roots required' }
  const plan = prepareNativeLaunch(options)
  if (action === 'plan') return plan
  const running = await launchNativeCandidate(plan, dependencies)
  // Window closure uses the original Root shutdown; there is deliberately no stop/kill shim.
  return { action: 'launch', ...(await running.settled), scope: running.scope }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const result = await nativeLaunchCli(process.argv.slice(2))
    console.log(JSON.stringify(result, null, 2))
    if (result.action === 'launch' && result.status !== 'process-closed') process.exitCode =
      Number.isInteger(result.exit?.code) && result.exit.code > 0 && result.exit.code <= 255 ? result.exit.code : 1
  } catch (error) {
    console.error(`[oneiron-native] ${error.message}`)
    process.exitCode = 1
  }
}
