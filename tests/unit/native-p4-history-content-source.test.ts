import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

const pane = readFileSync(new URL('../../native/gpui/src/history_pane.rs', import.meta.url), 'utf8')
const lab = readFileSync(new URL('../../native/gpui/src/lab_content.rs', import.meta.url), 'utf8')
const blocks = readFileSync(new URL('../../native/gpui/src/native_markdown_blocks.rs', import.meta.url), 'utf8')
const leaves = readFileSync(new URL('../../native/gpui/src/native_markdown_reveal.rs', import.meta.url), 'utf8')

describe('native history content source wiring', () => {
  it('shares the existing stable highlighter without replacing controlled Markdown', () => {
    expect(lab).toContain('pub(crate) fn keyword_highlighter(')
    expect(pane).toContain('highlighter: Arc<crate::lab_content::Highlighter>')
    expect(pane).toContain('highlighter: self.highlighter.clone()')
    expect(pane).toContain('TextView::new(&row.text).markdown_extensions(owned)')
    expect(pane).toContain('self.owns_resource(intent.receipt())')
    expect(blocks).toContain('fn is_block(&self) -> bool { true }')
    expect(blocks).toContain('node: node.clone()')
    expect(blocks).toContain('let parsed = parsed.clone()')
    expect(blocks).toContain('Arc::ptr_eq(&cached.pipeline, &plugin.highlighter)')
    expect(blocks).toContain('MeasuredText::styled(')
    expect(blocks).toContain('HistoryResourceIntent::PreviewImage')
    expect(blocks).toContain('HistoryResourceIntent::OpenLink')
    expect(blocks).not.toContain('ImageSource')
    expect(leaves).toContain('self.leaf.prepaint(')
    expect(leaves).toContain('let layout = self.leaf.layout()')
    expect(leaves).toContain('self.leaf.paint(')
  })

  it('admits history and live rows from measured pane bounds without replacing entities or scroll', () => {
    expect(pane).toContain('PION_NATIVE_REDUCED_MOTION')
    expect(pane).toContain('PION_NATIVE_FORCED_COLORS')
    expect(pane).toContain('window.on_next_frame(')
    expect(pane).toContain('pane.reveal_epoch == epoch')
    expect(pane).toContain('self.scroll.bounds_for_item(index)')
    expect(pane).toContain('bottom < viewport.top() - viewport.size.height')
    expect(pane).toContain('let mut budget = 32usize')
    expect(pane).toContain('!cx.reduce_motion()')
    expect(pane).toContain('card.opacity(row.reveal.opacity(reveal_now))')
    expect(pane).toContain('if changed || running { cx.notify(); }')
  })

  it('keeps explicit disclosure gates and original SDK call/result identities', () => {
    expect(pane).toContain('tool_receipts(value)')
    expect(pane).toContain('browser.receive_preserving(response, anchor)')
    expect(pane).toContain('match_tool_groups(&old_ids, &new_ids)')
    expect(pane).toContain('if !group.ever_opened')
    expect(pane).toContain('group.gate_painted.set(0)')
    expect(pane).toContain('if !self.open || !self.visible.get()')
    expect(pane).toContain('if title.visible_pending()')
    expect(pane).toContain('if detail.visible_pending()')
    expect(pane).toContain('if group.ever_opened && !live')
  })
})
