use super::*;

impl MainView {
    /// Arm the active backend editor after `set_chat_context`; read-only callers leave this unset.
    /// Changing route or tab disarms it. `None` retires the intent without dismissing the OS picker.
    pub fn set_backend_media_scope(&mut self, selection: Option<u64>, cx: &mut Context<Self>) {
        self.composer.update(cx, |view, cx| {
            if view.set_backend_media_selection(selection) { cx.notify(); }
        });
    }

    pub fn active_backend_media_route<'a>(&self, cx: &'a App) -> Option<&'a str> {
        let view = self.composer.read(cx);
        (!view.blocked && !view.editor_frozen()).then(|| view.active_backend_route()).flatten()
    }

    /// Capture the active editor's complete draft and its collapsed UTF-16 caret query.
    pub fn inline_trigger(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<(DraftReceipt, InlineTrigger)> {
        self.composer.update(cx, |view, cx| view.capture_inline_trigger(route, window, cx))
    }

    /// Adopt one prepared text reference. Root owns the captured transport and
    /// workspace selection generation (including an A → B → A transition).
    pub fn apply_inline_reference(&mut self, route: &str, expected: &DraftReceipt, trigger: &InlineTrigger, path: &str, added: DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !crate::draft_media::reference_path(path) || !added.attachments.is_empty()
            || added.references.len() != 1 || Some(added.references[0].name.as_str()) != path.rsplit('/').next() {
            return false;
        }
        self.composer.update(cx, |view, cx| {
            let Some((draft, live)) = view.capture_inline_trigger(route, window, cx) else { return false; };
            if draft != *expected || live != *trigger { return false; }
            let Some((token, text)) = inline_trigger::replacement(&draft.text, &live, path) else { return false; };
            let mut media = view.editor.media.clone();
            if !media.append(added, &text) { return false; }

            // Preserve existing image provenance across this explicit range edit.
            let plan = ImageReferenceInsertion { range: live.range, text: token };
            if !view.editor.apply_reference_edit(&draft.text, &plan, None, window, cx) { return false; }
            view.editor.media = media;
            // Record the combined edit before the deferred Change is delivered.
            view.editor.revision.set(next_revision(&view.revision_clock));
            view.editor.scroll.cancel();
            cx.notify();
            true
        })
    }

    /// Insert a reference to an existing draft item, without fetching a preview or preparing a file.
    pub fn insert_backend_media_reference(&mut self, route: &str, expected: &DraftReceipt, id: &str,
        inline: Option<&InlineTrigger>, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        self.composer.update(cx, |view, cx| {
            if view.blocked || view.editor_frozen() || view.model_search.is_some() || view.active_backend_route() != Some(route)
                || view.editor.receipt(cx) != *expected { return false; }
            let selection = if let Some(trigger) = inline {
                view.capture_inline_trigger(route, window, cx).and_then(|(draft, live)|
                    (draft == *expected && live == *trigger).then_some(live.range))
            } else {
                view.editor.input.update(cx, |input, cx| {
                    if !input.is_editable() || input.marked_text_range(window, cx).is_some() { return None; }
                    input.selected_text_range(false, window, cx).map(|s| s.range)
                })
            };
            let Some(selection) = selection else { return false; };
            let image = expected.attachment_ids.iter().any(|v| v == id);
            let plan = if image {
                image_reference::insertion(&expected.text, selection, id, &expected.attachment_ids)
            } else if let Some(item) = view.editor.media.references.iter().find(|item| item.id == id) {
                let name = item.name.split_whitespace().collect::<Vec<_>>().join("_");
                image_reference::replace_with(&expected.text, selection, &format!("@{name}"))
            } else { None };
            let Some(plan) = plan else { return false; };
            if !view.editor.apply_reference_edit(&expected.text, &plan, image.then_some(id), window, cx) {
                return false;
            }
            view.editor.revision.set(next_revision(&view.revision_clock));
            view.editor.scroll.cancel();
            cx.notify();
            true
        })
    }

    /// Read the ordered media of an existing backend draft, including parked drafts.
    pub fn backend_media(&self, route: &str, cx: &App) -> Option<DraftMedia> {
        Some(self.composer.read(cx).backend_slot(route)?.media.clone())
    }

    pub(crate) fn clipboard_editor(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<ClipboardEditor> {
        if self.composer_hidden() { return None; }
        self.composer.update(cx, |view, cx| {
            if view.active_backend_route() != Some(route) || view.blocked || view.editor_frozen() || view.model_search.is_some()
                || view.editor.clipboard_revision == u64::MAX
                || view.editor.has_preedit(window, cx) { return None; }
            let editor = view.editor.input.read(cx);
            editor.is_editable().then(|| ClipboardEditor {
                entity: view.editor.input.entity_id(), revision: view.editor.clipboard_revision,
                selection: editor.selected_range(), cursor: editor.cursor(),
            })
        })
    }

    pub(crate) fn clipboard_paste_input_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer_hidden() || self.composer.update(cx, |view, cx| {
            view.blocked || !view.visible_input().read(cx).is_editable()
                || view.search_composition_blocks(true, window, cx).unwrap_or_else(|| view.composition_blocks(true, window, cx))
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn clipboard_text_target(&self, window: &Window, cx: &App) -> Option<(ClipboardEditor, u64)> {
        if !self.owns_text_focus(window, cx) { return None; }
        let view = self.composer.read(cx);
        if let Some(search) = &view.model_search {
            let input = search.input.read(cx);
            return (search.revision != u64::MAX && input.is_editable()).then(|| (ClipboardEditor {
                entity: search.input.entity_id(), revision: search.revision,
                selection: input.selected_range(), cursor: input.cursor(),
            }, 0));
        }
        let slot = &view.editor;
        let input = slot.input.read(cx);
        if slot.clipboard_revision == u64::MAX || slot.paste_focus_revision == u64::MAX || !input.is_editable() { return None; }
        Some((ClipboardEditor {
            entity: slot.input.entity_id(), revision: slot.clipboard_revision,
            selection: input.selected_range(), cursor: input.cursor(),
        }, slot.paste_focus_revision))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_clipboard_text(&mut self, expected: &(ClipboardEditor, u64), text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_paste_input_blocked(window, cx) || self.clipboard_text_target(window, cx).as_ref() != Some(expected) { return; }
        let input = self.composer.read(cx).visible_input().clone();
        input.update(cx, |input, cx| input.replace_text_in_range(None, text, window, cx));
    }

    pub(crate) fn clipboard_paste_target(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<BackendPasteTarget> {
        let (_, selection) = self.composer.read(cx).backend_media_scope()?;
        self.capture_clipboard_paste_target(selection, window, cx)
    }

    // Workspace supplies the live host selection. The projected chooser scope
    // deliberately disappears while the media lane is busy, including our own paste.
    pub(crate) fn capture_clipboard_paste_target(&mut self, selection: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<BackendPasteTarget> {
        if self.composer_hidden() || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
            || gpui_base::active_focus_trap(window, cx).is_some() { return None; }
        let (route, draft, focus_revision) = self.composer.update(cx, |view, cx| {
            let route = view.active_backend_route()?;
            let picker = view.picker.borrow();
            if picker.is_busy() || picker.closing() || !view.editor.input.read(cx).focus_handle(cx).is_focused(window)
                || view.editor.paste_focus_revision == u64::MAX { return None; }
            Some((route.to_owned(), view.editor.receipt(cx), view.editor.paste_focus_revision))
        })?;
        let editor = self.clipboard_editor(&route, window, cx)?;
        Some(BackendPasteTarget { route, selection, draft, editor, focus_revision })
    }

    /// Replace only media on the active, unchanged draft. Root owns selection and transport checks.
    pub fn replace_backend_media(&mut self, route: &str, expected: &DraftReceipt, next: &DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer.update(cx, |view, cx| {
            if view.blocked || view.editor_frozen() || view.active_backend_route() != Some(route) || view.picker.borrow().closing()
                || view.editor.has_preedit(window, cx) || view.editor.receipt(cx) != *expected { return false; }
            let ids = next.attachment_ids();
            if ids != expected.attachment_ids && !view.editor.remap_image_tokens(&expected.text, &ids, next, window, cx) {
                return false;
            }
            let revision = next_revision(&view.revision_clock);
            view.editor.end_recall();
            view.editor.media = next.clone();
            view.editor.revision.set(revision);
            cx.notify();
            true
        })
    }

    pub fn backend_draft_receipt(&self, route: &str, cx: &App) -> Option<DraftReceipt> {
        Some(self.composer.read(cx).backend_slot(route)?.receipt(cx))
    }

    /// Read an existing route's draft only after its actual IME mark is gone.
    pub fn completed_backend_draft_receipt(&self, route: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<DraftReceipt> {
        self.composer.update(cx, |view, cx| {
            let slot = view.backend_slot(route)?;
            (!slot.has_preedit(window, cx)).then(|| slot.receipt(cx))
        })
    }

    pub(crate) fn discard_backend_draft_editor(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.editor_rows;
        let transfer_focus = self.composer.update(cx, |view, cx| {
            let key = EditorKey::Backend(Some(route.to_owned()));
            let transfer = view.editor_key == key && view.select_editor(EditorKey::Backend(None), rows, window, cx);
            view.parked.remove(&key);
            transfer
        });
        self.restore_focus |= transfer_focus;
    }

    pub(crate) fn retire_moved_editors(&mut self, routes: &std::collections::BTreeSet<String>, window: &mut Window, cx: &mut Context<Self>) {
        let active = match &self.composer.read(cx).editor_key {
            EditorKey::Backend(Some(route)) if routes.contains(route) && route.starts_with("local-draft:") => Some(route.clone()),
            _ => None,
        };
        for route in routes { self.discard_backend_draft_editor(route, window, cx); }
        // A UUID keeps the same route across the move, so set_chat_context may
        // have no route change to mount its fresh journal slot.
        if let Some(route) = active {
            let rows = self.editor_rows;
            self.composer.update(cx, |view, cx| {
                view.set_backend_media_selection(None);
                view.select_editor(EditorKey::Backend(Some(route)), rows, window, cx);
            });
        }
    }

    pub(crate) fn backend_draft_entity(&self, route: &str, cx: &App) -> Option<gpui::EntityId> {
        Some(self.composer.read(cx).backend_slot(route)?.input.entity_id())
    }

    /// Live mark of the currently presented Composer input (including search)
    /// in backend mode. Use a route's completed receipt for writes to that slot.
    pub fn backend_draft_has_preedit(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let view = self.composer.read(cx);
        if view.backend.is_none() || !self.composer_input_presented(view) { return false; }
        let input = view.visible_input().clone();
        input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    /// Restore text and media together into an existing, unchanged, empty backend slot.
    /// An ordinary read leaves the editor editable. At adoption the captured
    /// receipt and the target's live IME state still have to match.
    pub fn restore_backend_draft(&mut self, route: &str, expected: &DraftReceipt, text: &str, media: &DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> Option<DraftReceipt> {
        if !expected.text.is_empty() || !expected.attachment_ids.is_empty() || !expected.reference_ids.is_empty() { return None; }
        self.composer.update(cx, |view, cx| {
            let clock = view.revision_clock.clone();
            let slot = view.backend_slot_mut(route)?;
            if slot.receipt(cx) != *expected || !slot.replace_draft(text, media, &clock, window, cx) { return None; }
            cx.notify();
            Some(slot.receipt(cx))
        })
    }

    /// Stage the effect in a fresh parked editor; normal route binding adopts it.
    pub(crate) fn stage_backend_session_effect(&mut self, source_route: &str, source: &DraftReceipt, destination: &str, text: &str, media: &DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> Option<DraftReceipt> {
        let applied_revision = source.revision.checked_add(1)?;
        let rows = self.editor_rows;
        if !source.text.is_empty() || !source.attachment_ids.is_empty() || !source.reference_ids.is_empty()
            || destination.is_empty() { return None; }
        self.composer.update(cx, |view, cx| {
            let picker = view.picker.borrow();
            if picker.is_busy() || picker.closing() { return None; }
            drop(picker);
            if view.active_backend_route() != Some(source_route) || view.editor_frozen()
                || view.composition_blocks(false, window, cx) || view.editor.receipt(cx) != *source
                || view.backend_slot(destination).is_some() { return None; }

            let clock = view.revision_clock.clone();
            clock.get().checked_add(2)?; // Creation and the complete draft write each advance the clock.
            let mut slot = ComposerView::new_editor(window, cx, view.forced_colors, rows, clock.clone());
            if !slot.replace_draft(text, media, &clock, window, cx) { return None; }
            slot.input.update(cx, |input, cx| {
                input.focus_handle(cx).tab_stop(false);
                input.set_disabled(true, cx);
            });
            // The ACK links this fresh slot to the source receipt. Future edits
            // still advance from the shared high-water mark, including edits of this slot.
            slot.revision.set(applied_revision);
            let receipt = slot.receipt(cx);
            view.parked.insert(EditorKey::Backend(Some(destination.to_owned())), slot);
            cx.notify();
            Some(receipt)
        })
    }

    /// Queue take uses the active slot only, including when it is frozen for the take.
    pub(crate) fn queue_edit_draft(&self, route: &str, cx: &App) -> Option<DraftReceipt> {
        let view = self.composer.read(cx);
        if view.blocked || view.active_backend_route() != Some(route) || view.editor.saw_preedit { return None; }
        let picker = view.picker.borrow();
        if picker.is_busy() || picker.closing() { return None; }
        let draft = view.editor.receipt(cx);
        (draft.revision != u64::MAX && draft.text.is_empty() && view.editor.media.is_empty()).then_some(draft)
    }

    pub(crate) fn restore_queue_edit(&mut self, route: &str, expected: &DraftReceipt, text: &str, media: &DraftMedia, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.queue_edit_draft(route, cx).as_ref() != Some(expected) { return false; }
        // restore_backend_draft also checks the actual marked range at the write.
        self.restore_backend_draft(route, expected, text, media, window, cx).is_some()
    }

    /// Exact clear used by the staged-draft regression; production settles through `accept_backend_draft`.
    #[cfg(test)]
    pub(super) fn clear_backend_draft(&mut self, route: &str, receipt: &DraftReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer.update(cx, |view, cx| {
            let clock = view.revision_clock.clone();
            let active = view.editor.input.clone();
            let Some(slot) = view.backend_slot_mut(route) else { return false; };
            if slot.receipt(cx) != *receipt || !slot.replace_draft("", &DraftMedia::default(), &clock, window, cx) { return false; }
            if slot.input == active { view.slash.dismiss(); }
            cx.notify();
            true
        })
    }

    /// Settle an accepted Send even if text changed while it was in flight.
    /// The returned receipt can be saved by the existing draft owner. Marked
    /// text defers settlement, retaining the original Send receipt for retry.
    pub fn accept_backend_draft(&mut self, route: &str, sent: &DraftReceipt, window: &mut Window, cx: &mut Context<Self>) -> Option<DraftReceipt> {
        self.composer.update(cx, |view, cx| {
            let clock = view.revision_clock.clone();
            let active = view.editor.input.clone();
            let slot = view.backend_slot_mut(route)?;
            if slot.has_preedit(window, cx) { return None; }
            slot.settle_recalled_draft(sent);
            let current = slot.receipt(cx);
            let remainder = current.accepted_remainder(sent);
            if remainder == current { return Some(current); }
            let mut media = slot.media.clone();
            media.attachments.retain(|item| remainder.attachment_ids.contains(&item.id));
            media.references.retain(|item| remainder.reference_ids.contains(&item.id));
            if remainder.text == current.text {
                // Keep caret/undo/selection and every user character intact.
                slot.end_recall();
                slot.media = media;
                slot.image_tokens.borrow_mut().clear();
                slot.revision.set(next_revision(&clock));
            } else if !slot.replace_draft(&remainder.text, &media, &clock, window, cx) { return None; }
            let next = slot.receipt(cx);
            if slot.input == active { view.slash.dismiss(); }
            cx.notify();
            Some(next)
        })
    }

    /// Clear a handled command on the active, unchanged editor only. Drafts with
    /// images or references keep both their command text and media.
    pub fn clear_backend_command(&mut self, route: &str, expected: &DraftReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !desktop_command(&expected.text) || !expected.attachment_ids.is_empty() || !expected.reference_ids.is_empty() { return false; }
        self.composer.update(cx, |view, cx| {
            if view.blocked || view.editor_frozen() || view.active_backend_route() != Some(route)
                || !view.editor.media.is_empty() || view.editor.saw_preedit || view.editor.receipt(cx) != *expected { return false; }
            if !view.editor.replace_draft("", &DraftMedia::default(), &view.revision_clock, window, cx) { return false; }
            view.slash.dismiss();
            view.retire_sender();
            cx.notify();
            true
        })
    }
}
