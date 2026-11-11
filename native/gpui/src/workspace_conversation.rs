//! Ordinary workspace business wiring; the parent retains the one transport owner.
use super::*;

pub(super) fn interactive_status(value: &Value) -> Option<String> {
    if value["agentEnabled"] != true || value.get("readOnly").is_some() { return None; }
    Some("本地业务服务就绪".into())
}
/// Decode only the source candidate echoed by the private take transaction.
/// A local draft has no HistoryTarget and allocates no SDK identity.
fn effect_target(value: &Value, new_draft: bool) -> Option<crate::conversation_state::ConversationTarget> {
    let cwd = value["cwd"].as_str().filter(|cwd| valid_cwd(cwd))?.to_owned();
    if new_draft {
        if !value["sessionPath"].is_null() || !value["sessionId"].is_null() { return None; }
        return Some(crate::conversation_state::ConversationTarget::new_session(cwd));
    }
    let path = value["sessionPath"].as_str().filter(|s| s.starts_with('/') && !s.contains('\0'))?;
    let id = value["sessionId"].as_str().filter(|s| !s.is_empty() && !s.contains('\0'))?;
    Some(crate::conversation_state::ConversationTarget { cwd, session_path: Some(path.into()), session_id: Some(id.into()) })
}
impl ReadOnlyView {
    /// The centralized tool projection shares the selected conversation's real
    /// state admission. Its owner is pinned by a verified state, never an event.
    fn project_live_tools(&mut self, key: &str, epoch: u64, selection: u64, channel: &str, value: &Value, cx: &mut Context<Self>) {
        if !self.active || !self.ready || self.state != OwnerState::Ready || self.epoch != Some(epoch)
            || self.selection != selection || self.selected.as_deref() != Some(key) { return; }
        let Some(pane) = self.panes.get(key).map(|pane| pane.view.clone()) else { return; };
        let Some(target) = pane.read(cx).target().cloned() else { return; };
        self.live_tools.retain(|key, _| self.conversations.contains_key(key));
        let same_scope = self.live_tools.get(key).is_some_and(|owner|
            owner.matches(epoch, selection, &target.cwd, &target.session_path));
        if channel == "pion:agent-state" {
            if value["sessionId"].as_str() != Some(target.session_id.as_str()) { return; }
            if !same_scope {
                let Ok(owner) = crate::live_projection::LiveToolReceipts::from_state(epoch, selection,
                    &target.cwd, &target.session_path, value) else { return; };
                self.live_tools.insert(key.into(), owner);
            } else if self.live_tools.get_mut(key).unwrap().accept_state(value).is_err() { return; }
        } else if channel == "pion:agent-event" {
            if !same_scope || self.live_tools.get_mut(key).unwrap().accept_event(epoch, selection, value).is_err() { return; }
        } else { return; }
        let Ok(tools) = self.live_tools[key].receipts() else { return; };
        pane.update(cx, |pane, cx| { pane.set_live_tool_receipts(epoch, selection, tools, cx); });
    }
    /// Catalog pages add display rows only. Existing rows, composer Entities and
    /// their dirty/IME/CAS state survive every page, including a fresh first page.
    pub(super) fn merge_draft_list_rows(&mut self, rows: Vec<pion_native_dev::draft_persistence::DraftKey>) {
        for key in rows {
            if let Some(id) = key.local_draft_id {
                self.drafts.entry(format!("draft:{id}")).or_insert(LocalDraftRow { cwd: key.cwd, target: None });
            }
        }
    }
    /// Reserve the fresh revision BEFORE sending the old-source take request.
    /// Any subsequent B navigation therefore receives a strictly newer revision.
    pub(super) fn take_session_effect(&mut self, event: &crate::p4_sessions::SessionOperationReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.effect_pending.is_empty() { return; }
        if self.conversations.len() + self.creating.len() >= ROW_WINDOW {
            self.notice = "接管内容已保留；常驻会话容量已满，原输入保持。"; cx.notify(); return;
        }
        let scope = self.business_scope(cx);
        let Some((effect_id, fresh)) = event.take_candidate(&scope) else { return; };
        let new_draft = event.payload["effect"]["kind"] == "new-draft";
        if effect_target(&fresh, new_draft).is_none() || self.visibility == u64::MAX { return; }
        let Some(key) = self.selected.clone() else { return; };
        let Some(view) = self.conversations.get(&key).map(|slot| slot.view.clone()) else { return; };
        let revision = fresh["selectionRevision"].as_u64().unwrap();
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) else { return; };
        let Some(draft) = view.update(cx, |v, cx| v.capture_empty_draft_receipt(window, cx)) else {
            self.notice = "接管已保留：请先处理当前正文、图片、引用或待处理输入；原草稿保持。"; cx.notify(); return;
        };
        if draft.epoch != scope.epoch || draft.selection != scope.selection || scope.target.as_ref() != Some(&draft.target) {
            view.update(cx, |v, cx| v.release_session_effect(&draft, cx)); return;
        }
        self.selection = revision; self.tickets.set(ticket);
        let params = json!({"domain":"sessions","operation":"effect.take","target":scope.target.as_ref().map(|t| t.wire(scope.selection)),
            "intentRevision":ticket,"args":{"effectId":effect_id,"target":fresh,"selectionEpoch":scope.epoch,"selectionIntent":scope.selection,
            "draftRevision":draft.revision,"viewEpoch":scope.epoch,"rootEmpty":true}});
        let admitted = self.owner.borrow_mut().request(ReadMethod::BusinessRequest, params, ticket).is_ok();
        if admitted {
            self.effect_pending.insert(ticket, SessionEffectFlight { key, old_scope: scope, draft, fresh, effect_id, new_draft, ack: false });
        } else {
            view.update(cx, |v, cx| v.release_session_effect(&draft, cx));
            self.recover_session_effect_selection(cx);
        }
        cx.notify();
    }
    fn recover_session_effect_selection(&mut self, cx: &mut Context<Self>) {
        // Take may already have adopted. Never restore the old revision or replay
        // take; re-admit the still selected old pane at another fresh revision.
        self.advance_selection();
        if let Some(view) = self.selected.as_ref().and_then(|key| self.conversations.get(key)).map(|s| s.view.clone()) {
            view.update(cx, |v, cx| v.set_active(false, self.epoch.unwrap_or(0), self.selection, cx));
        }
        self.sync_panes(cx);
        self.notice = "接管未应用；原输入保留，私有内容等待明确恢复。";
    }
    pub(super) fn session_effect_response(&mut self, response: Response, window: &mut Window, cx: &mut Context<Self>) {
        let Some(flight) = self.effect_pending.get(&response.ticket) else { return; };
        if response.connection_epoch != flight.old_scope.epoch || response.method != ReadMethod::BusinessRequest { return; }
        let flight = self.effect_pending.remove(&response.ticket).unwrap();
        let expected_target = if flight.ack { flight.fresh.clone() } else { flight.old_scope.target.as_ref().map(|t| t.wire(flight.old_scope.selection)).unwrap_or(Value::Null) };
        let operation = if flight.ack { "effect.ack" } else { "effect.take" };
        let payload = response.result.as_ref().ok().filter(|v| v["domain"] == "sessions" && v["operation"] == operation
            && v["target"] == expected_target && v["intentRevision"] == response.ticket).map(|v| &v["payload"]);
        if flight.ack {
            if payload.is_none_or(|p| p["phase"] != "acknowledged" || p["effectId"] != flight.effect_id
                || p["target"] != flight.fresh || p["appliedReceipt"] != flight.draft.revision + 1) { self.notice = "已应用内容保留；私有源 ACK 待确认，请勿重复接管。"; }
            // Obtain ordinary trust/policy/state receipts before enabling Send.
            if let Some(slot) = self.conversations.get(&flight.key) { slot.view.update(cx, |v, cx| v.set_active(false, self.epoch.unwrap_or(0), self.selection, cx)); }
            self.sync_panes(cx); cx.notify(); return;
        }
        let view = self.conversations.get(&flight.key).map(|s| s.view.clone());
        let current = self.active && self.ready && self.state == OwnerState::Ready && self.epoch == Some(flight.old_scope.epoch)
            && self.selected.as_ref() == Some(&flight.key) && self.selection == flight.fresh["selectionRevision"].as_u64().unwrap_or(0)
            && view.as_ref().is_some_and(|v| v.update(cx, |v, cx| v.session_effect_reserved(&flight.draft, window, cx)));
        let valid = payload.filter(|p| p["phase"] == "taken" && p["effectId"] == flight.effect_id && p["target"] == flight.fresh
            && p["viewEpoch"] == flight.old_scope.epoch && p["draftRevision"] == flight.draft.revision
            && (if flight.new_draft { p["kind"] == "new-draft" && p["text"] == "" && p["attachments"] == json!([]) } else { p.get("kind").is_none() })
            && p["text"].is_string() && p["attachments"].is_array());
        if let Some(view) = view { view.update(cx, |v, cx| v.release_session_effect(&flight.draft, cx)); }
        if !current || valid.is_none() {
            if self.active && self.ready && self.selected.as_ref() == Some(&flight.key)
                && self.selection == flight.fresh["selectionRevision"].as_u64().unwrap_or(0) {
                self.recover_session_effect_selection(cx);
            } else { self.sync_panes(cx); }
            cx.notify(); return;
        }
        let payload = valid.unwrap();
        let Some(actual) = effect_target(&flight.fresh, flight.new_draft) else { self.recover_session_effect_selection(cx); return; };
        if self.cwd.as_deref() != Some(actual.cwd.as_str()) && self.visibility == u64::MAX {
            self.recover_session_effect_selection(cx); return;
        }
        let target = actual.history_target();
        // A fresh key keeps original cached composer, reading and subscriptions.
        let key = if flight.new_draft {
            let Some(id) = pion_native_dev::draft_persistence::new_local_id() else { self.recover_session_effect_selection(cx); return; };
            format!("draft:{id}")
        } else { format!("effect-intent:{}", self.selection) };
        let epoch = flight.old_scope.epoch; let selection = self.selection; let tickets = self.tickets.clone();
        let fresh_view = cx.new(|cx| match &target {
            Some(target) => ConversationPane::new(target.clone(), epoch, selection, tickets, window, cx),
            None => ConversationPane::new_session(actual.cwd.clone(), epoch, selection, tickets, window, cx),
        });
        if let Some(id) = key.strip_prefix("draft:") { fresh_view.update(cx, |v, _| v.set_local_draft_id(id)); }
        let Some(applied) = fresh_view.update(cx, |v, cx| v.apply_session_effect(&actual, epoch, selection,
            flight.draft.revision, payload["text"].as_str().unwrap(), &payload["attachments"], window, cx)) else {
            self.recover_session_effect_selection(cx); return;
        };
        let request_key = key.clone();
        let requests = cx.subscribe(&fresh_view, move |this, source, request: &ConversationRequest, cx| {
            if this.conversations.get(&request_key).is_some_and(|s| s.view == source) { this.admit_conversation(&request_key, request, cx); }
        });
        let update_key = key.clone();
        let updates = cx.subscribe(&fresh_view, move |this, source, update: &ConversationUpdate, cx| {
            if !this.conversations.get(&update_key).is_some_and(|slot| slot.view == source) { return; }
            match update {
                ConversationUpdate::Snapshot(info) => {
                    if this.selected.as_ref() == Some(&update_key) {
                        if let Some(p) = this.panes.get(&update_key) { p.view.update(cx, |v, cx| v.domain_at(this.epoch.unwrap_or(0), this.selection, "pion:agent-state", info, cx)); }
                        this.project_live_tools(&update_key, this.epoch.unwrap_or(0), this.selection, "pion:agent-state", info, cx);
                    }
                },
                ConversationUpdate::AllocatedTarget(target) => this.adopt_conversation(&update_key, target.clone(), cx),
            }
        });
        fresh_view.update(cx, |v, cx| v.set_palette(self.palette, cx));
        self.conversations.insert(key.clone(), ConversationSlot { view: fresh_view, _requests: requests, _updates: updates });
        self.drafts.insert(key.clone(), LocalDraftRow { cwd: actual.cwd.clone(), target: target.clone() });
        if let Some(target) = target {
            self.aliases.insert(source_key(&target), key.clone());
            let tickets = self.tickets.clone();
            let pane = cx.new(|cx| HistoryPane::new(target, epoch, selection, tickets, cx));
            let event_key = key.clone();
            let events = cx.subscribe(&pane, move |this, _, event: &HistoryPaneEvent, cx| match event {
                HistoryPaneEvent::Read(request) => this.admit_history(&event_key, request.clone(), cx),
                HistoryPaneEvent::Reading { ticket, method, params } => this.admit_reading(&event_key, *ticket, *method, params.clone(), cx),
                HistoryPaneEvent::Resource(intent) => this.resource_intent(&event_key, intent, cx),
            });
            pane.update(cx, |v, cx| v.set_palette(self.palette, cx));
            self.panes.insert(key.clone(), SessionPane { view: pane, _events: events });
        }
        // Only the Source-validated, take-confirmed canonical target selects cwd.
        // Old cwd entities and their reading/draft state remain in the maps.
        let changed_cwd = self.cwd.as_deref() != Some(actual.cwd.as_str());
        if changed_cwd {
            self.visibility = self.visibility.checked_add(1).unwrap();
            self.cwd = Some(actual.cwd.clone()); self.sessions = None; self.worktree_rows.clear();
        }
        self.selected = Some(key.clone());
        // ACK is emitted only after actual composer + RootChoice publication.
        let new_draft = flight.new_draft;
        let mut ack_admitted = false;
        if let Some(ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) {
            self.tickets.set(ticket);
            let args = json!({"effectId":flight.effect_id,"target":flight.fresh,"viewEpoch":epoch,"draftRevision":flight.draft.revision,"appliedReceipt":applied});
            let params = json!({"domain":"sessions","operation":"effect.ack","target":flight.fresh,"intentRevision":ticket,"args":args});
            if self.owner.borrow_mut().request(ReadMethod::BusinessRequest, params, ticket).is_ok() {
                self.effect_pending.insert(ticket, SessionEffectFlight { key: key.clone(), ack: true, ..flight });
                ack_admitted = true;
            }
        }
        if !ack_admitted {
            if let Some(slot) = self.conversations.get(&key) { slot.view.update(cx, |v, cx| v.set_active(false, epoch, selection, cx)); }
        }
        self.sync_panes(cx);
        self.deferred_open = if new_draft { None } else { Some((key, selection)) };
        self.start_deferred(cx);
        if changed_cwd {
            self.read(ReadMethod::Sessions, json!({"cwd":actual.cwd}));
            self.read(ReadMethod::ProjectWorktrees, json!({"cwd":actual.cwd,"selectionRevision":selection}));
        }
        self.notice = if ack_admitted { "已接管实际新会话与原文/图片；发送仍由明确操作触发。" }
            else { "已应用原文/图片；ACK 未提交，私有源继续保留。" }; cx.notify();
    }
    pub(super) fn ensure_conversation(&mut self, key: String, fresh: bool, cx: &mut Context<Self>) {
        if !self.interactive || self.conversations.contains_key(&key) || self.creating.contains(&key)
            || self.conversations.len() + self.creating.len() >= ROW_WINDOW { return; }
        let target = self.panes.get(&key).and_then(|pane| pane.view.read(cx).target().cloned());
        let Some(cwd) = self.cwd.clone() else { return; };
        if !fresh && target.is_none() { return; }
        self.creating.insert(key.clone());
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.creating.remove(&key);
                    if this.conversations.contains_key(&key) || this.state != OwnerState::Ready { return; }
                    let epoch = this.epoch.unwrap_or(0); let selection = this.selection;
                    let tickets = this.tickets.clone();
                    let view = cx.new(|cx| match target {
                        Some(target) => ConversationPane::new(target, epoch, selection, tickets, window, cx),
                        None => ConversationPane::new_session(cwd, epoch, selection, tickets, window, cx),
                    });
                    let request_key = key.clone();
                    let requests = cx.subscribe(&view, move |this, source, request: &ConversationRequest, cx| {
                        if this.conversations.get(&request_key).is_some_and(|s| s.view == source) { this.admit_conversation(&request_key, request, cx); }
                    });
                    let update_key = key.clone();
                    let updates = cx.subscribe(&view, move |this, source, update: &ConversationUpdate, cx| {
                        // Allocation facts belong to the cached source entity, including while hidden.
                        if !this.conversations.get(&update_key).is_some_and(|slot| slot.view == source) { return; }
                        match update {
                            ConversationUpdate::Snapshot(info) => {
                                if !this.active || this.selected.as_ref() != Some(&update_key) { return; }
                                if let Some(pane) = this.panes.get(&update_key) {
                                    pane.view.update(cx, |view, cx| view.domain_at(this.epoch.unwrap_or(0), this.selection,
                                        "pion:agent-state", info, cx));
                                }
                                this.project_live_tools(&update_key, this.epoch.unwrap_or(0), this.selection, "pion:agent-state", info, cx);
                            },
                            ConversationUpdate::AllocatedTarget(target) => this.adopt_conversation(&update_key, target.clone(), cx),
                        }
                    });
                    view.update(cx, |view, cx| {
                        if let Some(id) = key.strip_prefix("draft:") { view.set_local_draft_id(id); }
                        view.set_palette(this.palette, cx);
                    });
                    this.conversations.insert(key, ConversationSlot { view, _requests: requests, _updates: updates });
                    this.sync_panes(cx); cx.notify();
                });
            });
        }).detach();
    }
    fn admit_conversation(&mut self, key: &str, request: &ConversationRequest, cx: &mut Context<Self>) {
        let draft_write = matches!(request.method, ReadMethod::DraftsSave | ReadMethod::DraftsClear)
            && self.conversations.get(key).is_some_and(|slot| slot.view.read(cx).owns_draft_request(request));
        let owns = self.interactive && self.ready && self.state == OwnerState::Ready
            && (draft_write || (self.active && self.selected.as_deref() == Some(key)))
            && !self.effect_pending.values().any(|f| !f.ack && f.key == key);
        let mut params = request.params.clone();
        if request.method == ReadMethod::ConversationSend { self.retire_clipboard(); }
        if owns && request.explicit_copy() && self.clipboard_selection_current(key, cx)
            && self.conversations.get(key).is_some_and(|s| s.view.read(cx).owns_copy_request(request.ticket, self.epoch.unwrap_or(0), self.selection)) {
            // Allocate once, solely on the real explicit copy gesture. Every
            // conversation in this connected Root uses the same document ID.
            let epoch = self.owner.borrow().connection_epoch();
            if self.clipboard.is_none() {
                if let Some(document) = crate::draft_persistence::new_local_id() {
                    if let Ok(state) = crate::native_clipboard::NativeClipboard::new(epoch, document.clone()) {
                        self.clipboard = Some((epoch, document, state));
                    }
                }
            }
            if let Some((bound, document, clipboard)) = self.clipboard.as_mut().filter(|(bound, _, _)| *bound == epoch) {
                let context = crate::native_clipboard::ClipboardRequestContext { owner_epoch: *bound, document_id: document.clone(), request_id: request.ticket };
                if let Some(ack_ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) {
                    if clipboard.capture_request(context.clone()) {
                        // Reserve the independent ACK ticket before dispatch;
                        // subsequent UI requests may use newer tickets safely.
                        self.tickets.set(ack_ticket);
                        params["clipboard"] = json!({"ownerEpoch":bound,"documentId":document,"requestId":request.ticket});
                        self.clipboard_requests.insert(request.ticket, ClipboardFlight { key: key.into(), selection: self.selection, ack_ticket, context });
                    }
                }
            }
        }
        if owns && self.owner.borrow_mut().request(request.method, params, request.ticket).is_ok() {
            self.conversation_pending.insert(request.ticket, HistoryFlight { key: key.into(), epoch: self.epoch.unwrap_or(0), method: request.method });
            self.remember_command_intent(request.ticket, request.method, &request.params, cx);
        } else {
            if self.clipboard_requests.contains_key(&request.ticket) { self.retire_clipboard(); }
            self.conversation_rejected(key, request.ticket, cx);
        }
    }
    pub(super) fn retire_clipboard(&mut self) {
        if let Some((_, _, state)) = &mut self.clipboard { state.retire_intent(); }
    }
    pub(super) fn clipboard_owner_closed(&mut self, epoch: u64) {
        if self.clipboard.as_ref().is_some_and(|(bound, _, _)| *bound == epoch) { self.clipboard = None; }
        self.clipboard_requests.retain(|_, f| f.context.owner_epoch != epoch);
        self.clipboard_acks.retain(|_, f| f.epoch != epoch);
    }
    fn clipboard_selection_current(&self, key: &str, _cx: &gpui::App) -> bool {
        self.interactive && self.active && self.ready && self.state == OwnerState::Ready && !self.business_open
            && !self.auth_open && self.child_surface.is_none() && !self.draft_close_requested && !self.close_frozen
            && self.selected.as_deref() == Some(key) && self.epoch == Some(self.owner.borrow().connection_epoch())
            && self.owner.borrow().state() == OwnerState::Ready
    }
    pub(super) fn clipboard_event(&mut self, epoch: u64, value: &Value, cx: &mut Context<Self>) {
        let Ok((context, _)) = crate::native_clipboard::validate(value) else { return; };
        if epoch != context.owner_epoch || self.owner.borrow().connection_epoch() != epoch { return; }
        let Some(flight) = self.clipboard_requests.get(&context.request_id).filter(|f| f.context == context) else { return; };
        let ticket = flight.ack_ticket;
        let current = self.clipboard_selection_current(&flight.key, cx) && self.selection == flight.selection
            && self.conversation_pending.get(&context.request_id).is_some_and(|p| p.epoch == epoch
                && p.key == flight.key && p.method == ReadMethod::ConversationSend)
            && self.conversations.get(&flight.key).is_some_and(|s| s.view.read(cx).owns_copy_request(context.request_id, epoch, flight.selection));
        let Some((_, _, clipboard)) = self.clipboard.as_mut().filter(|(bound, _, _)| *bound == epoch) else { return; };
        let Ok(receipt) = clipboard.apply(value, current.then_some(&context), cx) else { return; };
        // Separate lane: neither the send pending nor the pane's send ticket is
        // removed by this response. Failed ACK remains unknown; never replay OS.
        self.clipboard_acks.insert(ticket, ClipboardAckFlight { epoch, receipt: receipt.clone() });
        let _ = self.owner.borrow_mut().request(ReadMethod::ClipboardAck, receipt, ticket);
    }
    pub(super) fn conversation_response(&self, key: &str, response: Response, cx: &mut Context<Self>) {
        let Some(view) = self.conversations.get(key).map(|p| p.view.clone()) else { return; };
        let handle = self.window;
        cx.spawn(async move |_, cx| {
            let _ = handle.update(cx, |_, window, cx| view.update(cx, |view, cx| view.receive(&response, window, cx)));
        }).detach();
    }
    pub(super) fn conversation_rejected(&self, key: &str, ticket: u64, cx: &mut Context<Self>) {
        let Some(view) = self.conversations.get(key).map(|p| p.view.clone()) else { return; };
        let handle = self.window;
        cx.spawn(async move |_, cx| {
            let _ = handle.update(cx, |_, window, cx| view.update(cx, |view, cx| view.rejected(ticket, window, cx)));
        }).detach();
    }
    pub(super) fn conversation_domain(&mut self, epoch: u64, channel: String, value: Value, cx: &mut Context<Self>) {
        if self.epoch != Some(epoch) { return; }
        if self.active {
            if let Some(pane) = self.selected.as_ref().and_then(|key| self.panes.get(key)) {
                pane.view.update(cx, |view, cx| view.domain_at(epoch, self.selection, &channel, &value, cx));
            }
        }
        if let Some(key) = self.selected.clone() { self.project_live_tools(&key, epoch, self.selection, &channel, &value, cx); }
        // Pending cards survive hidden sessions. Their exact-scope model filters pushes.
        let views: Vec<_> = self.conversations.values().map(|pane| pane.view.clone()).collect();
        let handle = self.window;
        cx.spawn(async move |_, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                for view in views { view.update(cx, |view, cx| view.domain(&channel, &value, window, cx)); }
            });
        }).detach();
    }
    pub(super) fn admit_reading(&mut self, key: &str, ticket: u64, method: ReadMethod, params: Value, cx: &mut Context<Self>) {
        let matches = self.panes.get(key).and_then(|pane| pane.view.read(cx).target()).is_some_and(|target|
            params["target"]["cwd"].as_str() == Some(target.cwd.as_str())
                && params["target"]["sessionPath"].as_str() == Some(target.session_path.as_str()));
        // A hidden pane may flush only its already captured exact target; the store writes UI metadata only.
        let owns = self.interactive && self.ready && self.state == OwnerState::Ready && matches
            && matches!(method, ReadMethod::ReadingGet | ReadMethod::ReadingSet);
        if owns && self.owner.borrow_mut().request(method, params, ticket).is_ok() {
            self.history_pending.insert(ticket, HistoryFlight { key: key.into(), epoch: self.epoch.unwrap_or(0), method });
        } else if let Some(pane) = self.panes.get(key) { pane.view.update(cx, |view, cx| view.admission_failed(ticket, cx)); }
    }
    pub(super) fn new_conversation(&mut self, cx: &mut Context<Self>) {
        if !self.interactive || !self.active || !self.ready || self.cwd.is_none() || self.conversations.len() + self.creating.len() >= ROW_WINDOW { return; }
        let Some(id) = pion_native_dev::draft_persistence::new_local_id() else {
            self.notice = "系统草稿 UUID 分配失败；原输入保留。"; cx.notify(); return;
        };
        self.advance_selection();
        let key = format!("draft:{id}");
        self.drafts.insert(key.clone(), LocalDraftRow { cwd: self.cwd.clone().unwrap(), target: None });
        self.selected = Some(key.clone()); self.deferred_open = None;
        self.retire_dispatch_selection(); self.sync_panes(cx); self.ensure_conversation(key, true, cx); cx.notify();
    }
    fn adopt_conversation(&mut self, key: &str, target: HistoryTarget, cx: &mut Context<Self>) {
        // Allocation is a fact from this cached entity, never a navigation intent.
        let actual = crate::conversation_state::ConversationTarget::from(target.clone());
        if !self.conversations.get(key).is_some_and(|slot| slot.view.read(cx).target() == &actual)
            || !self.drafts.get(key).is_some_and(|row| row.cwd == target.cwd) { return; }
        let navigating = self.active && self.selected.as_deref() == Some(key)
            && self.cwd.as_deref() == Some(target.cwd.as_str());
        if !bind_local_allocation(&mut self.drafts, &mut self.aliases, key, &target) { return; }
        if self.panes.contains_key(key) {
            // Repeated facts for an adopted pane leave scope/revision untouched.
            return;
        }
        // A hidden fact is discoverable without changing B's selected target/revision.
        if navigating { self.advance_selection(); }
        let tickets = self.tickets.clone(); let epoch = self.epoch.unwrap_or(0); let selection = self.selection;
        let view = cx.new(|cx| HistoryPane::new(target.clone(), epoch, selection, tickets, cx));
        let event_key = key.to_owned();
        let events = cx.subscribe(&view, move |this, _, event: &HistoryPaneEvent, cx| match event {
            HistoryPaneEvent::Read(request) => this.admit_history(&event_key, request.clone(), cx),
            HistoryPaneEvent::Reading { ticket, method, params } => this.admit_reading(&event_key, *ticket, *method, params.clone(), cx),
            HistoryPaneEvent::Resource(intent) => this.resource_intent(&event_key, intent, cx),
        });
        view.update(cx, |view, cx| view.set_palette(self.palette, cx));
        self.panes.insert(key.into(), SessionPane { view, _events: events });
        self.sync_panes(cx);
        if navigating { self.deferred_open = Some((key.into(), self.selection)); self.start_deferred(cx); }
        cx.notify();
    }
    pub(super) fn retire_dispatch_selection(&mut self) {
        if !self.interactive || !self.ready { return; }
        if let Some(cwd) = self.cwd.clone() {
            self.read(ReadMethod::ConversationSelect, json!({"target":{"cwd":cwd,"sessionPath":null,"sessionId":null,"selectionRevision":self.selection}}));
        }
    }
    pub(super) fn choose_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        if !self.interactive || !self.active || !valid_cwd(&cwd) || self.cwd.as_ref() == Some(&cwd) { return; }
        let Some(visibility) = self.visibility.checked_add(1) else { return; };
        self.visibility = visibility; self.advance_selection(); self.cwd = Some(cwd.clone());
        self.selected = None; self.sessions = None; self.deferred_open = None; self.worktree_rows.clear();
        self.retire_dispatch_selection(); self.sync_panes(cx);
        self.read(ReadMethod::Sessions, json!({"cwd":cwd}));
        self.read(ReadMethod::ProjectWorktrees, json!({"cwd":cwd,"selectionRevision":self.selection})); cx.notify();
    }
    pub(super) fn workspace_response(&mut self, method: ReadMethod, value: &Value, cx: &mut Context<Self>) {
        // The pending ReadIntent already fences visibility/cwd changes, including A→B→A.
        // Session selection within that workspace leaves directory queries valid.
        let (field, dest) = if method == ReadMethod::ProjectList { ("projects", &mut self.project_rows) }
            else { if value["cwd"].as_str() != self.cwd.as_deref() { return; } ("worktrees", &mut self.worktree_rows) };
        let Some(items) = value[field].as_array() else { return; };
        let mut rows = Vec::new(); let mut seen = BTreeSet::new();
        for item in items {
            let Some(cwd) = item["cwd"].as_str().filter(|cwd| valid_cwd(cwd)) else { return; };
            if !seen.insert(cwd.to_owned()) { return; }
            let name = item["name"].as_str().or_else(|| item["gitBranch"].as_str()).unwrap_or(cwd);
            rows.push((cwd.to_owned(), display_field(name)));
        }
        *dest = rows;
        self.worktree_rows.retain(|(cwd, _)| !self.project_rows.iter().any(|(project, _)| project == cwd));
        cx.notify();
    }
}

#[cfg(test)]
mod effect_tests {
    use super::*;
    #[test]
    fn typed_draft_has_no_history_identity_and_migration_uses_exact_canonical_target() {
        let draft = json!({"cwd":"/source","sessionPath":null,"sessionId":null,"selectionRevision":5});
        assert!(effect_target(&draft, true).unwrap().history_target().is_none());
        assert!(effect_target(&draft, false).is_none());
        let moved = json!({"cwd":"/registered","sessionPath":"/actual.jsonl","sessionId":"actual","selectionRevision":5});
        assert_eq!(effect_target(&moved, false).unwrap().history_target().unwrap().cwd, "/registered");
        assert!(effect_target(&moved, true).is_none());
        let mut noncanonical = moved.clone(); noncanonical["cwd"] = json!("/registered/../other");
        assert!(effect_target(&noncanonical, false).is_none());
        let mut half = draft; half["sessionId"] = json!("invented");
        assert!(effect_target(&half, true).is_none());
    }
}
