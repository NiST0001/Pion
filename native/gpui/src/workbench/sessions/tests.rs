use super::*;
const WORK: &str = if cfg!(windows) { r"C:\work" } else { "/work" };
const DESTINATION: &str = if cfg!(windows) { r"\\server\share\项目" } else { "/registered" };
const CREATED: &str = if cfg!(windows) { r"D:\sdk\real-b.jsonl" } else { "/real-b.jsonl" };

pub(super) fn payload() -> Value { json!({"cwd":"/work","organization":{"version":1,"revision":4,"folders":[{"cwd":"/work","id":"f","name":"Folder"}],"sessions":[{"cwd":"/work","path":"/real-a.jsonl","folderId":"f","archived":true}]},"sessions":[{"cwd":"/work","path":"/real-a.jsonl","title":"A"},{"cwd":"/work","path":"/real-b.jsonl","title":"B"}],"unsupported":["copy","fork","revert","rename","delete","migrate"]}) }
#[test]
fn action_source_follows_real_path_and_id() {
    let mut value = payload();
    value["sessions"][1]["sessionId"] = json!("b");
    let snapshot = Snapshot::parse(&value, "/work").unwrap();
    let mut target = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) };
    assert!(snapshot.source(&target).is_some());
    target.session_id = Some("replacement".into());
    assert!(snapshot.source(&target).is_none());
}

#[test]
fn settled_session_error_keeps_its_text_and_drains_only_the_original_ticket() {
    let mut state = BusinessPanelState::new("sessions", Rc::new(Cell::new(0)));
    state.set_scope(BusinessScope { target: Some(ConversationTarget {
        cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()),
    }), epoch: 9, selection: 4, active: true });
    let request = state.request("copy", json!({})).unwrap();
    assert!(state.request("snapshot", json!({})).is_none());
    let mut response = Response { connection_epoch: 8, ticket: request.ticket, id: 1, method: request.method,
        result: Err("original failure".into()) };
    assert!(state.receive(&response).is_none());
    assert!(state.busy());
    response.connection_epoch = 9;
    let mut reply = state.receive(&response).unwrap();
    assert_eq!(reply_error(&reply, &response), Some("original failure"));
    assert_eq!(MutationPhase::read(&reply), None);
    reply.current = false;
    assert_eq!(reply_error(&reply, &response), None);
    assert!(!state.busy());
    assert!(state.request("snapshot", json!({})).unwrap().ticket > request.ticket);
}

#[test]
fn source_receipts_keep_preflight_rejection_partial_and_unknown_distinct() {
    let mut reply = BusinessReply { operation: "copy".into(), current: true, error: false,
        payload: json!({"operation":"copy", "phase":"pre-mutation-rejected", "warning":"source missing"}) };
    assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Rejected));
    assert_eq!(MutationPhase::Rejected.notice(&reply.payload), Some("source missing"));
    reply.payload["phase"] = json!("unknown");
    assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Unknown));
    reply.payload["phase"] = json!("accepted");
    reply.payload["partial"] = json!(true);
    assert_eq!(MutationPhase::read(&reply), Some(MutationPhase::Partial));
    reply.payload["operation"] = json!("fork");
    assert_eq!(MutationPhase::read(&reply), None);
}

#[test]
fn takeover_candidate_requires_current_accepted_exact_scope_and_a_fresh_reserved_revision() {
    let mut scope = BusinessScope { target: Some(ConversationTarget {
        cwd: WORK.into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) }), epoch: 9, selection: 4, active: true };
    let mut event = SessionOperationReceipt { current: true, payload: json!({"phase":"accepted","operation":"copy","selectionEpoch":9,"selectionIntent":4,
        "effect":{"effectId":"effect-1","adoptedTarget":{"cwd":WORK,"sessionPath":CREATED,"sessionId":"b","selectionRevision":5}}}) };
    assert_eq!(event.take_candidate(&scope).unwrap().1["selectionRevision"], 5);
    // Root reserves 5 before take; B must use 6, including A->B->A.
    scope.selection = 6; assert!(event.take_candidate(&scope).is_none());
    scope.selection = 4; event.current = false; assert!(event.take_candidate(&scope).is_none());
    event.current = true; event.payload["phase"] = json!("unknown"); assert!(event.take_candidate(&scope).is_none());
    event.payload["phase"] = json!("accepted"); event.payload["effect"]["adoptedTarget"]["selectionRevision"] = json!(4);
    assert!(event.take_candidate(&scope).is_none());
}
#[test]
fn same_session_revert_cannot_use_destination_takeover() {
    let source = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) };
    let event = SessionOperationReceipt { current: true, payload: json!({"operation":"revert", "phase":"accepted",
        "selectionEpoch":9, "selectionIntent":4, "effect":{"effectId":"revert-1","adoptedTarget":source.wire(5)}}) };
    let scope = BusinessScope { target: Some(source), epoch: 9, selection: 4, active: true };
    assert!(event.take_candidate(&scope).is_none());
}
#[test]
fn delete_effect_requires_typed_null_draft_and_migrate_accepts_actual_destination_cwd() {
    let scope = BusinessScope { target: Some(ConversationTarget {
        cwd: "/work".into(), session_path: Some("/real-a.jsonl".into()), session_id: Some("a".into()) }), epoch: 9, selection: 4, active: true };
    let mut event = SessionOperationReceipt { current: true, payload: json!({"operation":"delete","phase":"accepted","selectionEpoch":9,"selectionIntent":4,
        "effect":{"effectId":"delete-1","kind":"new-draft","adoptedTarget":{"cwd":"/work","sessionPath":null,"sessionId":null,"selectionRevision":5}}}) };
    assert!(event.take_candidate(&scope).is_some());
    event.payload["partial"] = json!(true); assert!(event.take_candidate(&scope).is_none());
    event.payload.as_object_mut().unwrap().remove("partial");
    event.payload["effect"]["adoptedTarget"]["sessionId"] = json!("invented");
    assert!(event.take_candidate(&scope).is_none());
    event.payload = json!({"operation":"migrate","phase":"accepted","selectionEpoch":9,"selectionIntent":4,
        "effect":{"effectId":"move-1","adoptedTarget":{"cwd":DESTINATION,"sessionPath":CREATED,"sessionId":"a","selectionRevision":5}}});
    assert_eq!(event.take_candidate(&scope).unwrap().1["cwd"], DESTINATION);
    assert_eq!(event.created_target().unwrap().session_path.as_deref(), Some(CREATED));
    assert!(event.is_open_result());
    event.payload["operation"] = json!("copy"); assert!(event.take_candidate(&scope).is_none());
    event.payload["operation"] = json!("migrate");
    event.payload["effect"]["adoptedTarget"]["sessionPath"] = json!("relative.jsonl");
    assert!(!event.is_open_result() && event.take_candidate(&scope).is_none());
}
#[test]
fn organizer_projection_uses_committed_layout_even_without_discovery() {
    let mut value = payload();
    value["organization"]["folders"][0]["collapsed"] = json!(true);
    value["organization"]["folders"].as_array_mut().unwrap().push(json!({
        "cwd":"/work", "id":"child", "name":"Child", "parentId":"f", "order":2
    }));
    value["organization"]["sessions"].as_array_mut().unwrap().push(json!({
        "cwd":"/work", "path":"/catalog-later.jsonl", "folderId":"child", "order":3
    }));
    value["sessions"] = json!([]);
    let snapshot = Snapshot::parse_for_owner(&value, "/work", 7).unwrap();
    let projection = snapshot.organizer;
    assert_eq!((projection.epoch, projection.cwd.as_str(), projection.revision), (7, "/work", 4));
    assert!(projection.archived_paths.contains("/real-a.jsonl"));
    assert!(projection.layout.folders[0].collapsed);
    assert_eq!(projection.layout.folders[1].parent.as_deref(), Some("f"));
    assert_eq!(projection.layout.placements["/catalog-later.jsonl"].order, Some(3));
    assert!(snapshot.sessions.iter().all(|row| !row.discovered));
}

#[test]
fn projects_only_discovered_real_rows_and_keeps_archive_folder() {
    let snapshot = Snapshot::parse(&payload(), "/work").unwrap();
    assert_eq!(snapshot.revision, 4); assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
    assert_eq!(snapshot.by_path.len(), 2);
    assert!(snapshot.session("/real-b.jsonl").unwrap().discovered);
    assert!(snapshot.sessions[0].archived);
}
#[test]
fn archive_search_matches_saved_titles_and_paths_but_only_real_rows_open() {
    let mut value = payload();
    value["sessions"][0]["sessionId"] = json!("a");
    value["organization"]["sessions"][0]["title"] = json!("Project A");
    value["organization"]["sessions"].as_array_mut().unwrap().push(json!({
        "cwd":"/work", "path":"/OLD.jsonl", "title":"Saved", "archived":true
    }));
    let mut snapshot = Snapshot::parse(&value, "/work").unwrap();
    assert_eq!(snapshot.archive_rows(None, "").as_ref(), &[0, 2]);
    assert_eq!(snapshot.archive_rows(None, "project").as_ref(), &[0]);
    assert_eq!(snapshot.archive_rows(None, "old.jsonl").as_ref(), &[2]);
    let matched = snapshot.archive_rows(None, "real-b");
    assert!(matched.is_empty());
    assert!(Rc::ptr_eq(&matched, &snapshot.archive_rows(None, "real-b")));
    assert_eq!(snapshot.sessions[0].archive_id().map(String::as_str), Some("a"));
    assert!(snapshot.sessions[2].archive_id().is_none());
    snapshot.sessions[0].deleting = true;
    assert!(snapshot.sessions[0].archive_id().is_none());
}

#[test]
fn archive_folders_are_separate_from_sidebar_and_search_crosses_directories() {
    let mut value = payload();
    let org = &mut value["organization"];
    org["folders"].as_array_mut().unwrap().extend([
        json!({"id":"x","cwd":"/work","name":"X","archiveOnly":true}),
        json!({"id":"y","cwd":"/work","name":"Y","archiveOnly":true,"parentId":"x"}),
    ]);
    org["sessions"][0]["archiveFolderId"] = json!("y");
    let snapshot = Snapshot::parse(&value, "/work").unwrap();
    assert_eq!(snapshot.organizer.layout.folders.len(), 1);
    assert!(snapshot.organizer.layout.folders.iter().all(|row| row.id != "x"));
    assert!(snapshot.archive_rows(None, "").is_empty());
    assert_eq!(snapshot.archive_rows(Some("y"), "").as_ref(), &[0]);
    assert_eq!(snapshot.archive_rows(None, "real-a").as_ref(), &[0]);
    assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
    assert_eq!(snapshot.archive_location(Some("y")), "已归档 / X / Y");
    value["organization"]["folders"][2]["parentId"] = json!("f");
    assert!(Snapshot::parse(&value, "/work").is_none());
}

#[test]
fn archive_restore_waits_for_confirmation_and_committed_snapshot() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let tickets = Rc::new(Cell::new(0));
        cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
            pane.update(cx, |view, cx| {
                let scope = BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                    epoch: 9, selection: 4, active: true };
                let reply = |value: Value| Response { connection_epoch: 9, ticket: tickets.get(), id: 1,
                    method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                    result: Ok(json!({"payload":value})) };
                view.set_scope(scope.clone(), cx);
                view.open_archive(cx);
                let mut source = payload();
                source["organization"]["folders"].as_array_mut().unwrap().push(
                    json!({"id":"x","cwd":"/work","name":"Inbox","archiveOnly":true}));
                view.receive(&reply(source.clone()), cx);
                view.start_edit(archive_browser::Action::Move(Item::Session("/real-a.jsonl".into())), window, cx);
                view.visit(Some("x".into()), cx);
                view.save_edit(window, cx);
                assert_eq!(view.pending.as_ref().unwrap().params["args"], json!({"expectedRevision":4,
                    "change":{"type":"setSession","cwd":"/work","path":"/real-a.jsonl","archiveFolderId":"x"}}));
                source["organization"]["revision"] = json!(5);
                source["organization"]["sessions"][0]["archiveFolderId"] = json!("x");
                view.receive(&reply(source.clone()), cx);
                let first = tickets.get();
                let change = view.current().unwrap().sessions[0].restore_change("/work");
                assert_eq!(change, json!({"type":"setSession","cwd":"/work","path":"/real-a.jsonl","archived":false}));
                let restore = Confirmation { scope, revision: 5, change };
                view.restore_archive(&restore, false, cx);
                assert!(view.confirmation.as_ref() == Some(&restore));
                assert_eq!(tickets.get(), first);
                view.restore_archive(&restore, true, cx);
                assert_eq!(tickets.get(), first + 1);
                assert_eq!(view.current().unwrap().archive_rows(Some("x"), "").as_ref(), &[0]);
                let mut saved = source;
                saved["organization"]["revision"] = json!(6);
                saved["organization"]["sessions"][0].as_object_mut().unwrap().remove("archiveFolderId");
                saved["organization"]["sessions"][0]["archived"] = json!(false);
                view.receive(&reply(saved), cx);
                let snapshot = view.current().unwrap();
                assert!(snapshot.archive_rows(Some("x"), "").is_empty());
                assert!(!snapshot.sessions[0].archived);
                assert_eq!(snapshot.sessions[0].folder.as_deref(), Some("f"));
                assert!(view.show_archived);
                view.set_scope(BusinessScope { active: false, ..view.state.scope().clone() }, cx);
                assert!(!view.show_archived);
            });
            cx.new(|cx| gpui_base::Root::new(pane, window, cx))
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn archive_rows_scroll_in_the_workbench_and_only_the_mounted_query_holds_ime() {
    use gpui::{AnyWindowHandle, PlatformInput, ScrollDelta, ScrollEvent, ScrollHandle, point};
    struct Page(Entity<RustSessionsPanel>, ScrollHandle);
    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().id("business-sessions-scroll").w(px(560.)).h(px(360.)).overflow_y_scroll()
                .track_scroll(&self.1).child(self.0.clone())
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let scroll = ScrollHandle::new();
        let mut panel = None;
        let win = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let pane = cx.new(|cx| RustSessionsPanel::new(Rc::new(Cell::new(0)), window, cx));
            pane.update(cx, |view, cx| {
                let mut value = payload();
                value["organization"]["sessions"] = Value::Array((0..24).map(|i| json!({
                    "cwd":"/work", "path":format!("/archive-{i}.jsonl"), "archived":true
                })).collect());
                view.set_scope(BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                    epoch: 9, selection: 4, active: true }, cx);
                view.open_archive(cx);
                view.receive(&Response { connection_epoch: 9, ticket: 1, id: 1,
                    method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                    result: Ok(json!({"payload":value})) }, cx);
            });
            panel = Some(pane.clone());
            let page = cx.new(|_| Page(pane, scroll.clone()));
            cx.new(|cx| gpui_base::Root::new(page, window, cx))
        }).unwrap();
        let panel = panel.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            window.refresh(); window.draw(cx).clear(cx);
            assert!(scroll.max_offset().y > px(800.));
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: point(px(100.), px(280.)),
                delta: ScrollDelta::Lines(point(0., -2.)), ..Default::default() }), cx);
            window.refresh(); window.draw(cx).clear(cx);
            assert!(scroll.offset().y < px(0.));
            let query = panel.read(cx).archive_query.clone();
            query.focus_handle(cx).focus(window, cx);
            query.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
            panel.update(cx, |view, cx| {
                assert!(view.archive_composing(window, cx));
                view.set_scope(BusinessScope { active: false, ..view.state.scope().clone() }, cx);
                assert!(!view.archive_composing(window, cx));
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn archive_reentry_waits_for_the_real_flight_and_publishes_late_restores() {
    let published = Rc::new(Cell::new(None));
    let observed = published.clone();
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        let tickets = Rc::new(Cell::new(0));
        cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let pane = cx.new(|cx| RustSessionsPanel::new(tickets.clone(), window, cx));
            cx.subscribe(&pane, move |_, event: &OrganizerProjection, _| {
                observed.set(Some((event.epoch, event.revision, event.archived_paths.is_empty())));
            }).detach();
            pane.update(cx, |view, cx| {
                let scope = BusinessScope { target: Some(ConversationTarget::new_session("/work".into())),
                    epoch: 9, selection: 4, active: true };
                let inactive = BusinessScope { active: false, ..scope.clone() };
                let reply = |value: Value| Response { connection_epoch: 9, ticket: tickets.get(), id: 1,
                    method: pion_native_dev::agent_wire::AgentMethod::BusinessRequest,
                    result: Ok(json!({"payload":value})) };
                view.set_scope(scope.clone(), cx);
                view.open_archive(cx);
                let first = reply(payload());
                view.set_scope(inactive.clone(), cx);
                view.set_scope(scope.clone(), cx);
                view.open_archive(cx);
                view.open_archive(cx);
                assert_eq!(tickets.get(), first.ticket);
                view.receive(&first, cx);
                assert!(view.current().is_none());
                assert_eq!(tickets.get(), first.ticket + 1);
                view.receive(&reply(payload()), cx);
                let change = view.current().unwrap().sessions[0].restore_change("/work");
                view.patch(change, false, cx);
                let mut saved = payload();
                saved["organization"]["revision"] = json!(5);
                saved["organization"]["sessions"][0]["archived"] = json!(false);
                let commit = reply(saved);
                view.set_scope(inactive, cx);
                view.receive(&commit, cx);
                assert_eq!(tickets.get(), commit.ticket);
                assert!(view.current().unwrap().archive_rows(None, "").is_empty());
                assert!(!view.writable && !view.show_archived);
                view.set_scope(scope, cx);
                view.open_archive(cx);
                assert_eq!(tickets.get(), commit.ticket + 1, "a cached visit still requests a fresh snapshot");
                let mut failure = reply(payload());
                failure.result = Err("offline".into());
                view.receive(&failure, cx);
                assert_eq!(view.notice.as_deref(), Some("offline"));
                assert_eq!(tickets.get(), failure.ticket);
                assert!(!view.state.busy() && view.reads.is_empty());
            });
            cx.new(|cx| gpui_base::Root::new(pane, window, cx))
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
    assert_eq!(published.get(), Some((9, 5, true)));
}

#[test]
fn project_picker_migration_uses_only_the_selected_source_and_registered_destinations() {
    let mut scope = BusinessScope { target: Some(ConversationTarget { cwd: "/work".into(),
        session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) }),
        epoch: 9, selection: 4, active: true };
    let mut value = payload();
    value["sessions"][1]["sessionId"] = json!("b");
    assert!(migration_destinations(&value, &scope).is_none());
    value["mutations"] = json!(["migrate"]);
    value["unsupported"] = json!(["copy","fork","revert","rename","delete"]);
    value["destinations"] = json!([{"cwd":DESTINATION,"title":"Project"}]);
    assert_eq!(migration_destinations(&value, &scope).unwrap(), [(DESTINATION.into(), "Project".into())]);
    scope.target.as_mut().unwrap().session_id = Some("changed".into());
    assert!(migration_destinations(&value, &scope).is_none());
}

#[test]
fn source_capabilities_are_explicit_and_delete_remains_unsupported() {
    let mut value = payload();
    value["mutations"] = json!(["copy", "fork", "revert", "rename"]);
    value["unsupported"] = json!(["delete", "migrate"]);
    let snapshot = Snapshot::parse(&value, "/work").unwrap();
    assert!(snapshot.mutations.contains("rename"));
    value["mutations"] = json!(["delete"]);
    assert!(Snapshot::parse(&value, "/work").is_none());
    value["mutations"] = json!(["copy", "fork", "revert", "rename", "delete", "migrate"]);
    value["unsupported"] = json!([]);
    value["destinations"] = json!([{"cwd":DESTINATION,"title":"Project"}]);
    let full = Snapshot::parse(&value, "/work").unwrap();
    assert!(full.mutations.contains("delete"));
    assert_eq!(full.destinations[0].0, DESTINATION);
}
#[test]
fn slash_clone_requires_the_exact_discovered_source_and_copy_capability() {
    let mut snapshot = Snapshot::parse(&payload(), "/work").unwrap();
    let mut target = ConversationTarget { cwd: "/work".into(), session_path: Some("/real-b.jsonl".into()), session_id: Some("b".into()) };
    snapshot.sessions[1].identity = target.session_id.clone();
    assert!(!snapshot.clone_source(&target));
    snapshot.mutations.insert("copy".into());
    assert!(snapshot.clone_source(&target));
    target.session_id = Some("a".into());
    assert!(!snapshot.clone_source(&target));
    target.session_id = Some("b".into());
    snapshot.sessions[1].deleting = true;
    assert!(!snapshot.clone_source(&target));
}
#[test]
fn fork_points_preserve_real_ids_and_reject_duplicate_ids_without_text_guessing() {
    let mut value = json!({"points":[{"entryId":"actual-a","preview":"same"},{"entryId":"actual-b","preview":"same"}],"leafId":"actual-leaf"});
    let parsed = ForkPoints::parse(&value).unwrap();
    assert_eq!(parsed.points[0].0, "actual-a");
    assert_eq!(parsed.points[1].0, "actual-b");
    assert_eq!(parsed.leaf.as_deref(), Some("actual-leaf"));
    value["points"][1]["preview"] = json!("界".repeat(2001));
    assert_eq!(ForkPoints::parse(&value).unwrap().points[1].1, "界".repeat(2001));
    value["points"][1]["entryId"] = json!("x".repeat(513));
    assert_eq!(ForkPoints::parse(&value).unwrap().points[1].0.len(), 513);
    value["points"][1]["entryId"] = json!("actual-a");
    assert!(ForkPoints::parse(&value).is_none());
    value["points"][1]["entryId"] = Value::Null;
    assert!(ForkPoints::parse(&value).is_none());
}
#[test]
fn rejects_foreign_cwd_duplicate_paths_and_bad_folder_graph_without_empty_fallback() {
    let mut value = payload(); value["sessions"][0]["cwd"] = json!("/other"); assert!(Snapshot::parse(&value, "/work").is_none());
    value = payload(); value["sessions"][1]["path"] = json!("/real-a.jsonl"); assert!(Snapshot::parse(&value, "/work").is_none());
    value = payload(); value["organization"]["folders"][0]["parentId"] = json!("f"); assert!(Snapshot::parse(&value, "/work").is_none());
    value = payload(); value["organization"]["sessions"][0]["folderId"] = json!("missing"); assert!(Snapshot::parse(&value, "/work").is_none());
}
