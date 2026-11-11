import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

const source = readFileSync('native/gpui/src/pending_navigation.rs', 'utf8')
const root = readFileSync('native/gpui/src/read_only_view.rs', 'utf8')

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
  it('navigation delegates normal selection; opening has no query or answer side effect', () => {
    expect(source).toContain('self.select_session(key, cx)')
    const footer = source.split('pub(super) fn pending_footer')[1].split('#[cfg(test)]')[0]
    expect(footer).not.toMatch(/\.request\(|\.read\(|PermissionResolve|QuestionResolve|on_hover|on_focus/)
    expect(footer).toContain('"escape"')
    expect(footer).toContain('"down"')
    expect(footer).toContain('this.pending_navigation.open = !this.pending_navigation.open')
  })
  it('reuses one unread marker slot and retains child overlay parent control protection', () => {
    expect(source).toContain('pending || self.unread.contains(path)')
    expect(source).toContain('self.effect_pending.is_empty()')
    expect(root).toContain('self.pending_navigation.observe(connection_epoch, &channel, &value)')
    expect(root).toContain('self.pending_navigation.marker(&row.target.cwd, &row.target.session_path, self.palette)')
    expect(root).toContain('this.set_parent_readonly(true, cx)')
    expect(root).toContain('let overlay = if child_visible { None }')
  })
})
