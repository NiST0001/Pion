//! Drives the existing workspace owner and routes receipts in their original order.
use super::{Workspace, composer_media::RemovedMedia};
use crate::{
    backend_chat::{BackendEvent, SendFailure, StopOutcome},
    backend_drafts::SendAck,
    composer_view::MainView,
    draft_catalog::DraftCatalog,
};
use gpui::{App, Entity, Window};
use pion_native_dev::{
    agent_wire::AgentMethod as Method, conversation_state::SendOutcome, p7_display::Metadata,
    read_only_owner::OwnerEvent,
};

impl Workspace {
    /// This pump does not depend on rendering, including while the window is
    /// hidden. Use the successful shared-frame receipt only for initial startup.
    pub fn poll(&mut self, frame_submitted: bool, history_visible: bool, model_visible: bool, history_input_allowed: bool, catalog_input_allowed: bool, sessions_visible: bool, tool_images_visible: bool, media_visible: bool, references_allowed: bool, clipboard_visible: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> (bool, bool) {
        // Gate the private media lane before handling any queued disclosure or reply.
        let mut changed = self.chat.set_tool_images_visible(tool_images_visible);
        if !tool_images_visible {
            // The parent transcript can skip layout entirely (e.g. a child
            // takes over), so also retire the private atlas sources here.
            for image in std::mem::take(&mut self.tool_image_display).into_values().flatten() {
                let _ = window.drop_image(image);
            }
        }
        for source in self.tool_image_intents.take_outputs() {
            if history_input_allowed && window.is_window_active() { self.chat.request_output(source); }
        }
        for (source, open) in self.tool_image_intents.take() {
            changed = true;
            if !open {
                self.chat.hide_tool_image(&source);
                self.tool_image_display.remove(&source.key());
            } else if tool_images_visible && history_input_allowed && window.is_window_active()
                && self.chat.request_tool_image(&source).is_ok() {
                self.tool_image_display.entry(source.key()).or_insert(None);
            }
        }
        self.workbench_navigation_tick(content, window, cx);
        self.project_picker_tick(content, window, cx);
        self.catalog_navigation_tick(catalog_input_allowed, content, window, cx);
        if frame_submitted && let Some(paths) = self.paths.take() {
            let _ = self.owner.borrow_mut().connect(paths);
            changed = true;
        }
        let media_was_busy = self.media.is_busy();
        let paste_allowed = clipboard_visible && history_input_allowed;
        let owner_was_joined = self.owner.borrow().close_observed();
        self.layout_port.pump(&mut self.owner.borrow_mut(), &self.chat.tickets());
        let events = self.owner.borrow_mut().poll();
        let mut pending_target = None;
        // Navigation is a handoff for this poll turn only.
        self.pending_command_pane = None;
        self.observe_model_visibility(model_visible);
        if self.command_reading_visibility.is_some_and(|generation| generation != self.media_dialog.read(cx).reading_generation()) {
            self.retire_command_display();
            changed = true;
        }
        changed |= self.recheck_slash_intent(history_input_allowed, content, window, cx);
        changed |= self.poll_history_input(history_input_allowed, content, window, cx);
        let queue_input_blocked = self.queue_projected
            && (!history_visible || !media_visible || self.queue_input_unavailable(content, window, cx));
        if self.queue_input_blocked != queue_input_blocked {
            self.queue_input_blocked = queue_input_blocked;
            changed = true;
        }
        if queue_input_blocked && self.queue_actions.scope.is_some() {
            self.retire_queue_actions();
            changed = true;
        }
        self.recheck_markdown_link(history_input_allowed, content, window, cx);
        for event in events {
            self.recheck_markdown_link(history_input_allowed, content, window, cx);
            self.markdown_link_event(&event);
            changed |= self.chat.catalog.observe(&event);
            // A settled page frees the existing single slot immediately. The
            // guardian's shared wake schedules this turn without a 25ms/page wait.
            changed |= self.chat.tick_catalog();
            self.catalog_navigation_tick(catalog_input_allowed, content, window, cx);
            self.catalog_navigation_event(&event, catalog_input_allowed, cx);
            if self.terminal.update(cx, |pane, cx| pane.owner_event(&event, cx)) { continue; }
            changed = true;
            self.children.observe(&event);
            self.sidebar_patch_event(&event);
            self.workbench_owner_event(&event, content, window, cx);
            self.project_picker_event(&event, content, window, cx);
            self.slash_mode_event(&event, history_input_allowed, content, window, cx);
            // Reuse the startup display.read flight and its ticket/epoch admission.
            let display_read = self.layout_port.event(&self.owner.borrow(), &event);
            changed |= display_read;
            if display_read && let OwnerEvent::Response(response) = &event
                && response.method == Method::DisplayRead
                && let Some(metadata) = response.result.as_ref().ok().and_then(|value| Metadata::parse(value).ok())
                && metadata.ready
            {
                self.show_duration = metadata.preferences.show_duration.unwrap_or(true);
                self.display_preferences = metadata.preferences.clone();
                content.update(cx, |view, cx| { if view.set_history_prefs(&metadata.preferences) { cx.notify(); } });
                self.display_metadata = Some(metadata);
            }
            self.favorites.event(&mut self.owner.borrow_mut(), &self.chat.tickets(), &event);
            self.reference_owner_event(&event, references_allowed, content, window, cx);
            self.auth.owner_event(&event);
            if let OwnerEvent::Domain(pion_native_dev::agent_wire::Incoming::Event {
                connection_epoch, channel, value, ..
            }) = &event
                && channel == "pion:display-invalidated"
                && let Some(domains) = pion_native_dev::agent_wire::display_invalidated_domains(value) {
                if domains & 8 != 0 { self.auth.display_invalidated(*connection_epoch); }
                if *connection_epoch == self.chat.epoch() {
                    self.interaction_recovery.invalidate(*connection_epoch, domains);
                    self.cached_display_dirty |= domains & (16 | 32 | 64);
                }
            }
            self.sync_auth_device_code(cx);
            // Process every retirement even if the descriptor would return
            // to the same value later in this batch, before the next paint.
            changed |= self.recheck_auth_text(cx);
            self.model_owner_event(&event, model_visible);
            for (intent, displayed, outcome) in self.slash_owner_event(&event, history_input_allowed, content, window, cx) {
                self.finish_command(intent, displayed, outcome, content, window, cx);
            }
            let current = if media_visible && self.media_active(cx) { self.media_context(content, window, cx) } else { None };
            changed |= self.update_media_view(media_visible, current.as_ref(), content, window, cx);
            self.check_rich_paste(paste_allowed, content, window, cx);
            if let Some(output) = self.media.on_event(self.chat.epoch(), &event, current.as_ref()) {
                self.adopt_media_event(output, paste_allowed, content, window, cx);
            }
            if self.thumbnails.is_pending() {
                let thumbnail = if media_visible && self.thumbnails.is_busy() { self.media_context(content, window, cx) } else { None };
                if let Some(event) = self.thumbnails.on_event(self.chat.epoch(), &event, thumbnail.as_ref()) {
                    content.update(cx, |view, cx| view.adopt_thumbnail(event, cx));
                }
            }
            self.queue_thumbnails.on_event(&self.chat, &event);
            self.reading.wire_event(self.chat.epoch(), &event);
            if let Some(result) = self.draft_catalog.handle_event(self.chat.epoch(), &event) {
                match result {
                    Ok(routes) if self.draft_catalog.cwd() == self.chat.cwd() => self.recovered_drafts = Some(routes),
                    Err(_) if self.draft_catalog.cwd() == self.chat.cwd() => self.notice = Some("草稿列表未载入 · 已有草稿保留"),
                    _ => {},
                }
            }
            if let Some(output) = self.drafts.handle_event(self.chat.epoch(), &event) {
                self.adopt_draft_event(output, content, window, history_visible || catalog_input_allowed, cx);
            }
            if let OwnerEvent::Response(response) = &event
                && matches!(response.method, Method::HistoryPage | Method::HistoryIndex)
            {
                let root = self.chat.history_root_ticket(response.ticket);
                self.guard_history_completion(root, response.method == Method::HistoryIndex,
                    history_visible, history_input_allowed, content, cx);
            }
            pending_target = self.pending_jump_receipt(&event).or(pending_target);
            let discovering_workspace = !self.chat.has_workspace();
            let output = self.chat.handle_event_with_sidebar_open(event, self.pending_sidebar_open.is_some());
            if discovering_workspace && self.chat.has_workspace() {
                self.draft_catalog = DraftCatalog::new(self.chat.epoch(), self.chat.cwd().to_owned());
            }
            if !matches!(&output, Some(BackendEvent::QueueEditFinished { .. }))
                && self.queue_edit_capture.as_ref().is_some_and(|c| {
                    self.queue_scope(cx) != Some(c.scope) || !self.chat.queue_edit_source_current()
                })
            {
                self.queue_edit_capture = None;
            }
            // Retire invalid captures even when several receipts arrive before the next paint.
            self.recheck_queue_actions();
            self.recheck_session_menu_selection();
            if let Some(output) = output {
                self.update_panel(cx);
                match output {
                    BackendEvent::Owner(event) => {
                        if matches!(&event, OwnerEvent::Closed { .. }) {
                            self.cached_display_dirty = 0;
                            self.page.clear();
                            self.reset_history_navigation();
                            self.placement = None;
                        }
                        self.panel_event(event, cx);
                    }
                    BackendEvent::HistoryIndexFinished { ticket, accepted, current } => {
                        self.finish_history_completion(ticket, true, accepted, current, history_visible, content, cx);
                    }
                    BackendEvent::HistoryFinished { ticket, accepted, current } => {
                        self.finish_history_completion(ticket, false, accepted, current, history_visible, content, cx);
                    }
                    BackendEvent::QueueEditFinished { ticket, publish } => {
                        if self.queue_edit_capture.as_ref().is_some_and(|c| c.ticket == ticket)
                            && let Some(capture) = self.queue_edit_capture.take()
                            && publish && history_visible && media_visible && self.queue_scope(cx) == Some(capture.scope)
                            && !self.queue_input_unavailable(content, window, cx)
                        {
                            self.restore_queue_edit(ticket, &capture.draft, content, window, cx);
                        }
                    }
                    BackendEvent::SendFinished { route, receipt, outcome, failure, current, allocated_backend } => {
                        let editor = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&route, window, cx));
                        let ack = self.settle_send_draft(&route, &receipt, &outcome, allocated_backend.as_deref(), editor.as_ref());
                        if current {
                            if matches!(outcome, SendOutcome::NotSent) && failure == Some(SendFailure::ModelUnavailable) {
                                self.model_recovery = self.chat.selection().filter(|s| s.route == route
                                    && s.revision == receipt.selection && s.target == receipt.target).cloned();
                            }
                            self.notice = match (outcome, ack) {
                                (SendOutcome::Unknown, _) | (_, SendAck::Unknown) =>
                                    Some("发送结果未确认，原草稿已保留。请先核对会话历史，避免重复发送。"),
                                (_, SendAck::NotOurs) => Some("草稿回执待确认 · 原稿已保留"),
                                (SendOutcome::Accepted(_), _) => None,
                                (SendOutcome::NotSent, _) => Some(failure.map_or("消息未发出，草稿已保留。", |reason| reason.notice())),
                            };
                        }
                    }
                    BackendEvent::StopFinished { outcome, current: true } => {
                        self.notice = match outcome {
                            StopOutcome::Accepted => None,
                            StopOutcome::NotSent => Some("无法停止本轮。"),
                            StopOutcome::Unknown => Some("若会话仍在运行，可再次停止。"),
                        };
                    }
                    _ => {},
                }
            }
        }
        // Coalesce the whole wire batch. Each domain retains its original real
        // query until settlement, then spends at most one trailing hint.
        self.advance_interaction_recovery(cx);
        self.advance_cached_display_recovery(tool_images_visible, cx);
        if self.unread_selection.as_ref().is_some_and(|(selection, ..)| self.chat.selection() != Some(selection)) {
            self.unread_selection = None;
        }
        if self.active && history_visible && self.chat.session_path().is_some_and(|path| self.unread.contains(path))
            && window.is_window_active() && window.is_visible()
            && let Some(selection) = self.chat.selection()
            && content.read(cx).history_layout_measured(&selection.route)
            && (!self.chat.interactive() || selection.target.cwd != self.chat.cwd() || self.chat.draft_selection_ready())
            && let Some(version) = crate::reading_session::ReadingRowsVersion::complete(&self.chat)
            && let Some(sample) = content.read(cx).history_save_measurement(&selection.route, version)
        {
            if self.unread_selection.as_ref().is_some_and(|(_, _, ticket)| *ticket == Some(version.root))
                && let Some((_, receipt, _)) = self.unread_selection.take() {
                changed |= self.unread.read(receipt);
            } else if sample.following && self.chat.history().is_some_and(|h| !h.can_newer())
                && self.unread.read_painted_tail(&selection.target, version.root) {
                self.unread_selection = None;
                changed = true;
            }
        }
        if let Some((selection, jump, result)) = pending_target
            && history_input_allowed && selection == self.chat.selection_revision()
            && !self.queue_input_unavailable(content, window, cx)
        {
            if self.admits_pending_jump(&jump, cx) && result.is_ok_and(|value|
                self.chat.select_pending_target(&jump.scope.cwd, &jump.scope.path, &value).is_ok()) {
                self.retire_inline_references(cx);
                self.reading.retire(&mut self.chat);
                self.media.retire();
                self.removed = None;
                self.retire_command_display();
                self.update_panel(cx);
                self.notice = None;
            } else {
                self.notice = Some("待处理会话已结束或身份未核验。");
            }
        }
        changed |= self.advance_draft_authority_renewal();
        self.reconcile_draft_authority_renewal();
        if self.model_scope.is_some() && self.model_scope.as_ref() != self.model_selection().or_else(|| self.parked_model_selection()) {
            self.retire_model_display();
            changed = true;
        }
        if self.model_recovery.as_ref() != self.chat.selection() { self.model_recovery = None; }
        if self.owner.borrow().close_observed() {
            if !owner_was_joined {
                self.auth.owner_joined();
                changed = true;
            }
            self.media.owner_joined();
            self.thumbnails.owner_joined();
            self.references.owner_joined();
            self.reference_request = None;
            self.commands.owner_joined();
            self.command_intents.clear();
            self.command_draft = None;
            self.command_reading_visibility = None;
            self.models.owner_joined();
        }
        // Gesture/scope checks apply to logical roots, including work that
        // completed after the last wire chunk and before this host frame.
        for (ticket, index) in self.chat.history_read_roots() {
            self.guard_history_completion(ticket, index, history_visible, history_input_allowed, content, cx);
        }
        if let Some(output) = self.chat.advance_history_load() {
            match output {
                BackendEvent::HistoryFinished { ticket, accepted, current } =>
                    self.finish_history_completion(ticket, false, accepted, current, history_visible, content, cx),
                BackendEvent::HistoryIndexFinished { ticket, accepted, current } =>
                    self.finish_history_completion(ticket, true, accepted, current, history_visible, content, cx),
                _ => {},
            }
            changed = true;
        }
        let queue_draft = self.queue_scope(cx).and_then(|_| self.queue_edit_draft(content, cx));
        changed |= self.queue_actions.set_edit_draft(queue_draft);
        changed |= self.recheck_auth_text(cx);
        changed |= self.settle_accepted_drafts(content, window, cx);
        changed |= self.draft_cycle(content, window, cx, history_visible);
        if history_visible && !self.workbench_destination_pending()
            && !self.chat.selection().is_some_and(|s| self.drafts.discarding(&s.target.cwd, &s.route)) {
            changed |= self.chat.advance_draft_start();
        }
        // A queued click already passed the original drawer input/IME path.
        // Exact slash parameters still need the shown input path before adopting a choice.
        let exact_input = self.model_command.is_some() && model_visible && history_input_allowed
            && !content.update(cx, |view, cx| view.navigation_blocked(window, cx, false));
        if !(model_visible && self.parked_model_selection().is_some()) {
            changed |= self.advance_models(model_visible, exact_input);
        }
        if let Some(selection) = self.model_command.as_ref().map(|intent| intent.selection.clone())
            && self.chat.selection() == Some(&selection) && self.models.take_applied_parameter(&selection)
        {
            let intent = self.model_command.take().unwrap();
            content.update(cx, |view, cx| view.clear_backend_command(&intent.selection.route, &intent.draft, window, cx));
            if self.models.direct_thinking() { self.retire_model_display(); }
            changed = true;
        } else if self.model_command.as_ref().is_some_and(|intent| self.chat.selection() == Some(&intent.selection))
            && let Some(error) = self.models.thinking_command_error() {
            self.command_notice = Some(error.into());
            self.retire_model_display();
            changed = true;
        }
        let reclaim = media_visible && !self.media_active(cx) && content.read(cx).has_retired_media(cx);
        let current = if media_visible && (reclaim || self.media_active(cx)) { self.media_context(content, window, cx) } else { None };
        if reclaim && let Some(c) = current.as_ref() && self.drafts.ready_to_move(&c.selection, &c.draft, false) {
            let retired = content.update(cx, |view, cx| view.take_retired_media(cx));
            let _ = self.media.release_unused(c.clone(), retired, Default::default());
        }
        changed |= self.update_media_view(media_visible, current.as_ref(), content, window, cx);
        if let Some(removed) = self.removed.as_ref() {
            let current = current.as_ref().filter(|c| c.selection == removed.context.selection);
            if current.is_none() || self.drafts.error(&removed.context.selection).is_some() {
                // Keep the Node snapshot if authority or durable publication is uncertain.
                self.removed = None;
                changed = true;
            } else if let Some(c) = current.filter(|c| c.draft.revision >= removed.context.draft.revision
                && self.drafts.saved_exact(&c.selection, &c.draft))
            {
                let RemovedMedia { kind, id, .. } = self.removed.take().unwrap();
                let _ = self.media.release(c.clone(), kind, &id);
                changed = true;
            }
        }
        self.check_rich_paste(paste_allowed, content, window, cx);
        let output = self.media.drive(&mut self.owner.borrow_mut(), &self.chat.tickets(), current.as_ref());
        if let Some(output) = output { self.adopt_media_event(output, paste_allowed, content, window, cx); changed = true; }
        changed |= media_was_busy && !self.media.is_busy();
        // Decode one private image at a time, independently of picker/remove/send input.
        if media_visible && !self.thumbnails.is_pending()
            && let Some(id) = content.read(cx).missing_thumbnail(cx)
            && let Some(context) = self.media_context(content, window, cx)
            && self.thumbnails.preview(context.clone(), &id).is_ok()
            && let Some(event) = self.thumbnails.drive(&mut self.owner.borrow_mut(), &self.chat.tickets(), Some(&context)) {
            content.update(cx, |view, cx| view.adopt_thumbnail(event, cx));
        }
        let queue_open = history_visible && media_visible && content.read(cx).queue_drawer_current(window, cx);
        changed |= self.queue_thumbnails.poll(&self.chat, queue_open, |image| { let _ = window.drop_image(image); });
        if self.project_picker.reopen && self.chat.listed() {
            self.project_picker.reopen = false;
            self.prepare_home(cx);
            changed = true;
        }
        changed |= self.chat.tick_catalog();
        changed |= self.children.tick(&mut self.owner.borrow_mut(), self.chat.interactive() && sessions_visible);
        if self.active && self.chat.interactive() && self.chat.has_workspace() {
            let tickets = self.chat.tickets();
            if self.draft_catalog.tick(&mut self.owner.borrow_mut(), &tickets).is_err() {
                self.notice = Some("草稿列表未载入 · 已有草稿保留");
                changed = true;
            }
        }
        // The row click already passed input/IME admission. Its accepted
        // activation follows the selected owner even during temporary input pause.
        changed |= self.chat.advance_row_open();
        changed |= self.advance_footer_jump(history_visible, content, cx);
        changed |= self.advance_keyword(history_visible);
        changed |= self.reading.tick(&mut self.chat, content, history_visible, cx);
        changed |= self.prefetch_history_index(history_input_allowed && window.is_window_active(), content, cx);
        self.advance_slash_mode(history_input_allowed, content, window, cx);
        self.sync_inline_references(references_allowed, false, content, window, cx);
        changed |= self.recheck_slash_intent(history_input_allowed, content, window, cx);
        self.dirty |= changed;
        self.terminal.update(cx, |pane, cx| {
            pane.set_scope(self.chat.terminal_scope(), window, cx);
            pane.poll(&mut self.owner.borrow_mut(), &self.chat.tickets(), cx);
        });
        let keep = self.paths.is_some() || self.commands.pending() || self.owner.borrow().is_pending();
        (keep, changed)
    }
}
