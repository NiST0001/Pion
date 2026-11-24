// Candidate launcher source. Imports and plan construction perform no I/O or probes.
import { spawn } from 'node:child_process'
import { lstat, realpath } from 'node:fs/promises'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { absolutePath, buildNativeArtifactLayout, checkNativeCandidate, inspectNativePlan, RELEASE_BLOCKERS, validateNativeManifest } from './native-package.mjs'

const fail = message => { throw new Error(message) }
const inside = (root, path) => { const rel = relative(root, path); return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel)) }
const overlaps = (a, b) => inside(a, b) || inside(b, a)
const path = value => resolve(absolutePath(value))
const freeze = value => {
  if (value && typeof value === 'object') { Object.values(value).forEach(freeze); Object.freeze(value) }
  return value
}
const blockers = () => [...RELEASE_BLOCKERS, 'G4/G5/G6/G7 acceptance, fonts and release approval remain outstanding']

/** All roots are explicit; legacyRoot identifies the old client's data boundary. */
export function prepareNativeLaunch({ candidate, userData, sdkAgentDir, legacyRoot, actualHome, cwd, mode = 'read-only', notificationExecutable }) {
  if (!['read-only', 'interactive'].includes(mode)) fail('Explicit read-only or interactive mode required')
  const roots = { candidate: path(candidate), userData: path(userData), sdkAgentDir: path(sdkAgentDir), legacyRoot: path(legacyRoot) }
  if (overlaps(roots.userData, roots.sdkAgentDir) || [roots.userData, roots.sdkAgentDir].some(root =>
    overlaps(root, roots.candidate) || overlaps(root, roots.legacyRoot))) fail('Independent candidate/profile/SDK/legacy boundaries required')
  if (overlaps(roots.candidate, roots.legacyRoot)) fail('Candidate must be separate from legacy root')
  if (notificationExecutable !== undefined && mode !== 'interactive') fail('Read-only launch excludes system helpers')
  return freeze({ schemaVersion: 1, action: 'launch-plan', status: 'pending', ...roots, mode,
    ...(cwd === undefined ? {} : { cwd: path(cwd) }),
    ...(actualHome === undefined ? {} : { actualHome: path(actualHome) }),
    ...(notificationExecutable === undefined ? {} : { notificationExecutable: path(notificationExecutable) }),
    release: 'blocked', blockers: blockers(),
    effects: ['explicit launch checks candidate bytes only, then starts GPUI', 'no installation, migration, credential copying or default-client change'] })
}

/** Display connections only. HOME is a separately supplied actual user home, never a credential root. */
export function nativeLaunchEnvironment(inherited = {}, actualHome, notificationExecutable) {
  const allowed = ['LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_DATA_DIRS',
    'FONTCONFIG_PATH', 'FONTCONFIG_FILE', 'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH']
  if (notificationExecutable !== undefined) allowed.push('DBUS_SESSION_BUS_ADDRESS')
  const env = Object.fromEntries(allowed.filter(key => typeof inherited[key] === 'string').map(key => [key, inherited[key]]))
  if (actualHome !== undefined) env.HOME = path(actualHome)
  return env
}

/** Pure argv after a checked manifest; config/auth roots remain independent from code roots. */
function inspectLaunchManifest(root, manifest) {
  validateNativeManifest(manifest)
  inspectNativePlan({ ...manifest, output: join(dirname(root), '.native-launch-unused'),
    files: manifest.files.map(file => ({ ...file, source: join(root, file.path) })) })
}

export function nativeLaunchCommand(plan, manifest) {
  const checked = prepareNativeLaunch(plan)
  inspectLaunchManifest(checked.candidate, manifest)
  const layout = buildNativeArtifactLayout({ root: checked.candidate, platform: manifest.platform, pty: manifest.pty.status === 'candidate' })
  const argv = ['--node', layout.nodeExecutable, '--sidecar', layout.entries['diagnostic-sidecar'],
    '--read-only-entry', layout.entries['agent-sidecar'], '--read-only-user-data', checked.userData,
    '--read-only-sdk-agent-dir', checked.sdkAgentDir, '--read-only-runtime-entry', layout.entries['agent-runtime']]
  if (checked.cwd !== undefined) argv.push('--read-only-cwd', checked.cwd)
  const aiRoot = 'service/node_modules/@earendil-works/pi-ai'
  if (manifest.files.some(file => file.path === `${aiRoot}/package.json` && file.component === 'sdk')) {
    argv.push('--catalog-coding-root', layout.sdkCodeRoot, '--catalog-ai-root', join(checked.candidate, aiRoot))
  }
  if (checked.mode === 'interactive') {
    argv.push('--interactive')
    // checkNativeCandidate checks the private P6 manifest against exactly manifest.node.
    if (layout.nodePtyRoot) argv.push('--node-pty-root', layout.nodePtyRoot)
    if (checked.notificationExecutable) argv.push('--notification-executable', checked.notificationExecutable)
  }
  return freeze({ executable: layout.gpuiExecutable, argv, layout })
}

// Resolve existing parents without creating profiles; aliases into old data/candidate are rejected.
async function canonicalFuture(value) {
  try { return await realpath(value) } catch (error) {
    if (error.code !== 'ENOENT') throw error
    const entry = await lstat(value).catch(failure => { if (failure.code !== 'ENOENT') throw failure })
    if (entry) fail('Unresolved existing path identity refused')
    const parent = dirname(value)
    if (parent === value) throw error
    return join(await canonicalFuture(parent), relative(parent, value))
  }
}

/** Explicit execution only. No binary probe, build, install, kill, restart or cleanup API. */
export async function launchNativeCandidate(input, { checkCandidate = checkNativeCandidate, processFactory = spawn,
  inheritedEnvironment = process.env, hostPlatform = process.platform, hostArch = process.arch, resolvePath = canonicalFuture } = {}) {
  const plan = prepareNativeLaunch(input)
  const canonical = Object.fromEntries(await Promise.all(['candidate', 'userData', 'sdkAgentDir', 'legacyRoot'].map(async key => [key, await resolvePath(plan[key])])))
  prepareNativeLaunch({ ...plan, ...canonical })
  const checked = await checkCandidate(plan.candidate)
  if (checked.status !== 'candidate-bytes-checked') fail('Full candidate byte/ABI metadata check required')
  if (checked.manifest.platform !== hostPlatform || checked.manifest.arch !== hostArch) fail('Candidate target differs from launcher host')
  // Current runtime route is the Linux Wayland source candidate only.
  const env = nativeLaunchEnvironment(inheritedEnvironment, plan.actualHome, plan.notificationExecutable)
  if (hostPlatform !== 'linux' || !env.WAYLAND_DISPLAY || !env.XDG_RUNTIME_DIR) fail('Linux Wayland candidate route required; other runtime targets pending')
  const command = nativeLaunchCommand(plan, checked.manifest)
  const child = processFactory(command.executable, [...command.argv], { env, cwd: plan.cwd ?? plan.candidate, shell: false, stdio: ['ignore', 'pipe', 'pipe'] })
  const state = { status: 'unknown', exit: null, close: null, errors: [], stdio: [], release: 'blocked' }
  let finish
  const settled = new Promise(resolve => { finish = resolve })
  const receipt = () => structuredClone(state)
  const update = () => {
    if (state.close && state.stdio.every(stream => stream.closed)) {
      state.status = [1, 2].every(index => state.stdio.some(stream => stream.index === index && stream.closed)) &&
        state.exit && state.exit.code === 0 && state.exit.signal === null && state.close.code === 0 &&
        state.close.signal === null && state.errors.length === 0 ? 'process-closed' : 'unknown'
      finish(receipt())
    }
  }
  for (const [index, stream] of (child.stdio ?? []).entries()) {
    if (!stream) continue
    const observed = { index, closed: false }
    state.stdio.push(observed)
    stream.on('error', error => { state.errors.push({ source: `stdio:${index}`, code: error.code ?? 'unknown' }) })
    stream.once('close', () => { observed.closed = true; update() })
    // Drain output without logging content or interpreting provider/SDK status.
    if (index > 0) stream.resume?.()
  }
  child.on('error', error => { state.errors.push({ source: 'child', code: error.code ?? 'unknown' }) })
  child.once('exit', (code, signal) => { state.exit = { code, signal }; update() })
  child.once('close', (code, signal) => { state.close = { code, signal }; update() })
  return { child, command, receipt, settled, scope: 'GPUI child/stdio only; business shutdown belongs to original Root and Node owner' }
}

/** Immutable side-by-side proposal only. No caller-provided acceptance facts can enable apply/release. */
export function planNativeInstallation({ candidate, prefix, versionDirectory, legacyRoot, userData, sdkAgentDir, manifest }) {
  const launch = prepareNativeLaunch({ candidate, legacyRoot, userData, sdkAgentDir })
  inspectLaunchManifest(launch.candidate, manifest)
  const destination = path(versionDirectory), root = path(prefix)
  if (!inside(root, destination) || destination === root || [launch.candidate, launch.legacyRoot, launch.userData, launch.sdkAgentDir].some(other => overlaps(root, other))) fail('Explicit new independent native prefix/version directory required')
  return freeze({ action: 'installation-plan', status: 'blocked', release: 'blocked', prefix: root, versionDirectory: destination,
    launcherName: 'pion-native', source: launch.candidate,
    files: ['native-runtime.manifest.json', ...manifest.files.map(file => file.path)].map(file => ({ source: join(launch.candidate, file), destination: join(destination, file) })),
    preserve: ['pion/Electron launcher', 'default desktop entry', 'all user profiles, SDK sessions, credentials, guest partitions and old versions'],
    blockers: blockers(), apply: 'unavailable; separate authorization and implementation required' })
}

/** Proposed removal list is bounded to this manifest's program tree; never data or other versions. */
export function planNativeUninstall(options) {
  const install = planNativeInstallation(options)
  return freeze({ action: 'uninstall-plan', status: 'blocked', release: 'blocked', versionDirectory: install.versionDirectory,
    files: install.files.map(file => file.destination), preserve: [...install.preserve], blockers: blockers(),
    apply: 'unavailable; ownership/bytes and separate authorization required before any removal' })
}
