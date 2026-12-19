//! Keep edits, IME and scroll state with each live or parked Textarea.

use super::*;
use gpui_base::Scrollbar;

impl EditorSlot {
    pub(super) fn has_preedit(&self, window: &mut Window, cx: &mut App) -> bool {
        // Query this entity directly: it may be parked or unfocused, and the
        // pointer-admission latch can outlive the actual marked range.
        self.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    pub(super) fn receipt(&self, cx: &App) -> DraftReceipt {
        DraftReceipt {
            revision: self.revision.get(), text: self.input.read(cx).value().to_string(),
            attachment_ids: self.media.attachment_ids(), reference_ids: self.media.reference_ids(),
        }
    }

    pub(super) fn apply_reference_edit(&mut self, text: &str, plan: &ImageReferenceInsertion, image: Option<&str>,
        window: &mut Window, cx: &mut App,
    ) -> bool {
        let mut tokens = self.image_tokens.borrow().clone();
        let Some(next) = tokens.edit(text, plan, image) else { return false; };
        if !self.media.clone().append(DraftMedia::default(), &next) { return false; }
        self.input.update(cx, |input, cx| input.replace_text_in_range(Some(plan.range.clone()), &plan.text, window, cx));
        self.inline_changes.set(self.inline_changes.get() + 1);
        if &*self.input.read(cx).value() != next.as_str() {
            self.image_tokens.borrow_mut().clear();
            return false;
        }
        *self.image_tokens.borrow_mut() = tokens;
        true
    }

    pub(super) fn remap_image_tokens(&mut self, text: &str, ids: &[String], media: &DraftMedia, window: &mut Window, cx: &mut App) -> bool {
        let mut tokens = self.image_tokens.borrow().clone();
        let mut selection = self.input.read(cx).selected_range(); // Base byte offsets.
        if let Some(next) = tokens.remap(text, ids, &mut selection) {
            if !media.clone().append(DraftMedia::default(), &next) { return false; }
            self.input.update(cx, |input, cx| {
                // Silent, atomic text/media update; no separate draft receipt or focus change.
                input.set_value(next, window, cx);
                input.set_selected_range(selection, cx);
            });
            self.scroll.cancel();
        }
        *self.image_tokens.borrow_mut() = tokens;
        true
    }

    pub(super) fn replace_draft(&mut self, text: &str, media: &DraftMedia, clock: &Cell<u64>, window: &mut Window, cx: &mut App) -> bool {
        if self.has_preedit(window, cx) { return false; }
        self.set_unmarked_draft(text, media, clock, window, cx);
        true
    }

    pub(super) fn set_unmarked_draft(&mut self, text: &str, media: &DraftMedia, clock: &Cell<u64>, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.media = media.clone();
        self.end_recall();
        self.image_tokens.borrow_mut().clear();
        // Base's set_value emits no Change; advance the revision for the whole draft.
        self.revision.set(next_revision(clock));
        self.scroll.cancel();
    }
}

impl ComposerView {
    pub(super) fn new_editor(window: &mut Window, cx: &mut Context<Self>, forced_colors: bool, rows: usize, clock: Rc<Cell<u64>>) -> EditorSlot {
        let scroll = SmoothScrollHandle::editor();
        let measure_scroll = scroll.clone();
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("写点什么")
                .auto_grow(1, rows)
                .submit_on_enter(true);
            state.set_editor_style(oneiron::editor_style(false, forced_colors));
            // Retain Base's axis, theme defaults and immediate offset writes
            // on the same editor handle. The unpadded Textarea uses the same
            // track and scroll viewport size; no layout gutter is introduced.
            state.set_scrollbar_renderer(Some(Rc::new(move |context, window, _| {
                let scrollbar = Scrollbar::new(&context).axis(context.axis());
                measure_scroll.measure_editor(context, window);
                scrollbar.into_any_element()
            })));
            state
        });
        // Track the current composition on the original editor entity.
        let composition = cx.observe_in(&input, window, |this, input, window, cx| {
            if input != this.editor.input { return; }
            let marked = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
            let state = input.read(cx);
            let selection = (state.selected_range(), state.cursor());
            if marked || selection != this.editor.clipboard_selection {
                this.editor.clipboard_revision = this.editor.clipboard_revision.saturating_add(1);
                this.editor.clipboard_selection = selection;
            }
            if marked { this.editor.image_tokens.borrow_mut().clear(); }
            this.editor.saw_preedit = marked;
            this.update_scroll_gate(window, cx, marked);
            this.sync_slash(false, window, cx);
        });
        let revision = Rc::new(Cell::new(next_revision(&clock)));
        let changed_revision = revision.clone();
        let inline_changes = Rc::new(Cell::new(0usize));
        let recorded_changes = inline_changes.clone();
        let image_tokens = Rc::new(RefCell::new(ImageReferenceTokens::default()));
        let live_tokens = image_tokens.clone();
        let events = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| {
            // Track edits even if this slot was parked before GPUI delivered Change.
            if matches!(event, InputEvent::Change) {
                if let Some(remaining) = recorded_changes.get().checked_sub(1) {
                    recorded_changes.set(remaining);
                } else {
                    live_tokens.borrow_mut().clear();
                    changed_revision.set(next_revision(&clock));
                }
            }
            if *input != this.editor.input { return; }
            if matches!(event, InputEvent::Change | InputEvent::Blur) { this.editor.scroll.cancel(); }
            if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                let marked = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                this.update_scroll_gate(window, cx, marked);
                if this.oneiron && !this.forced_colors {
                    // Re-run the host's focus sample, including when the Textarea
                    // changed focus without a workspace-level pointer/key action.
                    window.refresh();
                }
            }
            if matches!(event, InputEvent::Blur) {
                this.editor.paste_focus_revision = this.editor.paste_focus_revision.saturating_add(1);
                if this.slash.dismiss() { cx.notify(); }
            }
            if matches!(event, InputEvent::Change) {
                this.editor.end_recall();
                this.sync_slash(true, window, cx);
                if this.backend.is_some() { cx.notify(); }
            }
            if this.blocked || this.editor_backend().is_some() { return; }
            if let InputEvent::PressEnter { shift: false, secondary: false } = event {
                // Keep the preview's existing IME and submit behavior.
                let composing = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                if !composing { eprintln!("[oneiron-native] send disabled; local draft retained"); }
            }
        });
        EditorSlot { input, recalled: None, media: DraftMedia::default(), retired_media: DraftMedia::default(),
            revision, inline_changes, image_tokens, scroll, saw_preedit: false,
            frozen: false, clipboard_revision: 0, paste_focus_revision: 0, clipboard_selection: (0..0, 0),
            _composition: composition, _events: events }
    }

    /// Move the actual Base state (including selection, undo and scroll),
    /// without copying text through `set_value` or sharing IME admission.
    pub(super) fn select_editor(&mut self, key: EditorKey, rows: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor_key == key { return false; }
        // A host selection may publish after the search started composing.
        // Its mounted input can finish normally while the draft slots change.
        let search_focused = !self.defer_model_search_exit(window, cx) && self.finish_model_search(false, window, cx);
        self.editor.scroll.set_animation_enabled(false);
        self.editor.scroll.cancel();
        let had_focus = self.editor.input.update(cx, |input, cx| {
            let focus = input.focus_handle(cx).tab_stop(false);
            let had_focus = focus.is_focused(window);
            if had_focus { window.blur(cx); }
            input.set_disabled(true, cx);
            had_focus
        });
        let next = self.parked.remove(&key)
            .unwrap_or_else(|| Self::new_editor(window, cx, self.forced_colors, rows, self.revision_clock.clone()));
        let previous = std::mem::replace(&mut self.editor, next);
        self.parked.insert(std::mem::replace(&mut self.editor_key, key), previous);
        let disabled = self.blocked || self.editor_frozen();
        let tab_stop = !self.blocked && self.model_search.is_none();
        let style = oneiron::editor_style(self.oneiron, self.forced_colors);
        self.editor.input.update(cx, |input, cx| {
            input.set_editor_style(style);
            input.set_auto_grow(1, rows, cx);
            input.focus_handle(cx).tab_stop(tab_stop);
            input.set_disabled(disabled, cx);
        });
        cx.notify();
        had_focus || search_focused
    }

    pub(super) fn update_scroll_gate(&self, window: &Window, cx: &App, marked: bool) {
        let picker = self.picker.borrow();
        self.editor.scroll.set_animation_enabled(self.editor_scroll_motion && !self.blocked && !marked
            && !picker.is_busy() && !picker.closing() && self.editor.input.read(cx).focus_handle(cx).is_focused(window));
    }

    pub(super) fn composition_blocks(&mut self, _admit: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let marked = self.editor.has_preedit(window, cx);
        self.editor.saw_preedit = marked;
        marked
    }
}
