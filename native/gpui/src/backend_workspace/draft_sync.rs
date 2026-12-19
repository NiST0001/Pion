//! Synchronize editor state with journal receipts and coalesce background saves.
use super::{App, BackendDrafts, DraftAuthorityRenewal, Duration, Entity, Instant, MainView, Window, Workspace};
use crate::backend_drafts::DraftEvent;

impl Workspace {
    pub(super) fn adopt_draft_event(&mut self, event: DraftEvent, content: &Entity<MainView>, window: &mut Window, visible: bool, cx: &mut App) {
        let update = match event {
            DraftEvent::Restore(update) => update,
            DraftEvent::DiscardLocal { cwd, route, result } => {
                if result.is_err() {
                    self.workbench_notice("草稿删除未确认，已保留侧栏项目。");
                    return;
                }
                let current = self.chat.selection().is_some_and(|s| s.route == route && s.target.cwd == cwd);
                if !self.chat.retire_local_draft(&cwd, &route) { return; }
                self.discarded_drafts.entry(cwd).or_default().insert(route.clone());
                self.draft_debounce.remove(&route);
                content.update(cx, |view, cx| view.discard_backend_draft_editor(&route, window, cx));
                if current {
                    self.retire_inline_references(cx);
                    self.media.retire();
                    self.retire_command_display();
                    self.update_panel(cx);
                }
                self.dirty = true;
                return;
            }
        };
        // A catalog reservation retains the exact original editor until its
        // receipt. An already admitted draft read can still restore there;
        // a changed draft then retires the catalog display intent.
        if !visible || !(self.chat.draft_selection_ready() || self.chat.preserves_catalog_draft())
            || self.chat.selection() != Some(&update.selection) {
            let _ = self.drafts.set_selection(None);
            return;
        }
        let route = &update.selection.route;
        let current = if self.drafts.rewind_frozen(&update.selection) && self.rewind_editor_deferred(cx) { None }
            else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(route, window, cx)) };
        self.drafts.check_rewind_editor(&update.selection, content.read(cx).backend_draft_entity(route, cx), current.as_ref());
        let applied = self.drafts.adopt_editor(&update, current.as_ref(), |text, media| {
            content.update(cx, |view, cx| view.restore_backend_draft(route, &update.captured, text, media, window, cx))
        });
        if applied.is_err() { self.notice = Some("草稿恢复暂停 · 原稿已保留"); }
    }

    pub(super) fn settle_accepted_drafts(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        let before = self.accepted_drafts.len();
        self.accepted_drafts.retain(|(route, sent)| content.update(cx, |view, cx|
            view.accept_backend_draft(route, sent, window, cx)).is_none());
        self.accepted_drafts.len() != before
    }

    pub(super) fn draft_cycle(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App, exposed: bool) -> bool {
        if !self.chat.interactive() { return false; }
        let mut changed = false;
        let tickets = self.chat.tickets();
        // Chat has already correlated the selection ACK, even if this cycle
        // will not adopt a visible editor. Keep the unconfirmed intent too so
        // cleanup does not race a newly submitted allocation selection.
        let selection = self.chat.selection().map(|s| (s, self.chat.draft_selection_ready()));
        for s in self.drafts.pending_clears() {
            if matches!(&self.draft_authority_renewal, Some(DraftAuthorityRenewal::Waiting { bound, .. })
                if s.route == bound.route && s.target.cwd == bound.target.cwd) { continue; }
            match self.drafts.flush_clear(&mut self.owner.borrow_mut(), &tickets, &s, selection) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {}
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        self.sync_selection_hold();
        // Transaction holds protect editing/selection, while their own ACKed
        // bind or staged rewind load must continue on the normal draft lane.
        let visible = self.chat.selection().filter(|s| exposed && self.chat.draft_selection_ready()
            && BackendDrafts::scope(s).is_some()).cloned();
        if visible.is_some() || !(self.preserve_rewind_draft_selection() || exposed && self.chat.preserves_catalog_draft()) {
            let _ = self.drafts.set_selection(visible.as_ref());
        }
        if let Some(s) = visible.as_ref().filter(|_| !self.drafts.is_pending()) {
            let editor = if self.drafts.rewind_frozen(s) && self.rewind_editor_deferred(cx) { None }
                else { content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) };
            self.drafts.check_rewind_editor(s, content.read(cx).backend_draft_entity(&s.route, cx), editor.as_ref());
            match self.drafts.request_source(&mut self.owner.borrow_mut(), &tickets, s, editor.as_ref()) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(s, reason); changed = true; }
            }
        }
        for s in self.drafts.sources() {
            let Some(editor) = content.read(cx).backend_draft_receipt(&s.route, cx) else { continue; };
            if !self.drafts.needs_save(&s, &editor) {
                self.draft_debounce.remove(&s.route);
                continue;
            }
            let now = Instant::now();
            let deadline = self.draft_debounce.entry(s.route.clone()).or_insert((0, now));
            if deadline.0 != editor.revision {
                *deadline = (editor.revision, now + Duration::from_millis(280));
                changed = true;
            }
            if now < deadline.1 || self.drafts.is_pending() { continue; }
            let Some(editor) = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&s.route, window, cx)) else { continue; };
            match self.drafts.flush(&mut self.owner.borrow_mut(), &tickets, &s, &editor) {
                Ok(Some(_)) => { changed = true; break; }
                Ok(None) => {},
                Err(reason) => { self.drafts.lock_source(&s, reason); changed = true; }
            }
        }
        changed
    }
}
