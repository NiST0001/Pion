//! Recall from the current transcript only, keeping the editor and attachments in place.
use super::*;
use crate::chat_view::BackendRow;

pub(super) struct Recall {
    key: u64,
    revision: u64,
    draft: String,
    tokens: ImageReferenceTokens,
}

fn step(rows: &[BackendRow], current: Option<u64>, up: bool) -> Option<Option<&BackendRow>> {
    let message = |row: &&BackendRow| row.user && row.render_key.is_some() && !row.text.is_empty();
    let index = match current {
        Some(key) => rows.iter().position(|row| row.user && row.render_key == Some(key))?,
        None if up => rows.len(),
        None => return None,
    };
    if up { rows[..index].iter().rev().find(message).map(Some) }
    else { Some(rows[index + 1..].iter().find(message)) }
}

impl MainView {
    pub(crate) fn recall_input(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panel_open || !self.chat_visible() || !self.owns_text_focus(window, cx) || self.chat.slash_detail_requested() { return false; }
        let Some(route) = self.composer.read(cx).active_backend_route() else { return false; };
        let Some(rows) = self.backend_publication(route).and_then(|(rows, _)| rows.upgrade()) else { return false; };
        self.composer.update(cx, |view, cx| {
            if view.model_search.is_some() || view.editor_frozen() || !view.can_activate_sender(window, cx) { return false; }
            view.step_input_history(&rows.base, up, window, cx)
        })
    }
}

impl ComposerView {
    pub(super) fn step_input_history(&mut self, rows: &[BackendRow], up: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let editor = &mut self.editor;
        let input = editor.input.read(cx);
        let range = input.selected_range();
        let text = input.value();
        let current = editor.recalled.as_ref().filter(|r| r.revision == editor.revision.get()).map(|r| r.key);
        if !range.is_empty() || if up { range.start != 0 && !(current.is_some() && !text.contains('\n') && range.end == text.len()) }
            else { range.end != text.len() } { return false; }
        let Some(next) = step(rows, current, up) else { return false; };
        let mut saved = editor.recalled.take().filter(|_| current.is_some()).unwrap_or_else(|| Recall {
            key: 0, revision: 0, draft: text.to_string(), tokens: editor.image_tokens.borrow().clone(),
        });
        let next_text = next.map_or(saved.draft.as_str(), |row| row.text.as_str());
        editor.input.update(cx, |input, cx| {
            input.set_value(next_text.to_owned(), window, cx);
            input.set_selected_range(next_text.len()..next_text.len(), cx);
        });
        editor.revision.set(next_revision(&self.revision_clock));
        editor.scroll.cancel();
        if let Some(key) = next.and_then(|row| row.render_key) {
            saved.key = key;
            saved.revision = editor.revision.get();
            editor.recalled = Some(saved);
            editor.image_tokens.borrow_mut().clear();
        } else { *editor.image_tokens.borrow_mut() = saved.tokens; }
        self.sync_slash(true, window, cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_history_tracks_real_keys_and_returns_to_draft() {
        let rows = [1, 2, 3, 4].map(|key| BackendRow { render_key: Some(key), latest_page: true,
            sdk_id: None, user: key != 2, text: if key == 3 { String::new() } else { "重复".into() },
            message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: None, reasoning_summary: None });
        assert_eq!(step(&rows, None, true), Some(Some(&rows[3])));
        assert_eq!(step(&rows, Some(4), true), Some(Some(&rows[0])));
        assert_eq!(step(&rows, Some(1), false), Some(Some(&rows[3])));
        assert_eq!(step(&rows, Some(4), false), Some(None));
        assert!(step(&rows, Some(99), true).is_none());
    }
}
