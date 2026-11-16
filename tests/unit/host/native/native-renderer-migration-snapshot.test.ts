import { describe, expect, it } from 'vitest'
import { captureRendererMigrationSnapshot } from '../../../../src/renderer/src/utils/nativeMigrationSnapshot'
function storage(values: Record<string, string>) { const keys = Object.keys(values); return { length: keys.length, key: (i: number) => keys[i] ?? null, getItem: (key: string) => values[key] ?? null } }
describe('explicit renderer migration metadata snapshot', () => {
  it('preserves raw theme and real reading keys while excluding unrelated data', () => {
    const value = captureRendererMigrationSnapshot(storage({ 'pion:theme': 'division-dark', 'pion:conversation-reading-v1:real-key': '{"entryId":"actual"}', auth: 'private' }), 'file:///app/index.html')
    expect(value.entries.map(entry => entry.key)).toEqual(['pion:theme', 'pion:conversation-reading-v1:real-key'])
    expect(value.entries[0].value).toBe('division-dark')
  })
  it('rejects invalid layouts rather than exporting defaults', () => {
    expect(() => captureRendererMigrationSnapshot(storage({ 'pion:dock-layout-v2': '{"version":2,"root":null}' }), 'app://pion')).toThrow()
  })
})
