import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

const source = readFileSync('native/gpui/src/pending_navigation.rs', 'utf8')

describe('native pending navigation source boundaries', () => {
  it('uses existing all-scope pending snapshots and exact source fields only', () => {
    expect(source).toContain('ReadMethod::Permissions')
    expect(source).toContain('ReadMethod::Questions')
    expect(source).toContain('value["cwd"]')
    expect(source).toContain('value["sessionPath"]')
    expect(source).toContain('value["source"] == "provider-auth"')
    expect(source).toContain('value["scope"] == "global"')
    expect(source).not.toMatch(/getAuth|SessionManager|ReadMethod::Sessions|ReadMethod::History|read_to_string/)
  })
  it('keeps epoch, method and revision ownership for cached snapshots', () => {
    expect(source).toContain('flight.epoch != response.connection_epoch || flight.kind.method() != response.method')
    expect(source).toContain('self.revisions.get(&flight.kind) == Some(&flight.revision)')
    expect(source).toContain('self.requests.values().flat_map(|r| r.values()).filter(|s| s.cwd == cwd && s.path == path).count()')
    expect(source).toContain('self.unread.contains(path)')
    expect(source).not.toMatch(/\.request\(|PermissionResolve|QuestionResolve/)
  })
})
