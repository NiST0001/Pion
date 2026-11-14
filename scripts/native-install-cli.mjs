// Importing this module never executes maintenance.
import { readFile } from 'node:fs/promises'
import { isAbsolute, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { createNativeInstaller } from './native-install.mjs'

export async function main(argv = process.argv.slice(2), ports = {}) {
  let action = 'plan', config, authorized = false, selected = false
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    if (arg === '--config' && config === undefined) config = argv[++i]
    else if (arg === '--authorize-local-maintenance' && !authorized) authorized = true
    else if (['--plan', '--install', '--upgrade', '--uninstall'].includes(arg) && !selected) { action = arg.slice(2); selected = true }
    else throw new Error('Invalid maintenance arguments')
  }
  if (typeof config !== 'string' || !isAbsolute(config) || resolve(config) !== config) throw new Error('Explicit absolute config required')
  if (action !== 'plan' && !authorized) throw new Error('Explicit local maintenance authorization required')
  const options = JSON.parse(await (ports.readFile ?? readFile)(config, 'utf8'))
  const installer = ports.installer ?? createNativeInstaller()
  return action === 'plan' ? installer.inspect(options) : installer[action](options)
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().then(result => { process.stdout.write(JSON.stringify(result) + '\n') }, () => {
    process.stderr.write('Native maintenance refused; inspect retained state\n'); process.exitCode = 1
  })
}
