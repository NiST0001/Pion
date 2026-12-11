import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { UsageLedgerStore, usageHash, validateUsageLedgerDocument, zeroUsage } from '../../../src/main/usage-ledger-store'

const dirs: string[] = []
afterEach(async () => {
  await Promise.all(dirs.splice(0).map(path => rm(path, { recursive: true, force: true })))
  vi.restoreAllMocks()
})

it('keeps recorded parent identity independent of a reused alias path', () => {
  const path = usageHash('old-parent-path')
  const parentId = usageHash('original-parent')
  const document = { version: 1, revision: 0, collectedAt: 0, sessions: [
    { id: parentId, createdAt: 0, cwd: '/project', aliases: [], receipts: [] },
    { id: usageHash('replacement-parent'), createdAt: 0, cwd: '/project',
      aliases: [{ path, receipt: usageHash('receipt'), stamp: usageHash('stamp') }], receipts: [] },
    { id: usageHash('child'), createdAt: 0, cwd: '/project', parent: path, parentId, aliases: [], receipts: [] }
  ] }
  expect(() => validateUsageLedgerDocument(document)).not.toThrow()
  expect(document.sessions[2].parentId).toBe(parentId)
})

it('recovers repaired JSON and retains extensions and long descriptive values', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pion-final-ledger-'))
  dirs.push(dir)
  const path = join(dir, 'ledger.json')
  const store = new UsageLedgerStore(path)
  await writeFile(path, '{broken')
  await expect(store.transaction(async () => ({ value: 0, dirty: true }))).rejects.toThrow()
  expect(await readFile(path, 'utf8')).toBe('{broken')
  const envelope = { checksum: 'opaque-legacy', future: { keep: true }, data: {
    version: 1, revision: 4, collectedAt: 0, futureData: true,
    sessions: [{ id: usageHash('session'), createdAt: 0, cwd: '/p'.repeat(3000), futureSession: 8,
      aliases: [{ path: usageHash('path'), receipt: usageHash('receipt'), stamp: usageHash('stamp'), futureAlias: true }],
      receipts: [{ entry: usageHash('entry'), digest: usageHash('digest'), source: 'model',
        provider: 'p'.repeat(300), modelId: 'm'.repeat(300), cwd: '/project', at: 0,
        usage: zeroUsage(), futureReceipt: { keep: true } }] }] } }
  await writeFile(path, JSON.stringify(envelope))
  await expect(store.transaction(async () => ({ value: 'ok', dirty: true }))).resolves.toMatchObject({ data: { revision: 5 }, value: 'ok' })
  const saved = JSON.parse(await readFile(path, 'utf8'))
  expect(saved).toMatchObject({ checksum: envelope.checksum, future: envelope.future, data: { ...envelope.data, revision: 5, collectedAt: expect.any(Number) } })
})
