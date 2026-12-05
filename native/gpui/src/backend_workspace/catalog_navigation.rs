//! Explicit sidebar intent and the editor/publication guard for catalog opens.
use super::{App, DraftReceipt, Entity, MainView, OwnerEvent, Selection, Window, Workspace, empty_draft};
use pion_native_dev::conversation_state::ConversationTarget;

const BLOCKED: &str = "请先关闭弹窗、结束输入法组合及在途操作，再点选会话。原草稿已保留。";
const DRAFT: &str = "请先处理当前输入框里的草稿，再打开目标会话。原草稿已保留。";
const PENDING: &str = "正在核验会话，请等待后重新点选。";
const STALE: &str = "会话目录已更新，请重新点选仍可用的会话。";
const FAILED: &str = "未能确认目标会话；当前目录及草稿已保留，可重新点选。";

impl Workspace {
    pub(crate) fn catalog_navigation_pending(&self) -> bool { self.chat.catalog_open().is_some() }

    /// Retire catalog-backed clicks immediately; keep the transport slot until
    /// its real receipt. The normal session list remains independently usable.
    pub(super) fn refresh_project_catalog(&mut self) {
        self.retire_session_menu();
        self.project_catalog.refresh();
        self.chat.retire_catalog_open(false);
    }

    pub(super) fn catalog_generation_for(&self, target: &ConversationTarget) -> Option<u64> {
        let generation = self.project_catalog.generation();
        (generation > 0 && self.project_catalog.contains(target)).then_some(generation)
    }

    pub(crate) fn open_sidebar_session(&mut self, catalog: Option<(ConversationTarget, String)>,
        route: Option<&str>, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.retire_session_menu();
        if !exposed || self.workbench_preclose_pending() || self.rewind_holds_selection() || self.pending_jump.is_some() {
            self.workbench_notice(BLOCKED);
            return;
        }
        if let Some(flight) = self.chat.catalog_open() {
            // Double-clicking the same row must not cancel its own verification.
            // A different target may retire display, but does not steal the slot.
            if catalog.as_ref().is_none_or(|(target, _)| target != flight.target()) {
                self.chat.retire_catalog_open(false);
                self.workbench_notice(PENDING);
            }
            return;
        }
        let Some((target, label)) = catalog.filter(|_| self.chat.interactive()) else {
            if route.is_some() || !self.chat.interactive() { self.select(route, cx); }
            return;
        };
        // The active list and allocated drafts have their own exact identity
        // proof. A queued/loading/failed project catalog does not revoke it.
        if let Some(route) = self.chat.ordinary_catalog_route(&target).map(str::to_owned) {
            self.select(Some(&route), cx);
            return;
        }
        let Some(generation) = self.catalog_generation_for(&target) else {
            self.workbench_notice(STALE);
            return;
        };
        if let Err(notice) = self.begin_sidebar_catalog_open(&target, &label, generation, true, exposed, content, window, cx) {
            self.workbench_notice(notice);
        }
    }

    pub(super) fn begin_sidebar_catalog_open(&mut self, target: &ConversationTarget, label: &str, generation: u64, resume: bool,
        exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Result<(), &'static str> {
        if !self.chat.catalog_source_ready() { return Err(BLOCKED); }
        let draft = self.catalog_editor(self.chat.selection(), exposed, content, window, cx)?;
        let source_was_catalog = self.chat.selection().is_some_and(|s| self.project_catalog.contains(&s.target));
        self.chat.begin_catalog_open(target.clone(), label, generation, draft, source_was_catalog, resume).map_err(|_| FAILED)?;
        self.update_panel(cx);
        self.notice = None;
        self.dirty = true;
        Ok(())
    }

    pub(super) fn catalog_editor(&self, source: Option<&Selection>, exposed: bool, content: &Entity<MainView>, window: &mut Window,
        cx: &mut App) -> Result<Option<DraftReceipt>, &'static str> {
        // Recheck actual competing work and the editor itself. The generic
        // navigation/close pending gate is admission-only: a reservation must
        // not invalidate its own ACK, nor does it require editor write access.
        // Root supplies actual picker/overlay exposure. The exact source draft
        // receipt below checks its real IME mark; a retained editor's historical
        // preedit latch must not retire an otherwise valid in-flight click.
        if !exposed || !self.active || !window.is_visible() || !window.is_window_active()
            || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || !content.read(cx).workspace_focus_available()
            || self.panel.update(cx, |view, cx| view.question_composing(window, cx))
            || self.project_picker.selecting() || self.rewind_pending() || self.rewind_holds_selection()
            || self.pending_jump.is_some() || self.drafts.navigation_write_pending() || self.drafts.transaction_pending()
            || !self.accepted_drafts.is_empty() || self.commands.pending() || self.models.pending() || self.slash_modes.busy()
            || self.media_active(cx) || self.reference_preparing() || self.panel.read(cx).resolution_pending()
        {
            return Err(BLOCKED);
        }
        let Some(source) = source else { return Ok(None); }; // No editor route or draft exists for blank selection.
        if !self.drafts.editor_ready(source) { return Err(BLOCKED); }
        let draft = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&source.route, window, cx)).ok_or(BLOCKED)?;
        if !empty_draft(&draft) { return Err(DRAFT); }
        Ok(Some(draft))
    }

    pub(super) fn catalog_navigation_tick(&mut self, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let Some(flight) = self.chat.catalog_open() else { return; };
        // Refresh/loading invalidates destination admission but is not itself
        // proof that the old source was removed. Only a new publication can be.
        let source_missing = self.project_catalog.generation() > flight.generation() && flight.source_was_catalog
            && flight.source().is_some_and(|s| !self.project_catalog.contains(&s.target));
        if self.catalog_generation_for(flight.target()) != Some(flight.generation())
            || !self.catalog_editor(flight.source(), exposed, content, window, cx).is_ok_and(|draft| draft == flight.draft)
        {
            self.chat.retire_catalog_open(source_missing);
        }
    }

    pub(super) fn catalog_navigation_event(&mut self, event: &OwnerEvent, exposed: bool, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App) {
        if !self.catalog_navigation_pending() { return; }
        self.catalog_navigation_tick(exposed, content, window, cx);
        let previous_cwd = self.chat.cwd().to_owned();
        let history_floor = self.chat.tickets().get();
        let Some(result) = self.chat.catalog_open_event(event) else { return; };
        match &result {
            Ok(selection) => {
                self.retire_recovery_display(cx);
                self.retire_inline_references(cx);
                self.retire_queue_actions();
                self.reading.retire(&mut self.chat);
                self.reset_history_navigation();
                self.placement = None;
                self.media.retire();
                self.removed = None;
                self.retire_command_display();
                self.retire_model_display();
                self.notice = None;
                if previous_cwd != self.chat.cwd() {
                    self.rows.clear();
                    // The one-shot startup journal scan is scoped to the old cwd.
                    // Retire publication while any submitted page still drains.
                    self.draft_catalog.retire();
                    self.recovered_drafts = Some(self.chat.workbench_local_drafts().map(str::to_owned).collect());
                }
                self.unread_selection = selection.target.session_path.as_deref().and_then(|path|
                    self.unread.receipt_for(&selection.target.cwd, path, selection.target.session_id.as_deref()))
                    .and_then(|unread| self.chat.unread_history_ticket(history_floor).ok().map(|ticket| (selection.clone(), unread, ticket)));
            }
            Err(_) if exposed && self.session_menu.is_none() => self.notice = Some(FAILED),
            Err(_) => {},
        }
        self.session_menu_catalog_result(result.as_ref().map_err(|error| *error));
        self.update_panel(cx);
        self.dirty = true;
    }
}
