import { execFile } from 'node:child_process'
import { randomBytes, randomInt } from 'node:crypto'
import { mkdir, readFile, unlink, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { promisify } from 'node:util'
import type { Client } from 'pg'
import type { BotSettings } from '../../shared/bots'
import { writeAtomicJson } from '../atomic-json-file'
import { initializeCognition, initializeCore } from '../bots/postgres-schema'
import type { BotPaths } from '../bots/storage-layout'

// Development bundles live outside Git. Load pg only when opening a Bot.
const runtimeRoot = resolve(process.env.PION_BOT_RUNTIME_ROOT ?? process.cwd())
const require = createRequire(import.meta.url)
export const assets = join(runtimeRoot, 'runtime-assets', 'stage2')
const run = promisify(execFile)
const password = () => randomBytes(32).toString('hex')
type Database = 'pion_core' | 'pion_cognition' | 'pion_memory' | 'postgres'
type Passwords = Record<Database, string>

export async function transaction<T>(db: Client, operation: () => Promise<T>): Promise<T> {
  await db.query('BEGIN')
  try {
    const result = await operation()
    await db.query('COMMIT')
    return result
  } catch (error) {
    await db.query('ROLLBACK')
    throw error
  }
}

/** One physical cluster per Bot. pg_ctl waits for the actual postmaster. */
export class PostgresRuntime {
  private readonly port = randomInt(49152, 65536)
  private readonly data: string
  private readonly file: string
  private readonly Client: typeof Client
  private passwords!: Passwords
  private running = false
  private readonly env = { ...process.env, LC_ALL: 'C', LD_LIBRARY_PATH: join(assets, 'postgres', 'lib') }

  constructor(readonly paths: BotPaths) {
    this.data = join(paths.postgres, 'data')
    this.file = join(paths.postgres, 'owner.json')
    // The installed app keeps dependencies next to its service chunks. A dev
    // checkout can also use the pg installation beside an explicit asset root.
    this.Client = require(require.resolve('pg', { paths: [import.meta.dirname, runtimeRoot] })).Client
  }

  async connect(database: Database, admin = false) {
    const user = admin ? 'pion_host' : database
    const db = new this.Client({ host: '127.0.0.1', port: this.port, user, database,
      password: this.passwords[admin ? 'postgres' : database] })
    await db.connect()
    return db
  }

  async use<T>(database: Database, operation: (db: Client) => Promise<T>, admin = false) {
    const db = await this.connect(database, admin)
    try { return await operation(db) } finally { await db.end() }
  }

  private async execute(name: 'initdb' | 'pg_ctl', args: string[]) {
    const file = join(assets, 'postgres', 'bin', name)
    try {
      await run(file, args, { env: this.env })
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      throw new Error(`找不到智能体数据库程序：${file}。请安装智能体运行包，或将 PION_BOT_RUNTIME_ROOT 指向包含 runtime-assets 的目录后重启 Oneiron。`)
    }
  }

  async start(createMode?: BotSettings['mode']) {
    if (createMode) {
      await mkdir(this.paths.postgres)
      const pass = join(this.paths.postgres, 'admin.password')
      this.passwords = { postgres: password(), pion_core: password(), pion_memory: password(), pion_cognition: password() }
      await writeFile(pass, this.passwords.postgres + '\n')
      try {
        await this.execute('initdb', ['-D', this.data, '-U', 'pion_host', '--pwfile', pass,
          '--auth=scram-sha-256', '--encoding=UTF8', '--locale=C'])
      } finally { await unlink(pass) }
      await writeAtomicJson(this.file, this.passwords)
    } else this.passwords = JSON.parse(await readFile(this.file, 'utf8'))
    await this.execute('pg_ctl', ['-D', this.data, '-l', join(this.paths.postgres, 'postgres.log'), '-w', '-o',
      `-p ${this.port} -h 127.0.0.1 -c unix_socket_directories= -c shared_buffers=32MB -c jit=off`, 'start'])
    this.running = true
    try {
      if (createMode) {
        await this.provision('pion_core')
        await this.provision('pion_memory')
        await this.use('pion_core', initializeCore)
        if (createMode === 'cognition') {
          await this.provision('pion_cognition')
          await this.use('pion_cognition', initializeCognition, true)
        }
      }
      return this
    } catch (error) { await this.shutdown(); throw error }
  }

  private async provision(name: Database) {
    const secret = this.passwords[name]
    await this.use('postgres', async db => {
      await db.query(`CREATE ROLE ${name} LOGIN PASSWORD '${secret}'`)
      await db.query(`CREATE DATABASE ${name} OWNER ${name} TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'C' LC_CTYPE 'C'`)
    }, true)
  }

  // Hindsight initializes its schema on first use, after these extensions.
  async prepareMemory() {
    await this.use('pion_memory', db => db.query(`CREATE EXTENSION IF NOT EXISTS vector;
      CREATE EXTENSION IF NOT EXISTS pg_trgm; CREATE EXTENSION IF NOT EXISTS btree_gin`), true)
  }

  async shutdown() {
    if (!this.running) return
    await this.execute('pg_ctl', ['-D', this.data, '-m', 'fast', '-w', 'stop'])
    this.running = false
  }
}
