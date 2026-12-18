//! One explicit operation on the selected saved session. Archive has its own browser.
use super::*;
use crate::{controls::RowBand, glass_window::{project_picker::popup_button, session_dialog::{destinations, folder_choices, name_field}}};
use gpui::Div;
use RowOrganizerAction::*;

pub(crate) struct ActionFinished(pub BusinessScope);
impl EventEmitter<ActionFinished> for RustSessionsPanel {}

impl RowOrganizerAction {
    fn operation(self) -> Option<&'static str> {
        match self {
            Copy => Some("copy"), Fork => Some("fork"), Rename => Some("rename"), Delete => Some("delete"),
            Move | Rewind => None,
        }
    }
}

impl RustSessionsPanel {
    pub(crate) fn showing_rewind(&self) -> bool { self.action == Some(Rewind) }

    pub(crate) fn open_action(&mut self, action: RowOrganizerAction, input: Option<Entity<InputState>>,
        folder: Option<FolderTarget>, cx: &mut Context<Self>) {
        self.show_archived = false;
        self.action = Some(action);
        self.input = input;
        self.confirmation = None;
        self.move_target = folder;
        self.selected_entry = None;
        self.fork_points = None;
        self.notice = None;
        self.writable = false;
        if action == Rewind {
            cx.emit(RewindAction { scope: self.state.scope().clone(), action: RewindClick::Status });
        } else { self.refresh(cx); }
        cx.notify();
    }

    fn action_source(&self) -> Option<&Session> {
        let scope = self.state.scope();
        let snapshot = self.current()?;
        let row = snapshot.source(scope.target.as_ref()?)?;
        (scope.active && !row.archived && self.action?.operation().is_none_or(|op| snapshot.mutations.contains(op)))
            .then_some(row)
    }

    pub(super) fn prepare_action(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.action_source() else {
            self.writable = false;
            self.notice = Some("会话已变化或该操作暂不可用，请刷新后重试。".into());
            return;
        };
        if let Some(target) = &self.move_target && let Some(snapshot) = self.current() {
            // Resolve the drop against the newly selected worktree, including
            // its full path and any folder changes while selection was pending.
            self.move_target = destinations(&snapshot.organizer.layout.folders, None, row.folder.as_deref())
                .into_iter().find(|folder| folder.id == target.id);
        } else if self.action == Some(Fork) && let Some(request) = self.state.request("forkPoints", json!({})) {
            self.submit(request, cx);
        }
    }

    fn confirm_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.busy() || !self.writable { return; }
        let Some(row) = self.action_source() else { return; };
        let scope = self.state.scope();
        let Some(source) = scope.target.as_ref() else { return; };
        if self.action == Some(Move) {
            let Some(target) = &self.move_target else { return; };
            self.patch(json!({"type":"setSession","cwd":source.cwd,
                "path":row.path,"folderId":target.id}), false, cx);
            return;
        }
        let Some(operation) = self.action.and_then(RowOrganizerAction::operation) else { return; };
        let mut args = json!({"selectionEpoch":scope.epoch,"selectionIntent":scope.selection,"confirmed":true});
        if self.action == Some(Fork) {
            let (Some(id), Some(points)) = (&self.selected_entry, &self.fork_points) else { return; };
            if !points.points.iter().any(|(entry, _)| entry == id) { return; }
            args["entryId"] = json!(id);
            args["expectedLeafId"] = json!(points.leaf);
        }
        if self.action == Some(Rename) {
            let Some(input) = &self.input else { return; };
            if input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some()) { return; }
            let name = input.read(cx).value();
            if name.trim().is_empty() { return; }
            args["name"] = json!(name.trim());
        }
        if let Some(request) = self.state.request(operation, args) {
            self.notice = None;
            self.submit(request, cx);
        }
    }

    fn open_created(&mut self, scope: &BusinessScope, cx: &mut Context<Self>) {
        if self.state.busy() || self.open_pending || self.state.scope() != scope { return; }
        let Some(receipt) = &self.result else { return; };
        self.open_pending = true;
        cx.emit(receipt.clone());
        cx.notify();
    }

    pub(super) fn action_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let scope = self.state.scope().clone();
        let busy = self.state.busy();
        let mut body = div().w_full().flex().flex_col().gap_3()
            .when_some(self.notice.as_ref(), |d, text| d.child(div().text_color(rgb(palette.colors().warm)).child(text.clone())));
        let Some(action) = self.action.filter(|_| scope.active) else { return body; };
        if action == Rewind { return self.rewind_controls(body, window, cx); }
        if let Some(receipt) = &self.result {
            let label = if action == Copy { "已创建副本" } else { "已创建分叉" };
            let available = !busy && !self.open_pending && receipt.take_candidate(&scope).is_some();
            let open = popup_button("sessions-created-open", "打开新会话", available, palette, window, cx)
                .on_click(cx.listener(move |this, click, _, cx| {
                    if primary_activation(click) { this.open_created(&scope, cx); }
                }));
            return body.child(label)
                .when_some(receipt.payload["warning"].as_str(), |d, message| d.child(message.to_owned()))
                .child(open);
        }
        if let Some(input) = &self.input { body = body.child(name_field(input, palette)); }
        if !self.writable || action == Fork && self.fork_points.is_none() {
            if !busy && self.notice.is_some() {
                let retry = popup_button("session-reload", "刷新", true, palette, window, cx)
                    .on_click(cx.listener(|this, click, _, cx| { if primary_activation(click) { this.refresh(cx); } }));
                body = body.child(retry);
            }
            return body;
        }
        let Some(row) = self.action_source() else { return body; };
        let name = row.archive_title();
        let label = match action {
            Move => {
                let Some(target) = &self.move_target else {
                    let Some(snapshot) = self.current() else { return body; };
                    return body.child(folder_choices(&snapshot.organizer.layout.folders, None, row.folder.as_deref(),
                        palette, window, cx, |this, choice, cx| { this.move_target = Some(choice); cx.notify(); }));
                };
                body = body.child(format!("将「{name}」移到「{}」？", target.label));
                "确认移动"
            }
            Rename => "确认改名",
            Copy => {
                body = body.child(format!("复制「{name}」的当前分支？原会话保留。"));
                "确认复制"
            }
            Delete => {
                body = body.child(format!("永久删除「{name}」的会话历史？项目文件保留。"));
                "确认删除"
            }
            Fork => {
                let Some(ForkPoints { points, .. }) = &self.fork_points else { return body; };
                if points.is_empty() { return body.child("当前分支暂无可用的分叉点"); }
                let Some((_, preview)) = points.iter().find(|(id, _)| Some(id) == self.selected_entry.as_ref()) else {
                    return body.child(self.fork_list(points.len(), cx));
                };
                body = body.child(div().line_clamp(4).child(preview.clone()))
                    .child(popup_button("fork-again", "重新选择消息", !busy, palette, window, cx)
                        .on_click(cx.listener(|this, click, _, cx| {
                            if primary_activation(click) { this.selected_entry = None; cx.notify(); }
                        })));
                "确认分叉"
            }
            Rewind => unreachable!(),
        };
        body.child(popup_button("session-confirm", label, !busy, palette, window, cx)
            .on_click(cx.listener(move |this, click, window, cx| {
                if primary_activation(click) && this.action == Some(action) && this.state.scope() == &scope {
                    this.confirm_action(window, cx);
                }
            })))
    }

    fn fork_list(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        RowBand::new(count, 38., 8., move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                let Some(points) = &view.fork_points else { return Vec::new(); };
                visible.filter_map(|index| {
                    let (id, preview) = points.points.get(index)?;
                    let entry = id.clone();
                    let label = format!("{}  {}", index + 1, preview);
                    Some(popup_button(format!("fork-{id}"), label, true, view.palette, window, cx)
                        .w_full().justify_start().overflow_hidden()
                        .on_click(cx.listener(move |this, click, _, cx| {
                            if primary_activation(click) { this.selected_entry = Some(entry.clone()); cx.notify(); }
                        })).into_any_element())
                }).collect()
            }).unwrap_or_default()
        })
    }

    fn rewind_controls(&self, mut body: Div, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = self.state.scope().clone();
        let mut actions = panel_style::actions();
        let mut add = |label: &'static str, action| {
            let scope = scope.clone();
            popup_button(label, label, !self.state.busy(), self.palette, window, cx)
                .on_click(cx.listener(move |this, click, _, cx| {
                    if primary_activation(click) && this.state.scope() == &scope && this.showing_rewind() {
                        cx.emit(RewindAction { scope: scope.clone(), action });
                    }
                }))
        };
        match self.rewind {
            Some(RewindDisplay::Confirm(token)) => {
                body = body.child("撤销结果仍未知。仅将保留的文字和图片取回原会话的空草稿，历史记录保持原状。");
                actions = actions.child(add("确认取回草稿", RewindClick::Confirm(token)))
                    .child(add("取消", RewindClick::Cancel(token)));
            }
            Some(RewindDisplay::Pending) => return body,
            display => {
                if let Some(RewindDisplay::Notice(text)) = display { body = body.child(text); }
                actions = actions.child(add("查看撤销状态", RewindClick::Status));
            }
        }
        body.child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_popup_keeps_one_source_and_uses_real_fork_points_and_explicit_confirmation() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let tickets = Rc::new(Cell::new(0));
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
                pane.update(cx, |view, cx| {
                    let target = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) };
                    let scope = BusinessScope { epoch: 9, selection: 4, active: true, target: Some(target.clone()) };
                    let mut snapshot = super::super::tests::payload();
                    snapshot["sessions"][1]["sessionId"] = json!("b");
                    snapshot["mutations"] = json!(["copy","fork","rename","delete"]);
                    snapshot["unsupported"] = json!(["revert","migrate"]);
                    let reply = |value: Value| Response { connection_epoch: 9, ticket: tickets.get(), id: 1,
                        method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                        result: Ok(json!({"payload":value})) };
                    let open = |view: &mut RustSessionsPanel, action, input, cx: &mut Context<RustSessionsPanel>| {
                        view.set_scope(BusinessScope { active: false, ..scope.clone() }, cx);
                        view.set_scope(scope.clone(), cx);
                        let folder = (action == Move).then(|| FolderTarget { id: Some("f".into()), label: "Old".into() });
                        view.open_action(action, input, folder, cx);
                    };

                    // Changing the action while the first read is outstanding must
                    // wait for a new read, even on exactly the same session.
                    open(view, Delete, None, cx);
                    let stale = reply(snapshot.clone());
                    open(view, Move, None, cx);
                    view.receive(&stale, cx);
                    assert_eq!(view.pending.as_ref().unwrap().params["operation"], "snapshot");
                    assert!(!view.writable);
                    view.receive(&reply(snapshot.clone()), cx);
                    assert_eq!(view.move_target.as_ref().unwrap().label, "Folder");
                    view.confirm_action(window, cx);
                    assert_eq!(view.pending.as_ref().unwrap().params["args"], json!({"expectedRevision":4,
                        "change":{"type":"setSession","cwd":"/work","path":"/real-b.jsonl","folderId":"f"}}));
                    view.receive(&reply(snapshot.clone()), cx);

                    let input = cx.new(|cx| InputState::new(window, cx).default_value("新名称"));
                    open(view, Rename, Some(input.clone()), cx);
                    view.receive(&reply(snapshot.clone()), cx);
                    view.confirm_action(window, cx);
                    assert_eq!(view.pending.as_ref().unwrap().params["args"]["name"], "新名称");
                    view.receive(&Response { result: Err("offline".into()), ..reply(Value::Null) }, cx);
                    assert_eq!(view.notice.as_deref(), Some("offline"));
                    assert_eq!(input.read(cx).value().as_ref(), "新名称");
                    assert!(view.pending.is_none());
                    view.confirm_action(window, cx);
                    view.receive(&reply(json!({"operation":"rename","phase":"accepted","displayCurrent":true,
                        "selectionEpoch":9,"selectionIntent":4})), cx);

                    open(view, Fork, None, cx);
                    view.receive(&reply(snapshot.clone()), cx);
                    assert_eq!(view.pending.as_ref().unwrap().params["operation"], "forkPoints");
                    view.receive(&reply(json!({"leafId":"tip","points":[
                        {"entryId":"one","preview":"same"},{"entryId":"two","preview":"same"}]})), cx);
                    view.confirm_action(window, cx);
                    assert!(view.pending.is_none());
                    view.selected_entry = Some("two".into());
                    view.confirm_action(window, cx);
                    let request = &view.pending.as_ref().unwrap().params;
                    assert_eq!(request["operation"], "fork");
                    assert_eq!(request["target"], target.wire(4));
                    assert_eq!(request["args"], json!({"entryId":"two","expectedLeafId":"tip",
                        "confirmed":true,"selectionEpoch":9,"selectionIntent":4}));
                    view.receive(&reply(json!({"operation":"fork","phase":"accepted","displayCurrent":true,
                        "selectionEpoch":9,"selectionIntent":4,"effect":{"effectId":"e","adoptedTarget":{
                            "cwd":"/work","sessionPath":"/fork.jsonl","sessionId":"fork","selectionRevision":5}}})), cx);
                    let created = view.result.clone().unwrap();
                    assert!(created.take_candidate(&scope).is_some());
                    assert!(!view.open_pending && view.pending.is_none());
                    view.open_created(&BusinessScope { selection: 5, ..scope.clone() }, cx);
                    assert!(!view.open_pending);
                    view.open_created(&scope, cx);
                    assert!(view.owns_explicit_open(&created));
                    view.open_not_admitted(&created, cx);
                    assert!(!view.open_pending && view.result.is_some());
                    view.open_created(&scope, cx);
                    assert!(view.owns_explicit_open(&created));

                    for (action, operation) in [(Copy, "copy"), (Delete, "delete")] {
                        open(view, action, None, cx);
                        view.receive(&reply(snapshot.clone()), cx);
                        assert!(view.result.is_none() && view.pending.is_none() && !view.owns_explicit_open(&created));
                        view.confirm_action(window, cx);
                        let request = &view.pending.as_ref().unwrap().params;
                        assert_eq!(request["operation"], operation);
                        assert_eq!(request["args"], json!({"confirmed":true,"selectionEpoch":9,"selectionIntent":4}));
                        if action == Delete {
                            let failed = reply(json!({"operation":"delete","phase":"pre-mutation-rejected","displayCurrent":true,
                                "selectionEpoch":9,"selectionIntent":4}));
                            view.set_scope(BusinessScope { active: false, ..scope.clone() }, cx);
                            assert!(view.delete_notice(failed.ticket, Some(&failed)).is_some());
                            open(view, Delete, None, cx);
                            assert_eq!(view.pending.as_ref().unwrap().ticket, failed.ticket);
                            view.receive(&failed, cx);
                            assert_eq!(view.pending.as_ref().unwrap().params["operation"], "snapshot");
                            view.receive(&reply(snapshot.clone()), cx);
                            view.confirm_action(window, cx);
                            assert_eq!(view.pending.as_ref().unwrap().params["operation"], "delete");
                            assert!(view.delete_notice(failed.ticket, Some(&failed)).is_none());
                        }
                        view.rejected(tickets.get(), cx);
                    }
                    open(view, Rewind, None, cx);
                    assert!(view.showing_rewind() && view.pending.is_none());
                    view.set_rewind_display(Some(RewindDisplay::Confirm(17)), cx);
                    open(view, Rewind, None, cx);
                    assert!(view.rewind.is_none(), "reopening must retire the old recovery offer");
                });
                cx.new(|cx| gpui_base::Root::new(pane, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
