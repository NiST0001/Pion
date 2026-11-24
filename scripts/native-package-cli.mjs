#!/usr/bin/env node
import { pathToFileURL } from 'node:url'
import { absolutePath, buildNativeService, checkNativeCandidate, inspectNativePlan, prepareNativeCandidate, readCandidateFile } from './native-package.mjs'

export function parseNativePackageArgs(args) {
  const result = { mode: 'inspect' }
  let selected = false
  for (let index = 0; index < args.length; index++) {
    const flag = args[index]
    if (['--inspect', '--prepare', '--check', '--build'].includes(flag)) {
      if (selected) throw new Error('Select one explicit mode')
      selected = true; result.mode = flag.slice(2)
    } else if (flag === '--authorize-build' && result.authorizeBuild === undefined) result.authorizeBuild = true
    else if (['--config', '--candidate'].includes(flag) && result[flag.slice(2)] === undefined) {
      result[flag.slice(2)] = absolutePath(args[++index])
    } else if (flag === '--manifest-sha256' && result.expectedManifestSha256 === undefined) {
      const digest = args[++index]
      if (!/^[a-f0-9]{64}$/.test(digest ?? '')) throw new Error('Expected lowercase manifest SHA-256')
      result.expectedManifestSha256 = digest
    } else throw new Error('Unknown/duplicate argument')
  }
  if (result.mode === 'build' && result.authorizeBuild !== true) throw new Error('--build requires --authorize-build')
  if (result.mode !== 'build' && result.authorizeBuild) throw new Error('--authorize-build belongs to --build only')
  if (result.mode !== 'check' && result.expectedManifestSha256) throw new Error('--manifest-sha256 belongs to --check only')
  if (result.mode === 'check' ? (!result.candidate || result.config) : (result.candidate || (selected && !result.config))) throw new Error('Explicit mode input required')
  return result
}
export async function nativePackageCli(args) {
  const options = parseNativePackageArgs(args)
  if (!options.config && options.mode === 'inspect') return { mode: 'inspect-plan', status: 'pending', release: 'blocked',
    message: 'No explicit input; no candidate IO or OS probe performed' }
  if (options.mode === 'check') return checkNativeCandidate(options.candidate, options)
  const plan = JSON.parse((await readCandidateFile(options.config)).toString('utf8'))
  if (options.mode === 'build') return buildNativeService({ ...plan, authorizeBuild: options.authorizeBuild })
  return options.mode === 'prepare' ? prepareNativeCandidate(plan) : inspectNativePlan(plan)
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { console.log(JSON.stringify(await nativePackageCli(process.argv.slice(2)), null, 2)) }
  catch (error) { console.error(`Native candidate: ${error.message}`); process.exitCode = 1 }
}
