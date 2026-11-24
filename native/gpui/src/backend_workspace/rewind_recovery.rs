//! Explicit, same-session receipt lookup and one-shot draft-only recovery.
use super::{MainView, OwnerEvent, Selection, Workspace, rewind_payload};
use crate::backend_workspace::empty_draft;
use crate::{backend_drafts::{RewindStatus, RewindStatusGuard}, p4_sessions::{RewindAction, RewindClick, RewindDisplay}};
use gpui::{App, Entity, EntityId, Window};
use pion_native_dev::{business_wire::{BusinessRequest, BusinessScope}, conversation_state::{ConversationTarget, DraftReceipt},
    draft_persistence::{DraftKey, uuid_v4}};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type SessionKey = (String, String, String);
fn session_key(target: &ConversationTarget) -> Option<SessionKey> {
    Some((target.cwd.clone(), target.session_path.clone()?, target.session_id.clone()?))
}

#[derive(Default)]
pub(super) struct Recovery {
    expected: BTreeMap<SessionKey, String>,
    flight: Option<Flight>,
    offer: Option<Offer>,
    display: Option<DisplayOwner>,
}

#[derive(Clone, PartialEq, Eq)]
struct DisplayOwner { scope: BusinessScope, navigation: u64 }
struct Offer { token: u64, owner: DisplayOwner, guard: RewindStatusGuard }
struct Flight {
    request: BusinessRequest,
    owner: DisplayOwner,
    original: Selection,
    guard: Option<RewindStatusGuard>,
    recover: bool,
    retired: bool,
}

impl Recovery {
    pub(super) fn busy(&self) -> bool { self.flight.is_some() }
    pub(super) fn holds_selection(&self) -> bool { self.flight.as_ref().is_some_and(|f| f.recover) }
    pub(super) fn preserves_draft(&self) -> bool {
        self.offer.is_some() || self.flight.as_ref().is_some_and(|f| f.recover || (!f.retired && f.guard.is_some()))
    }
    pub(super) fn retire(&mut self) {
        self.offer = None;
        self.display = None;
        if let Some(f) = &mut self.flight { f.retired = true; }
    }
    pub(super) fn remember_unknown(&mut self, target: &ConversationTarget, ticket: &str) {
        if let Some(key) = session_key(target) { self.expected.insert(key, ticket.to_owned()); }
    }
    pub(super) fn unresolved(&self, target: &ConversationTarget) -> bool {
        session_key(target).is_some_and(|key| self.expected.contains_key(&key))
    }
}

fn status_notice(payload: Option<&Value>, target: &ConversationTarget) -> &'static str {
    let Some(p) = payload else { return "撤销状态待核验；请保留原稿并重新查看。"; };
    match p["phase"].as_str() {
        Some("none") if p.as_object().is_some_and(|o| o.len() == 1) => "当前会话暂无撤销回执。",
        Some("prepared") if p.as_object().is_some_and(|o| o.len() == 2) => "撤销准备已记录，尚无提交回执。",
        Some("cancelled" | "pre-mutation-rejected") if p.as_object().is_some_and(|o| o.len() == 2) => "该次撤销在历史变更前结束。",
        Some("accepted") if published_status(p, target) => "回执确认该次历史撤销已提交。",
        Some("recovered") if published_status(p, target) => "回执确认草稿已取回；此回执仅确认草稿，历史撤销结果仍未知。",
        Some("unknown") if unknown_status(p) && p["recoveryAvailable"] == true => "历史撤销结果待核验。取回需要原会话已核验的空草稿；请返回对话检查输入框、附件和引用。",
        _ => "撤销结果待核验；保留原稿，请勿重复撤销。",
    }
}

fn valid_leaf(leaf: &Value) -> bool {
    leaf.as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 200)
}

fn unknown_status(p: &Value) -> bool {
    p["phase"] == "unknown" && p.as_object().is_some_and(|o| {
        let available = o.contains_key("recoveryAvailable");
        let leaf = o.contains_key("leafId");
        (!available || p["recoveryAvailable"] == true) && (!leaf || valid_leaf(&p["leafId"]))
            && o.len() == 2 + available as usize + leaf as usize
    })
}

fn published_status(p: &Value, target: &ConversationTarget) -> bool {
    (if p["phase"] == "accepted" { valid_leaf(&p["leafId"]) && p.as_object().is_some_and(|o| o.len() == 4) }
        else { p.get("leafId").is_none() && p.as_object().is_some_and(|o| o.len() == 3) })
        && p["draft"].as_object().is_some_and(|o| o.len() == 3) && p["draft"]["present"] == true
        && p["draft"]["revision"].as_u64().is_some_and(|r| (1..=9_007_199_254_740_991).contains(&r))
        && DraftKey::parse(&p["draft"]["key"]).is_some_and(|key| key.cwd == target.cwd
            && key.session_path == target.session_path && key.session_id == target.session_id && key.local_draft_id.is_none())
}

impl Workspace {
    fn recovery_display_owner(&self, exposed: bool, window: &Window, cx: &App) -> Option<DisplayOwner> {
        if !exposed || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
            || !self.chat.draft_selection_ready() { return None; }
        let view = self.workbench()?.read(cx);
        let scope = self.workbench_scope(true);
        if !scope.active || !view.rewind_page() || view.scope() != &scope { return None; }
        session_key(scope.target.as_ref()?)?;
        Some(DisplayOwner { scope, navigation: view.navigation_revision() })
    }

    fn project_recovery(&mut self, owner: Option<DisplayOwner>, display: Option<RewindDisplay>, cx: &mut App) {
        self.workbench.recovery.display = owner;
        if let Some(view) = self.workbench() { view.update(cx, |view, cx| view.set_rewind_display(display, cx)); }
    }

    pub(in crate::backend_workspace) fn retire_recovery_display(&mut self, cx: &mut App) {
        self.workbench.recovery.retire();
        self.project_recovery(None, None, cx);
    }

    pub(super) fn recovery_tick(&mut self, exposed: bool, window: &Window, cx: &mut App) {
        if let Some(display) = &self.workbench.recovery.display
            && self.recovery_display_owner(exposed, window, cx).as_ref() != Some(display) {
            self.retire_recovery_display(cx);
        }
    }

    pub(in crate::backend_workspace) fn rewind_editor_deferred(&self, cx: &App) -> bool {
        self.references.pending() || self.media_active(cx) || self.reference_preparing()
    }

    fn recovery_editor(&self, original: &Selection, content: &Entity<MainView>, window: &mut Window, cx: &mut App)
        -> Option<(EntityId, DraftReceipt)>
    {
        if self.rewind_editor_deferred(cx) { return None; }
        let entity = content.read(cx).backend_draft_entity(&original.route, cx)?;
        let editor = content.update(cx, |view, cx| view.completed_backend_draft_receipt(&original.route, window, cx))?;
        empty_draft(&editor).then_some((entity, editor))
    }

    /// A cold persisted session need not have a live SDK runtime.
    fn recovery_mutation_ready(&self, original: &Selection, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        self.chat.workbench_source(original, original.revision) && !self.chat.busy() && self.pending_jump.is_none()
            && !self.drafts.transaction_pending() && !self.commands.pending() && !self.models.pending()
            && !self.slash_modes.busy() && !self.panel.read(cx).resolution_pending()
            && !content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
    }

    pub(crate) fn rewind_action(&mut self, event: &RewindAction, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.recovery_tick(exposed, window, cx);
        let Some(owner) = self.recovery_display_owner(exposed, window, cx).filter(|o| o.scope == event.scope) else { return; };
        let Some(original) = self.chat.selection().cloned() else { return; };
        if let RewindClick::Cancel(token) = event.action {
            if self.workbench.recovery.offer.as_ref().is_some_and(|o| o.token == token && o.owner == owner) {
                self.workbench.recovery.offer = None;
                self.project_recovery(Some(owner), None, cx);
            }
            return;
        }
        let lane_busy = self.rewind_pending() || self.workbench_destination_pending() || !self.workbench.flights.is_empty();
        let (request, guard, recover) = match event.action {
            RewindClick::Status => {
                if lane_busy { return; }
                self.workbench.recovery.offer = None;
                self.workbench.row = None;
                let guard = if self.recovery_mutation_ready(&original, content, window, cx)
                    && let Some((entity, editor)) = self.recovery_editor(&original, content, window, cx)
                    && self.drafts.set_selection(Some(&original)).is_ok() {
                    self.drafts.rewind_status_guard(&original, Some(entity), Some(&editor))
                } else { None };
                let Some(request) = self.rewind_request(&original, "revert.status", json!({})) else { return; };
                (request, guard, false)
            }
            RewindClick::Confirm(token) => {
                if !self.workbench.recovery.offer.as_ref().is_some_and(|o| o.token == token && o.owner == owner) { return; }
                let offer = self.workbench.recovery.offer.take().unwrap();
                let editor = self.recovery_editor(&original, content, window, cx);
                let args = editor.as_ref().and_then(|(entity, editor)| {
                    let current = self.drafts.rewind_status_guard(&original, Some(*entity), Some(editor))?;
                    if current != offer.guard { return None; }
                    self.drafts.rewind_recovery_args(&offer.guard, Some(*entity), Some(editor))
                });
                let Some((args, (entity, editor))) = args.zip(editor).filter(|_| !lane_busy && self.recovery_mutation_ready(&original, content, window, cx)) else {
                    self.project_recovery(Some(owner), Some(RewindDisplay::Notice("原会话或草稿已变化；请重新查看撤销状态。")), cx);
                    return;
                };
                let Some(request) = self.rewind_request(&original, "revert.recover", args) else { return; };
                if !content.update(cx, |view, cx| view.freeze_rewind_editor(&original.route, entity, &editor, window, cx)) {
                    self.project_recovery(Some(owner), Some(RewindDisplay::Notice("原输入框已变化；草稿取回未提交。")), cx);
                    return;
                }
                (request, Some(offer.guard), true)
            }
            RewindClick::Cancel(_) => return,
        };
        if self.owner.borrow_mut().request(request.method, request.params.clone(), request.ticket).is_err() {
            self.project_recovery(Some(owner), Some(RewindDisplay::Notice("请求未提交；原稿保留。")), cx);
            return;
        }
        self.workbench.recovery.flight = Some(Flight { request, owner: owner.clone(), original, guard, recover, retired: false });
        self.sync_selection_hold();
        self.project_recovery(Some(owner), Some(RewindDisplay::Pending(if recover { "正在取回原会话草稿…" } else { "正在查看撤销回执…" })), cx);
    }

    pub(super) fn recovery_owner_event(&mut self, event: &OwnerEvent, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.recovery_tick(exposed, window, cx);
        let Some(f) = &self.workbench.recovery.flight else { return; };
        let payload = match event {
            OwnerEvent::Response(r) if r.ticket == f.request.ticket && r.method == f.request.method && r.connection_epoch == f.owner.scope.epoch => rewind_payload(&f.request, r),
            OwnerEvent::Rejected { ticket } if *ticket == f.request.ticket => None,
            OwnerEvent::Closed { epoch } if *epoch == f.owner.scope.epoch => None,
            _ => return,
        };
        let f = self.workbench.recovery.flight.take().unwrap();
        let current = !f.retired && self.recovery_display_owner(exposed, window, cx).as_ref() == Some(&f.owner);
        let key = session_key(&f.original.target).expect("persisted rewind source");
        let expected = self.workbench.recovery.expected.get(&key);
        let payload = payload.filter(|p| {
            if p["phase"] == "none" { return expected.is_none(); }
            p["ticket"].as_str().is_some_and(|ticket| uuid_v4(ticket) && expected.is_none_or(|old| old.as_str() == ticket))
        });
        if f.recover {
            // The original draft capability remains held until transport settles,
            // even if the overlay or the entire window was hidden meanwhile.
            let editor = self.recovery_editor(&f.original, content, window, cx);
            let result = self.drafts.finish_rewind_recovery(&f.guard.expect("admitted recovery has a draft guard"), payload,
                editor.as_ref().map(|e| e.0), editor.as_ref().map(|e| &e.1));
            let staged = result == RewindStatus::Staged;
            if staged { self.workbench.recovery.expected.remove(&key); }
            self.sync_selection_hold();
            self.dirty = true;
            if current {
                self.project_recovery(Some(f.owner), Some(RewindDisplay::Notice(if staged {
                    "草稿已取回。返回对话可查看输入；历史撤销结果仍未知。"
                } else { "草稿取回结果待核验；原稿保留，请重新查看状态。" })), cx);
            }
            return;
        }
        if !current { return; }
        if let Some(p) = payload.filter(|p| unknown_status(p))
            && let Some(ticket) = p["ticket"].as_str() {
            self.workbench.recovery.remember_unknown(&f.original.target, ticket);
        }
        if let Some(guard) = &f.guard
            && self.recovery_mutation_ready(&f.original, content, window, cx)
            && let Some((entity, editor)) = self.recovery_editor(&f.original, content, window, cx) {
            let result = self.drafts.finish_rewind_status(guard, payload, Some(entity), Some(&editor));
            if result == RewindStatus::Available
                && let Some(guard) = self.drafts.rewind_status_guard(&f.original, Some(entity), Some(&editor))
                && self.drafts.rewind_recovery_args(&guard, Some(entity), Some(&editor)).is_some()
                && content.update(cx, |view, cx| view.freeze_rewind_editor(&f.original.route, entity, &editor, window, cx)) {
                let token = f.request.ticket;
                self.workbench.recovery.offer = Some(Offer { token, owner: f.owner.clone(), guard });
                self.project_recovery(Some(f.owner), Some(RewindDisplay::Confirm(token)), cx);
                self.dirty = true;
                return;
            }
            if result == RewindStatus::Staged { self.workbench.recovery.expected.remove(&key); }
            self.dirty = true;
        }
        self.project_recovery(Some(f.owner), Some(RewindDisplay::Notice(status_notice(payload, &f.original.target))), cx);
    }
}
