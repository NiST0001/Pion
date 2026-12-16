//! Recall one complete user input at a time, parking the unfinished draft in its editor.
use super::*;
use crate::chat_view::BackendRow;

pub(super) struct Recall {
    key: u64,
    revision: u64,
    draft: DraftReceipt,
    media: DraftMedia,
    tokens: ImageReferenceTokens,
}

pub(crate) enum InputStep {
    Applied,
    Fetch { key: u64, entry_id: String },
}

fn step<'a>(rows: &'a [BackendRow], current: Option<u64>, up: bool,
    needs_media: impl Fn(&BackendRow) -> bool) -> Option<Option<&'a BackendRow>> {
    let message = |row: &&BackendRow| row.user && row.render_key.is_some() && (!row.text.is_empty() || needs_media(row));
    let index = match current {
        Some(key) => rows.iter().position(|row| row.user && row.render_key == Some(key))?,
        None if up => rows.len(),
        None => return None,
    };
    if up { rows[..index].iter().rev().find(message).map(Some) }
    else { Some(rows[index + 1..].iter().find(message)) }
}

impl MainView {
    fn recall_rows(&self, route: &str, window: &Window, cx: &App) -> Option<Rc<crate::chat_view::Transcript>> {
        if self.panel_open || !self.chat_visible() || !self.owns_text_focus(window, cx) || self.chat.slash_detail_requested()
            || self.active_backend_media_route(cx) != Some(route) { return None; }
        self.backend_publication(route)?.0.upgrade()
    }

    pub(crate) fn recall_input(&mut self, route: &str, up: bool, pending: Option<u64>, known: impl Fn(&str) -> bool,
        window: &mut Window, cx: &mut Context<Self>) -> Option<InputStep> {
        let rows = self.recall_rows(route, window, cx)?;
        self.composer.update(cx, |view, cx| {
            if view.model_search.is_some() || !view.can_activate_sender(window, cx) { return None; }
            view.step_input_history(&rows.base, up, pending, known, window, cx)
        })
    }

    pub(crate) fn finish_input_recall(&mut self, route: &str, expected: &DraftReceipt, key: u64, entry_id: &str,
        text: &str, media: &DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(rows) = self.recall_rows(route, window, cx) else { return false; };
        if !rows.base.iter().any(|r| r.user && r.render_key == Some(key) && r.sdk_id.as_deref() == Some(entry_id)) { return false; }
        self.composer.update(cx, |view, cx| {
            view.model_search.is_none() && view.can_activate_sender(window, cx) && view.editor.receipt(cx) == *expected
                && view.apply_input_history(Some((key, text, media)), window, cx)
        })
    }

    pub(crate) fn retire_recall_media(&self, route: &str, media: DraftMedia, cx: &mut App) {
        self.composer.update(cx, |view, _| {
            if let Some(slot) = view.backend_slot_mut(route) { slot.retire_media(media); }
        });
    }

    pub(crate) fn has_retired_media(&self, cx: &App) -> bool { !self.composer.read(cx).editor.retired_media.is_empty() }

    pub(crate) fn take_retired_media(&self, cx: &mut App) -> DraftMedia {
        self.composer.update(cx, |view, _| std::mem::take(&mut view.editor.retired_media))
    }
}

impl EditorSlot {
    fn retire_media(&mut self, media: DraftMedia) {
        self.retired_media.attachments.extend(media.attachments);
        self.retired_media.references.extend(media.references);
    }

    pub(super) fn end_recall(&mut self) {
        if let Some(saved) = self.recalled.take() { self.retire_media(saved.media); }
    }

    // An accepted send can arrive while its original draft is parked under ↑.
    pub(super) fn settle_recalled_draft(&mut self, sent: &DraftReceipt) {
        let Some(saved) = &mut self.recalled else { return; };
        let rest = saved.draft.accepted_remainder(sent);
        if rest != saved.draft {
            saved.media.attachments.retain(|item| rest.attachment_ids.contains(&item.id));
            saved.media.references.retain(|item| rest.reference_ids.contains(&item.id));
            saved.tokens.clear();
            saved.draft = rest;
        }
    }
}

impl ComposerView {
    pub(super) fn step_input_history(&mut self, rows: &[BackendRow], up: bool, pending: Option<u64>,
        known: impl Fn(&str) -> bool, window: &mut Window, cx: &mut Context<Self>) -> Option<InputStep> {
        let editor = &self.editor;
        let input = editor.input.read(cx);
        let range = input.selected_range();
        let text = input.value();
        let current = editor.recalled.as_ref().filter(|r| r.revision == editor.revision.get()).map(|r| r.key);
        if !range.is_empty() || (pending.is_none() && if up {
            range.start != 0 && !(current.is_some() && !text.contains('\n') && range.end == text.len())
        } else { range.end != text.len() }) { return None; }

        // Text-only confirmed rows stay local. Live/preview rows can lack a strip even for an image-only input.
        let needs_media = |row: &BackendRow| row.sdk_id.as_deref().is_some_and(|sdk| row.user_images.is_some()
            || row.text.ends_with("\n</reference-content>") || !known(sdk));
        let empty = DraftMedia::default();
        let next = match step(rows, pending.or(current), up, &needs_media)? {
            Some(row) if needs_media(row) => return Some(InputStep::Fetch { key: row.render_key?, entry_id: row.sdk_id.clone()? }),
            Some(row) => Some((row.render_key?, row.text.as_str(), &empty)),
            None if current.is_none() => return Some(InputStep::Applied), // ↓ cancels the first pending ↑.
            None => None,
        };
        self.apply_input_history(next, window, cx).then_some(InputStep::Applied)
    }

    pub(super) fn apply_input_history(&mut self, next: Option<(u64, &str, &DraftMedia)>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let editor = &mut self.editor;
        if editor.has_preedit(window, cx) { return false; }
        if editor.recalled.as_ref().is_some_and(|saved| saved.revision != editor.revision.get()) { editor.end_recall(); }
        let mut saved = if let Some(saved) = editor.recalled.take() {
            let previous = std::mem::take(&mut editor.media);
            editor.retire_media(previous);
            saved
        } else {
            Recall { key: 0, revision: 0, draft: editor.receipt(cx), media: std::mem::take(&mut editor.media),
                tokens: editor.image_tokens.take() }
        };
        let (text, media) = next.map_or((saved.draft.text.as_str(), &saved.media), |(_, text, media)| (text, media));
        editor.set_unmarked_draft(text, media, &self.revision_clock, window, cx);
        editor.input.update(cx, |input, cx| input.set_selected_range(text.len()..text.len(), cx));
        if let Some((key, ..)) = next {
            saved.key = key;
            saved.revision = editor.revision.get();
            editor.recalled = Some(saved);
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
        let next = |key, up| step(&rows, key, up, |_| false);
        assert_eq!(next(None, true), Some(Some(&rows[3])));
        assert_eq!(next(Some(4), true), Some(Some(&rows[0])));
        assert_eq!(next(Some(1), false), Some(Some(&rows[3])));
        assert_eq!(next(Some(4), false), Some(None));
        assert!(next(Some(99), true).is_none());
    }
}
