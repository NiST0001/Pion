//! The active draft's file picker, clipboard, preview and inline reference intents.
use super::Workspace;
use crate::{
    backend_chat::Selection,
    backend_interactions::{InlineReferenceAction, InlineReferenceControls, InlineReferenceRequest},
    backend_media::{MediaContext, MediaEvent, MediaKind, ReleaseOutcome},
    composer_view::{BackendPasteTarget, BackendPickedFiles, InputStep, MainView},
    draft_media::DraftMedia,
    glass_window::clipboard_attachment::PastePayload,
    inline_trigger::InlineTrigger,
    media_dialog::{MediaDialogAction, MediaDialogRequest},
};
use gpui::{App, Entity, Window};
use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode},
    conversation_state::DraftReceipt,
    read_only_owner::{OwnerEvent, OwnerState},
};

pub(super) struct RemovedMedia {
    pub(super) context: MediaContext,
    pub(super) kind: MediaKind,
    pub(super) id: String,
}

const PASTE_NOT_ADDED: &str = "剪贴板附件未加入 · 已有草稿保留";

pub(super) type ReferenceScope = (Selection, DraftReceipt, InlineTrigger);
// Backend reference-list tickets start at one. Zero denotes a local draft row.
const LOCAL_REFERENCE_ROWS: u64 = 0;

impl Workspace {
    pub(super) fn media_selection(&self) -> Option<&Selection> {
        self.chat.selection().filter(|s| self.active && self.chat.interactive()
            && self.chat.draft_selection_ready() && !self.drafts.transaction_pending_for(s)
            && self.drafts.editor_ready(s) && self.owner.borrow().state() == OwnerState::Ready)
    }

    pub(super) fn media_context(&self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<MediaContext> {
        let selection = self.media_selection()?.clone();
        if content.read(cx).active_backend_media_route(cx) != Some(selection.route.as_str()) { return None; }
        let draft = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&selection.route, window, cx))?;
        Some(MediaContext { selection, draft })
    }

    pub(crate) fn recall_input(&mut self, up: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let Some(selection) = self.chat.selection() else { return false; };
        let pending = self.media.pending_recall();
        let cursor = pending.filter(|(c, _)| c.selection == *selection
            && content.read(cx).backend_draft_receipt(&selection.route, cx).as_ref() == Some(&c.draft)).map(|(_, key)| key);
        let Some(step) = content.update(cx, |view, cx| view.recall_input(&selection.route, up, cursor,
            |sdk| self.chat.history().is_some_and(|h| h.user_media_known(sdk)), window, cx)) else { return false; };
        if pending.is_some() { self.media.retire(); }
        self.retire_inline_references(cx);
        self.notice = None;
        if let InputStep::Fetch { key, entry_id } = step
            && self.media_context(content, window, cx).is_none_or(|c| self.media.recall(c, key, entry_id).is_err()) {
            self.notice = Some("附件取回失败，原稿已保留。");
        }
        self.dirty = true;
        true
    }

    fn paste_context(&self, target: &BackendPasteTarget, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Option<MediaContext> {
        {
            let owner = self.owner.borrow();
            if owner.connection_epoch() != self.chat.epoch() || owner.mode() != AgentMode::Interactive { return None; }
        }
        if self.media_dialog.read(cx).is_open() || self.reference_preparing() || self.removed.is_some()
        { return None; }
        let selection = self.media_selection()?.clone();
        if selection.route != target.route || selection.revision != target.selection { return None; }
        let live = content.update(cx, |view, cx| view.capture_clipboard_paste_target(selection.revision, window, cx))?;
        (&live == target).then_some(MediaContext { selection, draft: live.draft })
    }

    pub(crate) fn paste_clipboard(&mut self, target: &BackendPasteTarget, payload: PastePayload,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let queued = !self.media.is_busy() && self.paste_context(target, content, window, cx).is_some_and(|context| {
            let Some(base) = content.read(cx).backend_media(&context.selection.route, cx) else { return false; };
            match payload {
                PastePayload::Files(paths) => self.media.prepare_pasted_files(context, base, paths),
                PastePayload::Image { mime, bytes } => self.media.prepare_pasted_image(context, base, mime, bytes),
            }.is_ok()
        });
        if queued {
            self.rich_paste = Some(target.clone());
            self.retire_inline_references(cx);
            self.notice = None;
        } else if self.rich_paste.is_none() && self.chat.route() == Some(target.route.as_str())
            && self.chat.selection_revision() == target.selection {
            self.notice = Some(PASTE_NOT_ADDED);
        }
        self.dirty = true;
    }

    pub(crate) fn retire_rich_paste(&mut self) {
        if self.rich_paste.take().is_none() { return; }
        self.media.retire();
        self.dirty = true;
    }

    pub(super) fn check_rich_paste(&mut self, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.rich_paste.as_ref().is_some_and(|target| !allowed || !self.media.is_busy()
            || self.paste_context(target, content, window, cx).is_none()) {
            self.retire_rich_paste();
        }
    }

    pub fn retire_media_input(&mut self, hidden: bool, window: &mut Window, cx: &mut App) {
        self.retire_rich_paste();
        if hidden { self.media.retire(); } else { self.media.deactivate(); }
        if hidden || self.preview.is_some() {
            self.preview = None;
            self.media_dialog.update(cx, |view, cx| view.retire(window, cx));
        }
    }

    pub fn picked_files(&mut self, event: &BackendPickedFiles, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(context) = self.media_context(content, window, cx).filter(|c|
            c.selection.route == event.route && c.selection.revision == event.selection && c.draft == event.draft)
        else { return; };
        if self.reference_preparing() || self.removed.is_some()
            || content.read(cx).backend_media(&context.selection.route, cx).is_none_or(|base| {
                if event.dropped { self.media.prepare_drop(context, base, event.paths.clone()).is_err() }
                else { self.media.prepare(context, base, event.paths.clone()).is_err() }
            }) {
            self.notice = Some("附件未加入 · 已有草稿保留");
        } else {
            self.retire_inline_references(cx);
            self.notice = None;
        }
        self.dirty = true;
    }

    pub fn inline_media_action(&mut self, event: &crate::composer_view::MediaClick,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.media.is_busy() || self.reference_preparing() || self.removed.is_some() { return; }
        let Some(c) = self.media_context(content, window, cx)
            .filter(|c| c.selection.revision == event.selection && c.draft.revision == event.version) else { return; };
        if let MediaDialogAction::Reference(id) = &event.action {
            let trigger = self.reference_scope.as_ref().filter(|(s,d,_)| *s == c.selection && *d == c.draft).map(|(_,_,t)| t);
            if content.update(cx, |view, cx| view.insert_backend_media_reference(
                &c.selection.route, &c.draft, id, trigger, window, cx)) {
                self.retire_inline_references(cx);
                self.dirty = true;
            }
            return;
        }
        let Some(media) = content.read(cx).backend_media(&c.selection.route, cx) else { return; };
        self.retire_model_display();
        self.retire_inline_references(cx);
        content.update(cx, |view, cx| view.dismiss_slash(window, cx));
        if let MediaDialogAction::Remove(id) = &event.action {
            let mut next = media;
            let kind = if let Some(i) = next.attachments.iter().position(|item| &item.id == id) {
                next.attachments.remove(i);
                MediaKind::Attachment
            } else if let Some(i) = next.references.iter().position(|item| &item.id == id) {
                next.references.remove(i);
                MediaKind::Reference
            } else { return; };
            let route = &c.selection.route;
            if let Some(draft) = content.update(cx, |view, cx| {
                view.replace_backend_media(route, &c.draft, &next, window, cx)
                    .then(|| view.backend_draft_receipt(route, cx)).flatten()
            }) {
                self.removed = Some(RemovedMedia { context: MediaContext { selection: c.selection, draft }, kind, id: id.clone() });
                self.notice = None;
                self.dirty = true;
            }
        } else if let MediaDialogAction::Preview(id) = &event.action {
            self.media_dialog.update(cx, |view, cx| view.open_item(c.selection, c.draft.revision, media, id, window, cx));
        }
    }

    pub fn media_action(&mut self, request: &MediaDialogRequest<Selection>, allowed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App,
    ) {
        if !self.media_dialog.read(cx).is_current(request) { return; }
        let current = if allowed && !self.media.is_busy()
            && !self.reference_preparing() && self.removed.is_none() {
            self.media_context(content, window, cx).filter(|c|
                &c.selection == request.snapshot() && c.draft.revision == request.media_version())
        } else { None };
        if let Some(context) = current && let MediaDialogAction::Preview(id) = request.action()
            && self.media.preview(context, id).is_ok() {
            self.preview = Some(request.clone());
            self.dirty = true;
            return;
        }
        self.media_dialog.update(cx, |view, cx| view.set_error(request, "草稿状态已变化，请核对后重试。", cx));
    }

    pub(super) fn reference_preparing(&self) -> bool {
        matches!(self.reference_request, Some((InlineReferenceAction::Choose(..), _))) && self.references.pending()
            && self.reference_scope.as_ref().is_some_and(|(selection, ..)| self.chat.selection() == Some(selection))
    }

    pub(super) fn reference_selection(&self, content: &Entity<MainView>, cx: &App) -> Option<&Selection> {
        self.media_selection().filter(|s|
            !self.media_active(cx) && content.read(cx).active_backend_media_route(cx) == Some(s.route.as_str()))
    }

    pub fn retire_inline_references(&mut self, cx: &mut App) {
        self.references.retire_display();
        self.reference_surface = false;
        self.reference_cancelled = false;
        self.reference_notice = None;
        self.reference_media = None;
        if self.reference_scope.take().is_some() { self.project_inline_references(cx); }
    }

    /// Editor/visibility observations only project local intent. Mouse activation
    /// is the only dispatch path for listing and candidate preparation.
    pub fn sync_inline_references(&mut self, allowed: bool, editor_changed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(selection) = self.reference_selection(content, cx).filter(|_| allowed) else {
            if self.reference_surface { self.retire_inline_references(cx); }
            return;
        };
        if editor_changed || !self.reference_surface || self.reference_scope.as_ref().is_some_and(|(s, ..)| s != selection) {
            let current = content.update(cx, |view, cx| view.inline_trigger(&selection.route, window, cx))
                .map(|(draft, trigger)| (selection.clone(), draft, trigger));
            self.reference_surface = true;
            if self.reference_scope != current {
                self.references.retire_display();
                self.reference_media = current.as_ref().and_then(|(selection, draft, _)| {
                    content.read(cx).backend_media(&selection.route, cx).filter(|m|
                        m.attachment_ids() == draft.attachment_ids && m.reference_ids() == draft.reference_ids)
                });
                self.reference_scope = current;
                self.reference_cancelled = false;
                self.reference_notice = None;
                self.project_inline_references(cx);
            }
        }
    }

    fn project_inline_references(&mut self, cx: &mut App) {
        self.reference_generation = self.reference_generation.saturating_add(1);
        let generation = self.reference_generation;
        let controls = (generation != u64::MAX && self.reference_scope.is_some() && !self.reference_cancelled).then(|| {
            use InlineReferenceAction as Action;
            let mut status = self.reference_notice.map(Into::into);
            let mut actions = Vec::new();
            if self.references.pending() {
                status = None;
            } else if let Some((message, rows)) = self.references.controls() {
                status = Some(message.into());
                actions.extend(rows.into_iter().map(|(token, index, label)| (Action::Choose(token, index), label.into())));
            } else {
                actions.push((Action::List, "查找引用文件".into()));
            }
            if !self.references.pending()
                && let Some((_, draft, trigger)) = &self.reference_scope
                && let Some(media) = &self.reference_media
            {
                let query = trigger.query.to_lowercase();
                let rows = media.attachments.iter().enumerate().filter_map(|(i, item)| {
                    let number = format!("图像 {}", i + 1);
                    (item.name.to_lowercase().contains(&query) || number.contains(&query))
                        .then(|| (Action::Choose(LOCAL_REFERENCE_ROWS, i), format!("{number} · {}", item.name).into()))
                }).chain(media.references.iter().enumerate().filter_map(|(i, item)| {
                    item.name.to_lowercase().contains(&query).then(||
                        (Action::Choose(LOCAL_REFERENCE_ROWS, draft.attachment_ids.len() + i), item.name.clone().into()))
                }));
                actions.splice(0..0, rows);
            }
            let cancel_at = if matches!(actions.first(), Some((Action::List, _))) { 1 } else { 0 };
            actions.insert(cancel_at, (Action::Cancel, "取消".into()));
            InlineReferenceControls { generation, status, actions }
        });
        self.panel.update(cx, |view, cx| view.set_inline_references(controls, cx));
    }

    pub fn inline_reference_action(&mut self, request: &InlineReferenceRequest, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.reference_generation != request.generation || self.reference_cancelled { return; }
        self.sync_inline_references(true, true, content, window, cx);
        if self.reference_generation != request.generation { return; }
        let Some((selection, draft, trigger)) = self.reference_scope.as_ref() else { return; };
        if request.action == InlineReferenceAction::Cancel {
            self.references.retire_display();
            self.reference_cancelled = true;
        } else {
            if self.references.pending() { return; }
            if let InlineReferenceAction::Choose(LOCAL_REFERENCE_ROWS, index) = request.action {
                let Some(id) = draft.attachment_ids.iter().chain(&draft.reference_ids).nth(index) else { return; };
                if content.update(cx, |view, cx| view.insert_backend_media_reference(
                    &selection.route, draft, id, Some(trigger), window, cx))
                {
                    self.retire_inline_references(cx);
                } else {
                    self.reference_notice = Some("引用未加入 · 草稿已保留");
                    self.project_inline_references(cx);
                }
                self.dirty = true;
                return;
            }
            let result = match request.action {
                InlineReferenceAction::List => self.references.list(selection, draft, trigger),
                InlineReferenceAction::Choose(token, index) => self.references.choose(token, index, selection, draft, trigger),
                InlineReferenceAction::Cancel => unreachable!(),
            };
            if result.is_ok() {
                self.reference_notice = None;
                self.reference_request = Some((request.action, self.reference_generation.saturating_add(1)));
            } else {
                self.reference_notice = Some("引用操作未提交 · 草稿已保留");
                self.references.retire_display();
            }
        }
        self.project_inline_references(cx);
        self.dirty = true;
    }

    pub(super) fn reference_owner_event(&mut self, event: &OwnerEvent, allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let was_pending = self.references.pending();
        let tracked = self.references.has_pending();
        let context_event = matches!(event, OwnerEvent::Response(r) if matches!(r.method, Method::ReferencesList | Method::ReferencesPrepare))
            || matches!(event, OwnerEvent::Rejected { .. });
        let retired = matches!(event, OwnerEvent::Closed { .. } | OwnerEvent::Fault { .. });
        if retired { self.retire_inline_references(cx); }
        if !retired && (!context_event || !tracked) { return; }
        self.sync_inline_references(allowed && !retired, true, content, window, cx);
        let current = self.reference_scope.as_ref().filter(|_| !self.reference_cancelled)
            .map(|(selection, draft, trigger)| (selection, draft, trigger));
        let output = self.references.owner_event(event, current);
        if was_pending && !self.references.pending() {
            let request = self.reference_request.take();
            if let Some((selection, draft, trigger, path, added)) = output {
                let applied = content.update(cx, |view, cx| {
                    view.apply_inline_reference(&selection.route, &draft, &trigger, &path, added, window, cx)
                });
                if applied {
                    self.retire_inline_references(cx);
                    return;
                }
                self.reference_notice = Some("引用未加入 · 草稿已保留");
            } else if let Some((action, generation)) = request && generation == self.reference_generation {
                self.reference_notice = Some(match action {
                    InlineReferenceAction::Choose(..) => "引用未加入 · 草稿已保留",
                    _ => "引用文件列表暂不可用",
                });
            }
            self.project_inline_references(cx);
        }
    }

    pub(super) fn media_active(&self, cx: &App) -> bool {
        self.media.is_busy() || self.removed.is_some() || self.media_dialog.read(cx).is_open()
    }

    pub(super) fn update_media_view(&mut self, visible: bool, context: Option<&MediaContext>, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let dialog = self.media_dialog.read(cx);
        if let Some(selection) = dialog.reading_snapshot() {
            // The dialog intentionally blocks the composer. Use the live chat
            // selection and surface visibility, independent of editor admission.
            let current = visible && window.is_visible() && window.is_window_active()
                && self.active && self.chat.draft_selection_ready() && self.chat.selection() == Some(selection)
                && self.owner.borrow().state() == OwnerState::Ready;
            if !current { self.media_dialog.update(cx, |view, cx| view.retire(window, cx)); }
            return !current;
        }
        if let Some(selection) = dialog.snapshot() {
            if let Some(c) = context.filter(|c| &c.selection == selection)
                && let Some(media) = content.read(cx).backend_media(&c.selection.route, cx)
            {
                self.media_dialog.update(cx, |view, cx| view.set_media(&c.selection, c.draft.revision, media, window, cx));
            } else { self.media_dialog.update(cx, |view, cx| view.retire(window, cx)); }
        }
        if self.preview.as_ref().is_some_and(|request| !self.media_dialog.read(cx).is_current(request)) {
            self.preview = None;
            self.media.retire();
            return true;
        }
        false
    }

    pub(super) fn adopt_media_event(&mut self, event: MediaEvent, paste_allowed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        match event {
            MediaEvent::Prepared { context, media, selected, failure, paste, retired, unused } => {
                let route = &context.selection.route;
                let count = media.attachments.len() + media.references.len();
                let current_source = self.chat.selection() == Some(&context.selection);
                let authorized = !retired && current_source && (!paste || (paste_allowed && self.rich_paste.as_ref().is_some_and(|target|
                    self.paste_context(target, content, window, cx).as_ref() == Some(&context))));
                let applied = authorized && count > 0 && content.update(cx, |view, cx| {
                    let Some(mut next) = view.backend_media(route, cx) else { return false; };
                    next.append(media.clone(), &context.draft.text)
                        && view.replace_backend_media(route, &context.draft, &next, window, cx)
                });
                if paste {
                    if self.rich_paste.as_ref().is_some_and(|target| target.route == context.selection.route
                        && target.selection == context.selection.revision && target.draft == context.draft) {
                        self.rich_paste = None;
                    }
                    let rejected = if applied { DraftMedia::default() } else { media };
                    // These exact receipts were never published to an editor/journal.
                    // Keep them when the original selection no longer authorizes release.
                    if paste_allowed && (!rejected.is_empty() || !unused.is_empty())
                        && let Some(current) = self.media_context(content, window, cx).filter(|c| c.selection == context.selection)
                    {
                        let _ = self.media.release_unused(current, rejected, unused);
                    }
                    if authorized || (paste_allowed && self.chat.selection() == Some(&context.selection)) {
                        self.notice = if !applied { Some(PASTE_NOT_ADDED) }
                            else if failure.is_some() || count != selected { Some("已加入部分剪贴板文件 · 其余未加入") }
                            else { None };
                    }
                    self.dirty = true;
                    return;
                }
                if current_source {
                    self.notice = if !applied { Some("附件未加入 · 已有草稿保留") }
                        else if failure.is_some() || count != selected { Some("已加入部分文件 · 其余文件未加入") }
                        else { None };
                }
            }
            MediaEvent::Recalled { context, key, entry_id, result } => {
                let route = &context.selection.route;
                let current = key.filter(|_| paste_allowed && self.chat.selection() == Some(&context.selection));
                match result {
                    Ok((text, media)) => {
                        content.update(cx, |view, cx| {
                            let applied = current.is_some_and(|key| view.finish_input_recall(route, &context.draft,
                                key, &entry_id, &text, &media, window, cx));
                            if !applied { view.retire_recall_media(route, media, cx); }
                        });
                    }
                    Err(_) if current.is_some() => self.notice = Some("附件取回失败，原稿已保留。"),
                    Err(_) => {}
                }
            }
            MediaEvent::Preview { context, id, result } => {
                if self.preview.as_ref().is_some_and(|r| r.snapshot() == &context.selection
                    && r.media_version() == context.draft.revision
                    && matches!(r.action(), MediaDialogAction::Preview(selected) if selected == &id))
                    && let Some(request) = self.preview.take() {
                    self.media_dialog.update(cx, |view, cx| match result {
                        Ok(image) => view.set_preview(&request, image, window, cx),
                        Err(_) => view.set_error(&request, "快照预览暂不可用，草稿已保留。", cx),
                    });
                }
            }
            MediaEvent::Released(ReleaseOutcome::Unknown(_)) => {
                eprintln!("[oneiron-native] draft media cleanup outcome unknown");
            }
            MediaEvent::Released(_) => {} // Private cleanup never changes a draft.
        }
        self.dirty = true;
    }
}
