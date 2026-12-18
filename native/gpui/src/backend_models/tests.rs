use super::*;
use pion_native_dev::{agent_wire::Response, conversation_state::ConversationTarget};

fn runtime_page() -> Value {
    json!({"availability":"available", "backendId":"backend-a",
        "catalogAvailability":"unavailable", "catalog":null,
        "pagination":{"snapshotId":"snapshot-a", "provider":null, "providerOffset":0,
            "modelOffset":0, "modelTotal":2, "runtimeModelTotal":2, "catalogModelTotal":0,
            "subagentModelTotal":0, "pageSize":2},
        "models":[{"provider":"p", "id":"family/one", "transport":"api-a", "visible":true},
            {"provider":"q", "id":"two", "transport":"api-b", "visible":true}],
        "thinkingLevels":["off", "high"], "selected":null, "thinking":"off"})
}

fn fixture(navigation: CommandNavigation) -> (BackendModels, Selection) {
    let mut picker = BackendModels::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8))), Rc::new(Cell::new(20)));
    let selection = Selection { route: "route-a".into(), revision: 3,
        target: ConversationTarget { cwd: "/project".into(), session_path: Some("/project/a.jsonl".into()), session_id: Some("a".into()) } };
    picker.wire.set_scope(picker_scope(8, &selection));
    let catalog_requested = matches!(navigation, CommandNavigation::Model { .. });
    picker.display = Some(Display { selection: selection.clone(), navigation, page: None, loading: None, runtime: None, shown: None, thinking_candidates: None, thinking_receipt: None, queued: None, publish_incrementally: false, notice: "", reply_error: None, snapshot_requested: false, visibility_dirty: false, folded: false, exact_parameter_consumed: false, exact_parameter: None, search: None, completed_search: None, catalog_requested });
    picker.advance_token().unwrap();
    (picker, selection)
}

// Use the production business envelope and receipt state without spawning
// an owner process. Only the transport admission is simulated.
fn admit(picker: &mut BackendModels, flight: Flight, payload: Value) -> Response {
    let (op, args) = match flight {
        Flight::Status => ("snapshot", json!({})),
        _ => flight.request(picker.display.as_ref().unwrap()).unwrap(),
    };
    if matches!(flight, Flight::Snapshot | Flight::Status)
        && let Some(display) = &mut picker.display
    { display.snapshot_requested = false; }
    let request = picker.wire.request(op, args).unwrap();
    assert!(picker.wire.can_dispatch(&request));
    picker.flight = Some((request.clone(), flight));
    let mut result = request.params;
    result.as_object_mut().unwrap().remove("args");
    result["payload"] = payload;
    Response { connection_epoch: 8, ticket: request.ticket, id: 1, method: request.method, result: Ok(result) }
}

fn exact_display(navigation: CommandNavigation, value: Value) -> Display {
    let (mut picker, _) = fixture(navigation);
    let display = picker.display.as_mut().unwrap();
    let page = Page::parse(&value).unwrap();
    let page = Rc::new(page);
    display.publish_page(&page, true);
    display.runtime = Some(page);
    picker.display.take().unwrap()
}

#[test]
fn exact_model_parameter_consumes_once_and_uses_runtime_transport() {
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
    let apply = display.choice(0, true).unwrap();
    assert_eq!(apply.request(), ("setModel", json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"})));
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    display.runtime = Some(Rc::new(Page::parse(&runtime_page()).unwrap()));
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
}

#[test]
fn hidden_or_unmarked_runtime_rows_keep_exact_command_actions_only() {
    for visibility in [Some(json!(false)), Some(json!("true")), None] {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
        let mut value = runtime_page();
        let row = value["models"][0].as_object_mut().unwrap();
        row.insert("name".into(), json!("Hidden SDK name"));
        if let Some(mark) = visibility { row.insert("visible".into(), mark); }
        else { row.remove("visible"); }
        let read = admit(&mut picker, Flight::Snapshot, value);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (text, actions) = picker.controls().unwrap();
        assert!(!text.contains("Hidden SDK name"));
        assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
        assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
        let display = picker.display.as_mut().unwrap();
        let action = display.take_exact_parameter_action("backend-a").unwrap();
        let apply = picker.stage_action(action).unwrap();
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
            json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"}))));
        assert!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").is_none());
    }
}

#[test]
fn exact_parameter_waits_for_matching_backend_and_complete_candidates() {
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, runtime_page());
    display.snapshot_requested = true;
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    display.snapshot_requested = false;
    assert_eq!(display.take_exact_parameter_action("backend-b"), None);
    Rc::make_mut(display.runtime.as_mut().unwrap()).runtime_total = 3;
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    assert!(!display.exact_parameter_consumed);
    Rc::make_mut(display.runtime.as_mut().unwrap()).runtime_total = 2;
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(0)));
}

#[test]
fn unknown_and_ambiguous_parameters_leave_selector_and_never_retry() {
    for parameter in ["p", "p/family", "P/family/one", " p/family/one"] {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some(parameter.into()) }, runtime_page());
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        assert!(display.exact_parameter_consumed);
        assert!(display.page.is_some());
    }
    let mut value = runtime_page();
    value["models"][1] = json!({"provider":"p", "id":"family/one", "transport":"other-api", "visible":false});
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, value);
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    assert_eq!(display.notice, MODEL_PARAMETER_NOT_APPLIED);
    Rc::make_mut(display.runtime.as_mut().unwrap()).models[1].id = "different".into();
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
}

#[test]
fn exact_model_parameter_accepts_slashes_in_provider_and_unqualified_id() {
    let mut value = runtime_page();
    value["models"][1] = json!({"provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api", "visible":false});
    for (parameter, index, expected) in [
        ("faux/plugin/runtime-0", 1, json!({"backendId":"backend-a", "provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api"})),
        ("runtime-0", 1, json!({"backendId":"backend-a", "provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api"})),
        ("family/one", 0, json!({"backendId":"backend-a", "provider":"p", "id":"family/one", "transport":"api-a"})),
    ] {
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some(parameter.into()) }, value.clone());
        assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(index)));
        assert_eq!(display.choice(index, true).unwrap().request(), ("setModel", expected));
    }
}

#[test]
fn exact_model_parameter_reports_slash_collisions_even_with_a_hidden_candidate() {
    for (provider, id) in [("faux", "plugin/runtime-0"), ("other", "faux/plugin/runtime-0")] {
        let (mut picker, _) = fixture(CommandNavigation::Model { provider_id: None });
        let mut value = runtime_page();
        value["models"][0] = json!({"provider":"faux/plugin", "id":"runtime-0", "transport":"plugin-api", "visible":false});
        value["models"][1] = json!({"provider":provider, "id":id, "transport":"api-b", "visible":true});
        let mut display = exact_display(CommandNavigation::Model { provider_id: Some("faux/plugin/runtime-0".into()) }, value);
        assert_eq!(display.take_exact_parameter_action("backend-a"), None);
        assert!(display.exact_parameter_consumed && display.exact_parameter.is_none());
        picker.display = Some(display);
        let (text, actions) = picker.controls().unwrap();
        assert!(text.contains("未找到唯一匹配的模型"));
        assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(1)));
    }
}

#[test]
fn exact_thinking_skips_the_drawer_from_first_read_through_settlement() {
    for level in ["high", "low"] {
        let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
        let read = admit(&mut picker, Flight::Status, runtime_page());
        picker.open_display(&selection, CommandNavigation::Thinking { level: Some(level.into()) }).unwrap();
        let hidden = |picker: &BackendModels| {
            assert!(picker.direct_thinking() && picker.search().is_none() && picker.completed_search().is_none());
            assert!(picker.controls().is_none() && picker.thinking_scale().is_none());
        };
        hidden(&picker);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        hidden(&picker);
        let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a");
        if level == "low" {
            assert!(action.is_none());
            assert_eq!(picker.thinking_command_error(), Some(THINKING_PARAMETER_NOT_APPLIED));
            continue;
        }
        let flight = picker.stage_action(action.unwrap()).unwrap();
        let mut value = runtime_page();
        value["thinking"] = json!(level);
        let reply = admit(&mut picker, flight, value);
        hidden(&picker);
        assert!(!picker.take_applied_parameter(&selection));
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        hidden(&picker);
        assert_eq!(picker.thinking_command_error(), None);
        assert!(picker.take_applied_parameter(&selection));
    }
}

#[test]
fn exact_thinking_and_current_values_are_once_only_actions() {
    let mut display = exact_display(CommandNavigation::Thinking { level: Some("high".into()) }, runtime_page());
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(1)));
    assert_eq!(display.choice(1, true).unwrap().request(), ("setThinking", json!({"backendId":"backend-a", "level":"high"})));
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    let mut display = exact_display(CommandNavigation::Thinking { level: Some("off".into()) }, runtime_page());
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Current(0)));
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
    let mut value = runtime_page();
    value["selected"] = value["models"][0].clone();
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("p/family/one".into()) }, value);
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Current(0)));
}

#[test]
fn exact_action_uses_stable_display_index_with_latest_runtime_authority() {
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("q/two".into()) }, runtime_page());
    display.page.as_mut().unwrap().models.insert(0, Model { provider: "retired".into(), id: "old".into(), transport: "api".into(), name: None, visible: false });
    assert_eq!(display.take_exact_parameter_action("backend-a"), Some(ModelAction::Choose(2)));
    let mut display = exact_display(CommandNavigation::Model { provider_id: Some("q/two".into()) }, runtime_page());
    Rc::make_mut(display.runtime.as_mut().unwrap()).models[1].id = "replacement".into();
    assert_eq!(display.take_exact_parameter_action("backend-a"), None);
}

#[test]
fn exact_action_retires_on_captured_selection_revision_change() {
    let (mut picker, mut selection) = fixture(CommandNavigation::Thinking { level: Some("high".into()) });
    selection.revision += 1;
    assert_eq!(picker.take_exact_parameter_action(&selection), None);
    assert!(picker.display.is_none());
}

#[test]
fn applied_current_parameter_requires_the_automatic_action_and_is_taken_once() {
    for navigation in [
        CommandNavigation::Model { provider_id: Some("p/family/one".into()) },
        CommandNavigation::Thinking { level: Some("off".into()) },
    ] {
        let (mut picker, selection) = fixture(navigation);
        assert_eq!(picker.act(&selection, picker.token, ModelAction::Current(0)), Ok(()));
        assert!(!picker.take_applied_parameter(&selection));
        let mut value = runtime_page();
        value["selected"] = value["models"][0].clone();
        let navigation = picker.display.take().unwrap().navigation;
        picker.display = Some(exact_display(navigation, value));
        let kind = match picker.display.as_ref().unwrap().navigation {
            CommandNavigation::Model { .. } => ModelSearchKind::Model,
            CommandNavigation::Thinking { .. } => ModelSearchKind::Thinking,
        };
        let opening = Some(ModelSearch { opening: picker.token, kind });
        picker.display.as_mut().unwrap().search = opening;
        let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
        assert!(!picker.take_applied_parameter(&selection));
        assert_eq!(picker.act(&selection, picker.token, action), Ok(()));
        assert!(picker.take_applied_parameter(&selection));
        assert!(!picker.take_applied_parameter(&selection));
        assert_eq!(picker.completed_search(), opening);
        assert!(picker.search().is_none());
        assert_eq!(picker.act(&selection, picker.token, ModelAction::Close), Ok(()));
        assert!(picker.completed_search().is_none());
    }
}

#[test]
fn exact_apply_parameter_receipt_requires_the_accepted_runtime_snapshot() {
    for thinking in [false, true] {
        let navigation = || if thinking { CommandNavigation::Thinking { level: Some("high".into()) } }
            else { CommandNavigation::Model { provider_id: Some("p/family/one".into()) } };
        for outcome in ["accepted", "wrong-value", "wrong-backend", "malformed", "error", "rejected", "manual"] {
            let (mut picker, selection) = fixture(navigation());
            let opening = Some(ModelSearch { opening: picker.token, kind: if thinking { ModelSearchKind::Thinking } else { ModelSearchKind::Model } });
            let mut display = exact_display(navigation(), runtime_page());
            display.search = opening;
            picker.display = Some(display);
            let action = if outcome == "manual" { ModelAction::Choose(if thinking { 1 } else { 0 }) }
                else { picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap() };
            let apply = picker.stage_action(action).unwrap();
            assert!(!picker.take_applied_parameter(&selection));
            let mut value = runtime_page();
            value["selected"] = value["models"][0].clone();
            value["thinking"] = json!("high");
            match outcome {
                "wrong-value" if thinking => value["thinking"] = json!("off"),
                "wrong-value" => value["selected"] = value["models"][1].clone(),
                "wrong-backend" => value["backendId"] = json!("backend-b"),
                "malformed" => value = Value::Null,
                _ => {}
            }
            let mut reply = admit(&mut picker, apply, value);
            assert_eq!(picker.search(), opening, "keep the same editor while apply is pending");
            assert!(picker.completed_search().is_none());
            let event = match outcome {
                "rejected" => OwnerEvent::Rejected { ticket: reply.ticket },
                "error" => { reply.result = Err("failed".into()); OwnerEvent::Response(reply) }
                _ => OwnerEvent::Response(reply),
            };
            picker.owner_event(&event, Some(&selection));
            assert!(!picker.pending());
            let exiting = outcome == "accepted" || outcome == "manual" && !thinking;
            assert_eq!(picker.search(), if exiting { None } else { opening }, "{outcome}");
            assert_eq!(picker.completed_search(), if exiting { opening } else { None }, "{outcome}");
            assert_eq!(picker.controls().is_none(), exiting);
            if outcome == "manual" && thinking {
                assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
            }
            assert_eq!(picker.take_applied_parameter(&selection), outcome == "accepted");
            assert!(!picker.take_applied_parameter(&selection));
            if outcome != "manual" {
                assert_eq!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a"), None);
            }
        }
    }
}

#[test]
fn visibility_change_survives_a_held_snapshot_without_reopening_search() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let reply = admit(&mut picker, Flight::Snapshot, runtime_page());
    let opening = picker.search();
    picker.provider_visibility_changed();
    assert!(picker.opening_read().is_none());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
    assert_eq!(picker.search(), opening);
}

#[test]
fn first_model_open_attaches_held_status_without_an_opening() {
    let nav = || CommandNavigation::Model { provider_id: None };
    for backend in ["backend-a", "wrong-backend"] {
        let (mut picker, selection) = fixture(nav());
        picker.retire_display();
        picker.observe_runtime(Some(&selection), Some("backend-a"));
        picker.wire.set_scope(picker_scope(8, &selection));
        let mut payload = runtime_page();
        payload["backendId"] = json!(backend);
        let status = admit(&mut picker, Flight::Status, payload);
        assert!(picker.search().is_none() && picker.pending());
        picker.open_display(&selection, nav()).unwrap();
        let opening = picker.search().unwrap();
        assert_eq!(opening.kind, ModelSearchKind::Model);
        assert!(picker.controls().is_some() && picker.opening_read().is_none());
        assert_eq!(picker.flight.as_ref().unwrap().0.ticket, status.ticket);
        picker.owner_event(&OwnerEvent::Response(status), Some(&selection));
        assert!(!picker.pending());
        assert_eq!(picker.search(), Some(opening));
        assert_eq!(picker.choices_enabled(), backend == "backend-a");
        assert_eq!(picker.opening_read().is_some(), backend != "backend-a");
    }
}

#[test]
fn new_selection_opens_while_old_scope_drains() {
    let nav = || CommandNavigation::Model { provider_id: None };
    for rejected in [false, true] {
        let (mut picker, a) = fixture(nav());
        let old = admit(&mut picker, Flight::Snapshot, runtime_page());
        // Even the same wire target fences an older route projection.
        let mut b = a.clone();
        b.route = "route-b".into();
        picker.observe_runtime(Some(&b), Some("backend-b"));
        picker.open_display(&b, nav()).unwrap();
        let opening = picker.search().unwrap();
        assert!(picker.pending() && picker.opening_read().is_none());
        assert!(picker.controls().is_some() && !picker.choices_enabled());
        let event = if rejected { OwnerEvent::Rejected { ticket: old.ticket } } else { OwnerEvent::Response(old) };
        picker.owner_event(&event, Some(&b));
        assert!(!picker.pending() && !picker.choices_enabled());
        assert_eq!(picker.display.as_ref().unwrap().notice, "");
        let read_b = picker.opening_read().unwrap();
        let mut payload = runtime_page();
        payload["backendId"] = json!("backend-b");
        let reply = admit(&mut picker, read_b, payload);
        picker.owner_event(&OwnerEvent::Response(reply), Some(&b));
        assert_eq!(picker.search(), Some(opening));
        assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().backend.as_deref(), Some("backend-b"));
    }
}

#[test]
fn picker_reopen_and_reversal_preserve_the_real_flight_and_applied_value() {
    let nav = CommandNavigation::Model { provider_id: None };
    let thinking = CommandNavigation::Thinking { level: None };
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let mut display = exact_display(CommandNavigation::Model { provider_id: None }, runtime_page());
    let opening = ModelSearch { opening: picker.token, kind: ModelSearchKind::Model };
    display.search = Some(opening);
    picker.display = Some(display);
    let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
    let mut payload = runtime_page();
    payload["selected"] = payload["models"][0].clone();
    let reply = admit(&mut picker, apply, payload);
    let request = reply.ticket;
    // Reopening the active page and switching back and forth only
    // reproject the existing selection. The original reply still owns the lane.
    assert!(picker.reuse_picker(&selection, &nav));
    assert_eq!(picker.search(), Some(opening));
    assert!(picker.reuse_picker(&selection, &thinking));
    let scale = picker.thinking_scale().unwrap();
    let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued).is_none());
    assert!(picker.reuse_picker(&selection, &nav));
    assert_ne!(picker.search(), Some(opening));
    assert!(picker.thinking_scale().is_none());
    assert!(picker.reuse_picker(&selection, &thinking));
    let reopened = picker.thinking_scale().unwrap();
    assert_ne!(reopened.token, scale.token);
    assert_eq!(reopened.snapshot, scale.snapshot);
    assert_eq!(reopened.desired, Some(1));
    assert_eq!(picker.flight.as_ref().unwrap().0.ticket, request);
    assert!(picker.take_queued_flight().is_none());
    assert!(picker.reuse_picker(&selection, &nav));
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(!picker.pending());
    let queued = picker.take_queued_flight().unwrap();
    assert_eq!(queued.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"high"}))));
    assert!(picker.take_queued_flight().is_none());
    assert!(picker.completed_search().is_none());
    assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(0)));
}

#[test]
fn completed_writer_without_snapshot_keeps_actual_values_and_never_replays() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let before = picker.display.as_ref().unwrap().shown.clone().unwrap();
    let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
    let reply = admit(&mut picker, apply, json!({"operationCompleted":true}));
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(!picker.pending());
    assert!(Rc::ptr_eq(picker.display.as_ref().unwrap().shown.as_ref().unwrap(), &before));
    assert_eq!(picker.display.as_ref().unwrap().notice, "");
    assert!(picker.take_queued_flight().is_none());
    assert!(picker.completed_search().is_none());
}

#[test]
fn directory_page_survives_fold_and_reopen_on_thinking() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let mut page = runtime_page();
    page["pagination"]["modelTotal"] = json!(3);
    page["pagination"]["runtimeModelTotal"] = json!(3);
    let head = admit(&mut picker, Flight::Snapshot, page.clone());
    picker.owner_event(&OwnerEvent::Response(head), Some(&selection));
    page["pagination"]["modelOffset"] = json!(2);
    page["models"] = json!([{"provider":"q", "id":"three", "transport":"api-b", "visible":true}]);
    let tail = admit(&mut picker, Flight::Page(2), page);
    picker.close_picker();
    assert!(picker.controls().is_none() && picker.pending());
    picker.open_display(&selection, CommandNavigation::Thinking { level: None }).unwrap();
    assert_eq!(picker.flight.as_ref().unwrap().0.ticket, tail.ticket);
    picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
    assert!(picker.reuse_picker(&selection, &CommandNavigation::Model { provider_id: None }));
    assert!(picker.opening_read().is_none());
    assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Choose(2)));
}

#[test]
fn read_admission_can_complete_a_directory_without_consuming_a_queued_choice() {
    let nav = || CommandNavigation::Model { provider_id: None };
    let (mut picker, selection) = fixture(nav());
    picker.retire_display();
    picker.observe_runtime(Some(&selection), Some("backend-a"));
    assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
    picker.open_display(&selection, nav()).unwrap();
    // The synthetic owner does not dispatch; stage the first read below.
    let display = picker.display.as_mut().unwrap();
    display.snapshot_requested = true;
    display.notice = "";
    assert!(matches!(picker.take_admitted_flight(false, true), (None, false)));
    let (Some(read @ Flight::Snapshot), false) = picker.take_admitted_flight(true, false) else { panic!("expected an admitted read") };
    let mut page = runtime_page();
    page["pagination"]["modelTotal"] = json!(5);
    page["pagination"]["runtimeModelTotal"] = json!(5);
    let first = admit(&mut picker, read, page.clone());
    picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
    let (Some(second @ Flight::Page(2)), false) = picker.take_admitted_flight(true, false) else { panic!("expected the next page") };
    page["pagination"]["modelOffset"] = json!(2);
    page["selected"] = page["models"][1].clone();
    page["models"] = json!([
        {"provider":"r", "id":"three", "transport":"api-c", "visible":true},
        {"provider":"r", "id":"four", "transport":"api-c", "visible":true}
    ]);
    let second = admit(&mut picker, second, page.clone());
    let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued).is_none());
    assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
    assert_eq!(picker.act(&selection, picker.token, ModelAction::Refresh), Err(BUSY));
    assert_eq!(picker.controls().unwrap().0, "选择会话模型");
    picker.owner_event(&OwnerEvent::Response(second), Some(&selection));
    assert!(matches!(picker.take_admitted_flight(false, false), (None, false)));
    let (Some(tail @ Flight::Page(4)), false) = picker.take_admitted_flight(true, false) else { panic!("expected the last page") };
    page["pagination"]["modelOffset"] = json!(4);
    page["models"] = json!([{"provider":"r", "id":"five", "transport":"api-c", "visible":true}]);
    let tail = admit(&mut picker, tail, page);
    picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
    assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().models.len(), 5);
    assert!(matches!(picker.take_admitted_flight(true, false), (None, false)));
    assert!(picker.display.as_ref().unwrap().queued.is_some());
    // This choice is now confirmed by the readback. Only the write path retires it.
    assert!(matches!(picker.take_admitted_flight(false, true), (None, true)));
    assert!(!picker.pending() && picker.display.as_ref().unwrap().queued.is_none());
}

#[test]
fn synchronous_queued_setter_rejection_leaves_the_original_paging_cursor() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let mut page = runtime_page();
    page["pagination"]["modelTotal"] = json!(3);
    page["pagination"]["runtimeModelTotal"] = json!(3);
    let first = admit(&mut picker, Flight::Snapshot, page.clone());
    let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued).is_none());
    picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
    let (Some(write @ Flight::Apply(_)), true) = picker.take_admitted_flight(true, true) else { panic!("expected the queued setter") };
    // The dormant fixture owner rejects the setter before transport admission.
    assert_eq!(picker.dispatch(write), Err(NOT_SENT));
    assert!(!picker.pending() && !picker.apply_pending());
    assert!(picker.display.as_ref().unwrap().queued.is_none());
    let (Some(tail @ Flight::Page(2)), false) = picker.take_admitted_flight(true, true) else { panic!("expected only the original continuation") };
    assert_eq!(tail.request(picker.display.as_ref().unwrap()).unwrap().1["snapshotId"], "snapshot-a");
    page["pagination"]["modelOffset"] = json!(2);
    page["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c", "visible":true}]);
    let tail = admit(&mut picker, tail, page);
    picker.owner_event(&OwnerEvent::Response(tail), Some(&selection));
    assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().models.len(), 3);
    assert_eq!(picker.controls().unwrap().0, format!("选择会话模型\n{APPLY_NOT_SENT}"));
    assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
}

#[test]
fn failed_setter_preserves_latest_choice_and_first_model_directory_demand() {
    let thinking = || CommandNavigation::Thinking { level: None };
    let model = || CommandNavigation::Model { provider_id: None };
    let (mut picker, selection) = fixture(thinking());
    let mut payload = runtime_page();
    payload["pagination"]["modelTotal"] = json!(3);
    payload["pagination"]["runtimeModelTotal"] = json!(3);
    let read = admit(&mut picker, Flight::Status, payload.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Thinking });
    let flight = picker.stage_action(ModelAction::Choose(1)).unwrap();
    let mut reply = admit(&mut picker, flight, Value::Null);
    reply.result = Err("fixture setter failed".into());
    picker.open_display(&selection, model()).unwrap();
    for index in [0, 1] {
        let choice = picker.stage_action(ModelAction::Choose(index)).unwrap();
        assert!(picker.defer_if_pending(choice).is_none());
    }
    assert!(picker.reuse_picker(&selection, &thinking()));
    assert!(picker.reuse_picker(&selection, &model()));
    assert!(picker.opening_read().is_none() && picker.take_queued_flight().is_none());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    let queued = picker.take_queued_flight().unwrap();
    assert_eq!(queued.request(picker.display.as_ref().unwrap()).unwrap().1["id"], "two");
    let reply = admit(&mut picker, queued, json!({"backendId":"backend-a", "selected":payload["models"][1]}));
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(picker.take_queued_flight().is_none());
    let read = picker.opening_read().unwrap();
    let mut reply = admit(&mut picker, read, Value::Null);
    reply.result = Err("fixture read failed".into());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(picker.opening_read().is_none());
    assert!(picker.reuse_picker(&selection, &model())); // Explicit retry of the missing directory.
    assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
    assert!(picker.take_queued_flight().is_none());
}

#[test]
fn explicit_close_clears_unsent_choice_but_can_reopen_the_held_setter() {
    let nav = || CommandNavigation::Model { provider_id: None };
    let (mut picker, selection) = fixture(nav());
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
    let mut reply = admit(&mut picker, apply, Value::Null);
    reply.result = Err("fixture setter failed".into());
    let token = picker.token;
    let next = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(next).is_none());
    assert!(picker.display.as_ref().unwrap().queued.is_some());
    picker.act(&selection, token, ModelAction::Close).unwrap();
    assert!(picker.controls().is_none() && picker.search().is_none());
    assert!(picker.pending() && picker.apply_pending());
    assert!(picker.display.as_ref().unwrap().queued.is_none());
    picker.open_display(&selection, nav()).unwrap();
    assert_ne!(picker.token, token);
    assert!(picker.choices_enabled());
    assert_eq!(picker.flight.as_ref().unwrap().0.ticket, reply.ticket);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(picker.take_queued_flight().is_none() && picker.opening_read().is_none());
    assert!(picker.stage_action(ModelAction::Choose(0)).is_ok()); // A new explicit action is allowed.
}

#[test]
fn exact_apply_parameter_is_recorded_before_automatic_continuation() {
    let navigation = CommandNavigation::Model { provider_id: Some("p/family/one".into()) };
    let (mut picker, selection) = fixture(navigation);
    let navigation = picker.display.take().unwrap().navigation;
    picker.display = Some(exact_display(navigation, runtime_page()));
    let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
    let apply = picker.stage_action(action).unwrap();
    let mut value = runtime_page();
    value["selected"] = value["models"][0].clone();
    value["pagination"]["modelTotal"] = json!(3);
    value["pagination"]["runtimeModelTotal"] = json!(3);
    let reply = admit(&mut picker, apply, value);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(picker.display.as_ref().unwrap().loading.is_some());
    assert!(picker.take_applied_parameter(&selection));
    assert!(!picker.take_applied_parameter(&selection));
}

#[test]
fn automatic_parameter_receipt_retires_on_close_selection_or_different_manual_choice() {
    for retire in ["close", "selection", "manual"] {
        let navigation = CommandNavigation::Model { provider_id: Some("p/family/one".into()) };
        let (mut picker, mut selection) = fixture(navigation);
        let navigation = picker.display.take().unwrap().navigation;
        picker.display = Some(exact_display(navigation, runtime_page()));
        let action = picker.display.as_mut().unwrap().take_exact_parameter_action("backend-a").unwrap();
        let apply = picker.stage_action(if retire == "manual" { ModelAction::Choose(1) } else { action }).unwrap();
        let mut value = runtime_page();
        value["selected"] = value["models"][if retire == "manual" { 1 } else { 0 }].clone();
        let reply = admit(&mut picker, apply, value);
        if retire == "close" { picker.retire_display(); }
        if retire == "selection" { selection.revision += 1; }
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.take_applied_parameter(&selection));
    }
}

#[test]
fn adaptive_pages_accept_real_stride_and_reject_nonprogress() {
    let mut value = runtime_page();
    value["pagination"]["pageSize"] = json!(32);
    value["pagination"]["runtimeModelTotal"] = json!(33);
    value["pagination"]["modelTotal"] = json!(33);
    value["models"] = json!((0..32).map(|i| json!({"provider":"p", "id":format!("m-{i}"), "transport":"sse"})).collect::<Vec<_>>());
    let page = Page::parse(&value).unwrap();
    assert_eq!(page.next_offset(), Some(32));
    value["pagination"]["pageSize"] = json!(0);
    assert!(Page::parse(&value).is_none());
    value["pagination"]["pageSize"] = json!(33);
    assert!(Page::parse(&value).is_none());
    value["pagination"]["pageSize"] = json!(31);
    assert!(Page::parse(&value).is_none());
}

#[test]
fn first_rows_are_visible_while_the_rest_are_still_loading() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let mut value = runtime_page();
    value["pagination"]["modelTotal"] = json!(1609);
    value["pagination"]["runtimeModelTotal"] = json!(1609);
    let reply = admit(&mut picker, Flight::Snapshot, value);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    let display = picker.display.as_ref().unwrap();
    assert_eq!(display.page.as_ref().unwrap().models.len(), 2);
    assert_eq!(display.loading.as_ref().unwrap().next_offset(), Some(2));
    let (heading, actions) = picker.controls().unwrap();
    assert!(matches!(picker.opening_read(), Some(Flight::Page(2))));
    assert_eq!(heading, "选择会话模型");
    assert_eq!(actions.iter().filter(|(_, action, _)| matches!(action, ModelAction::Choose(_))).count(), 2);
    let page = display.paging().unwrap().clone();
    assert!(!Flight::Page(0).accepts(display, &page));
    let mut skipped = page;
    skipped.offset = 1;
    assert!(!Flight::Page(1).accepts(display, &skipped));
    skipped.offset = 3;
    assert!(!Flight::Page(3).accepts(display, &skipped));
}

#[test]
fn picker_hides_command_hint_and_choice_applies_the_exact_tuple() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("p/family/one".into()) });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    assert!(!picker.pending());
    let (heading, actions) = picker.controls().unwrap();
    assert_eq!(heading, "选择会话模型");
    assert!(actions.iter().any(|(_, a, label)| *a == ModelAction::Choose(0) && label.starts_with("family/one\0")));
    let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(!picker.pending());
    assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
        json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))));
}

#[test]
fn accumulated_model_pages_keep_global_choice_indices_without_page_buttons() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let mut first_page = runtime_page();
    first_page["pagination"]["modelTotal"] = json!(3);
    first_page["pagination"]["runtimeModelTotal"] = json!(3);
    let first = admit(&mut picker, Flight::Snapshot, first_page.clone());
    picker.owner_event(&OwnerEvent::Response(first), Some(&selection));
    let mut last = first_page;
    last["pagination"]["modelOffset"] = json!(2);
    last["models"] = json!([{"provider":"r", "id":"three", "transport":"api-c", "visible":true}]);
    let reply = admit(&mut picker, Flight::Page(2), last);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    let (_, actions) = picker.controls().unwrap();
    assert_eq!(actions.iter().filter(|(_, action, _)| matches!(action, ModelAction::Choose(_))).count(), 3);
    assert_eq!(actions.len(), 5); // close, refresh, and the three choices
    let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
    assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
        json!({"backendId":"backend-a", "provider":"r", "id":"three", "transport":"api-c"}))));
}

#[test]
fn backend_replacement_retires_old_choices_and_preserves_display_indices() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: Some("q/two".into()) });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let old_token = picker.token;
    let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
    picker.observe_runtime(Some(&selection), Some("backend-b"));
    let token = picker.token;
    assert_ne!(token, old_token);
    assert_eq!(picker.display.as_ref().unwrap().page.as_ref().unwrap().models, before);
    assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

    let mut latest = runtime_page();
    latest["backendId"] = json!("backend-b");
    latest["models"] = json!([
        {"provider":"q", "id":"two", "transport":"api-new", "visible":true},
        {"provider":"p", "id":"family/one", "transport":"api-a", "visible":true}
    ]);
    let read = admit(&mut picker, Flight::Snapshot, latest);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    assert_eq!(picker.token, token);
    assert!(picker.display.as_mut().unwrap().take_exact_parameter_action("backend-b").is_none());
    assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
    let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
    assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setModel",
        json!({"backendId":"backend-b", "provider":"q", "id":"two", "transport":"api-new"}))));
}

#[test]
fn stale_read_failure_leaves_the_next_cold_read_owed() {
    let nav = || CommandNavigation::Model { provider_id: None };
    let (mut picker, a) = fixture(nav());
    let mut old = admit(&mut picker, Flight::Snapshot, Value::Null);
    old.result = Err("private error from A".into());
    let mut b = a;
    b.route = "route-b".into();
    b.revision += 1;
    b.target.session_path = None;
    b.target.session_id = None;
    picker.open_display(&b, nav()).unwrap();
    let opening = picker.search().unwrap();
    assert_eq!(picker.controls().unwrap().0, "选择会话模型");
    assert!(picker.take_admitted_flight(true, false).0.is_none());
    picker.owner_event(&OwnerEvent::Response(old), Some(&b));
    assert!(picker.display.as_ref().unwrap().reply_error.is_none());

    let (Some(read @ Flight::Snapshot), false) = picker.take_admitted_flight(true, false) else { panic!("B still owes its first read") };
    let mut cold = runtime_page();
    cold["availability"] = json!("unavailable");
    cold["backendId"] = Value::Null;
    cold["models"] = json!([]);
    cold["thinkingLevels"] = json!([]);
    cold["thinking"] = Value::Null;
    cold["pagination"]["snapshotId"] = json!("cold-b");
    cold["pagination"]["runtimeModelTotal"] = json!(0);
    cold["pagination"]["modelTotal"] = json!(0);
    let read = admit(&mut picker, read, cold);
    assert!(picker.pending());
    picker.owner_event(&OwnerEvent::Response(read), Some(&b));
    assert_eq!(picker.display.as_ref().unwrap().shown.as_ref().unwrap().id, "cold-b");
    assert_eq!(picker.search(), Some(opening));
    let (heading, actions) = picker.controls().unwrap();
    assert_eq!(heading, format!("本地模型目录 · 只读\n{NO_MODEL_RUNTIME}"));
    assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Refresh));
    assert!(picker.take_admitted_flight(true, false).0.is_none());
}

#[test]
fn pending_thinking_apply_retains_the_live_scale_and_confirmed_value() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let before = picker.thinking_scale().unwrap();
    let controls = picker.controls().unwrap();
    assert!(!controls.1.iter().any(|(_, action, _)| *action == ModelAction::Refresh));
    let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
    let mut next = runtime_page();
    next["thinking"] = json!("high");
    let response = admit(&mut picker, apply, next);
    assert!(picker.pending() && picker.choices_enabled());
    assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { desired: Some(1), ..before });

    picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Thinking });
    assert!(picker.reuse_picker(&selection, &CommandNavigation::Model { provider_id: None }));
    let queued_model = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued_model).is_none());
    assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
    let scale = picker.thinking_scale().unwrap();
    assert_eq!((scale.current, scale.desired), (Some(0), Some(1)));
    assert_eq!(picker.flight.as_ref().unwrap().0.ticket, response.ticket);

    let ticket = response.ticket;
    picker.owner_event(&OwnerEvent::Response(response), Some(&selection));
    let scale = picker.thinking_scale().unwrap();
    assert_eq!(scale.confirmed, Some(ticket));
    assert_eq!((scale.current, scale.desired), (Some(1), None));
    assert_eq!(picker.controls().unwrap().0, controls.0);
    assert!(matches!(picker.take_queued_flight(), Some(Flight::Apply(Apply { choice: Choice::Model(_), .. }))));
}

#[test]
fn thinking_choices_coalesce_until_the_original_wire_reply() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let mut page = runtime_page();
    page["thinkingLevels"] = json!(["off", "medium", "high", "max"]);
    let read = admit(&mut picker, Flight::Snapshot, page.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let original = picker.thinking_scale().unwrap();
    let a = picker.stage_action(ModelAction::Choose(1)).unwrap();
    page["thinking"] = json!("medium");
    page["pagination"]["snapshotId"] = json!("snapshot-after-a");
    let reply_a = admit(&mut picker, a, page.clone());
    for index in [2, 3] {
        let choice = picker.stage_action(ModelAction::Choose(index)).unwrap();
        assert!(picker.defer_if_pending(choice).is_none());
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.pending() && picker.choices_enabled());
        assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { desired: Some(index), ..original.clone() });
    }
    let mut old_epoch = reply_a.clone();
    old_epoch.connection_epoch -= 1;
    picker.owner_event(&OwnerEvent::Response(old_epoch), Some(&selection));
    assert!(picker.pending());
    picker.owner_event(&OwnerEvent::Response(reply_a.clone()), Some(&selection));
    assert!(!picker.pending());
    assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(1), desired: Some(3), confirmed: Some(reply_a.ticket), ..original.clone() });
    let c = picker.take_queued_flight().unwrap();
    assert_eq!(c.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"max"}))));
    let reply_c = admit(&mut picker, c, json!({"backendId":"backend-a", "thinking":"max"}));
    picker.owner_event(&OwnerEvent::Response(reply_a), Some(&selection));
    assert!(picker.pending());
    assert_eq!(picker.thinking_scale().unwrap().desired, Some(3));
    let confirmed = Some(reply_c.ticket);
    picker.owner_event(&OwnerEvent::Response(reply_c), Some(&selection));
    assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(3), desired: None, confirmed, ..original });
    assert!(picker.take_queued_flight().is_none() && !picker.pending());
}

#[test]
fn model_receipt_withdraws_a_queued_stop_before_model_paging_finishes() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Model });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
    let mut next = runtime_page();
    next["selected"] = next["models"][0].clone();
    next["thinkingLevels"] = json!(["off", "medium"]);
    next["pagination"]["snapshotId"] = json!("snapshot-after-model");
    next["pagination"]["runtimeModelTotal"] = json!(3);
    next["pagination"]["modelTotal"] = json!(3);
    let reply = admit(&mut picker, apply, next);
    assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
    let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued).is_none());
    assert!(picker.take_queued_flight().is_none());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    let scale = picker.thinking_scale().unwrap();
    assert_eq!(scale.levels, vec![(0, "off".into()), (2, "medium".into())]);
    assert_eq!(scale.desired, None);
    assert!(picker.take_queued_flight().is_none());
    let display = picker.display.as_ref().unwrap();
    assert!(display.loading.is_some());
    assert!(matches!(picker.opening_read(), Some(Flight::Page(2))));
    assert!(picker.stage_action(ModelAction::Choose(1)).is_err());
    assert!(picker.stage_action(ModelAction::Choose(2)).is_ok());
}

#[test]
fn already_confirmed_queued_choices_are_consumed_without_losing_paging() {
    for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
        let (mut picker, selection) = fixture(navigation);
        picker.display.as_mut().unwrap().catalog_requested = true;
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));

        let mut page = runtime_page();
        page["selected"] = page["models"][1].clone();
        page["thinking"] = json!("high");
        page["pagination"]["modelTotal"] = json!(3);
        page["pagination"]["runtimeModelTotal"] = json!(3);
        let reply = admit(&mut picker, Flight::Snapshot, page);
        let choice = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(choice).is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        let display = picker.display.as_ref().unwrap();
        assert_eq!(display.loading.as_ref().unwrap().next_offset(), Some(2));
        assert!(matches!(picker.take_admitted_flight(true, true), (Some(Flight::Page(2)), true)));

        assert!(picker.controls().unwrap().1.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

        // The fallback path must also consume a now-redundant intent when
        // a request finishes without a complete replacement page.
        let mut failed = admit(&mut picker, Flight::Page(2), Value::Null);
        failed.result = Err("fixture page failed".into());
        let choice = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(choice).is_none());
        picker.owner_event(&OwnerEvent::Response(failed), Some(&selection));
        assert!(picker.display.as_ref().unwrap().queued.is_some());
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.display.as_ref().unwrap().queued.is_none());
    }
}

#[test]
fn partial_setter_receipt_adopts_verified_levels_and_retires_the_queued_stop() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    assert!(picker.observe_runtime(Some(&selection), Some("backend-a")));
    picker.display.as_mut().unwrap().search = Some(ModelSearch { opening: picker.token, kind: ModelSearchKind::Model });
    let mut page = runtime_page();
    page["selected"] = page["models"][0].clone();
    let read = admit(&mut picker, Flight::Snapshot, page);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
    let reply = admit(&mut picker, apply, json!({"backendId":"backend-a",
        "pagination":{"snapshotId":"partial-with-new-stops", "modelOffset":0},
        "thinkingLevels":["off", "medium"], "thinking":null}));
    assert!(picker.reuse_picker(&selection, &CommandNavigation::Thinking { level: None }));
    let before = picker.thinking_scale().unwrap();
    let queued = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(queued).is_none());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(picker.take_queued_flight().is_none());
    let scale = picker.thinking_scale().unwrap();
    assert_eq!(scale.token, before.token);
    assert_ne!(scale.snapshot, before.snapshot);
    assert_eq!(scale.levels, vec![(0, "off".into()), (2, "medium".into())]);
    assert_eq!((scale.current, scale.desired), (None, None));
    let status = picker.runtime_status(&selection, Some("backend-a")).unwrap();
    assert_eq!(status.model.as_deref(), Some("p/family/one · api-a"));
    assert_eq!(status.thinking, None);
    assert!(status.can_choose_thinking);
    assert_eq!(status.slash_levels, ["off", "medium"]);
    assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

    let apply = picker.stage_action(ModelAction::Choose(2)).unwrap();
    let reply = admit(&mut picker, apply, json!({"backendId":"backend-a",
        "pagination":{"snapshotId":"partial-with-bad-stops"},
        "thinkingLevels":["high", false], "thinking":"medium"}));
    let confirmed = Some(reply.ticket);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert_eq!(picker.thinking_scale().unwrap(), ThinkingScale { current: Some(1), confirmed, ..scale });
}

#[test]
fn settled_setter_failure_does_not_retry_and_allows_an_explicit_choice() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
    let mut reply = admit(&mut picker, apply, Value::Null);
    let again = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(again).is_none());
    reply.result = Err("fixture setter failed".into());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(!picker.pending() && picker.choices_enabled());
    assert!(picker.take_queued_flight().is_none());
    assert_eq!(picker.thinking_scale().unwrap().desired, None);
    assert_eq!(picker.controls().unwrap().0, format!("选择思考等级\n{APPLY_FAILED}"));
    assert_eq!(picker.display.as_ref().unwrap().reply_error.as_deref(), Some("fixture setter failed"));
    let fresh = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert!(picker.defer_if_pending(fresh).is_some());
}

#[test]
fn failed_replacement_page_keeps_displayed_candidates_usable() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let before = picker.display.as_ref().unwrap().page.as_ref().unwrap().models.clone();
    let cards = picker.controls().unwrap().1;
    let mut replacement = runtime_page();
    replacement["models"][0]["visible"] = json!(false);
    replacement["pagination"]["modelTotal"] = json!(3);
    replacement["pagination"]["runtimeModelTotal"] = json!(3);
    let read = admit(&mut picker, Flight::Snapshot, replacement);
    assert_eq!(picker.controls().unwrap().1, cards);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    assert!(picker.choices_enabled()); // Loading and displayed snapshots differ.
    let mut failed = admit(&mut picker, Flight::Page(2), Value::Null);
    failed.result = Err("fixture transport error".into());
    assert_eq!(picker.controls().unwrap().1, cards);
    picker.owner_event(&OwnerEvent::Response(failed), Some(&selection));
    assert_eq!(picker.controls().unwrap(), (format!("选择会话模型\n{READ_FAILED}"), cards));
    assert!(picker.take_admitted_flight(true, false).0.is_none());
    assert!(picker.choices_enabled());
    assert_eq!(picker.display.as_ref().unwrap().reply_error.as_deref(), Some("fixture transport error"));
    let display = picker.display.as_ref().unwrap();
    assert_eq!(display.page.as_ref().unwrap().models, before);
    assert!(display.loading.is_none() && !display.snapshot_requested);
    assert_eq!(display.notice, READ_FAILED);
    assert!(!picker.pending());
    assert!(picker.stage_action(ModelAction::Choose(1)).is_ok());
}

#[test]
fn current_model_and_thinking_rows_cannot_stage_an_apply() {
    for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
        let (mut picker, selection) = fixture(navigation);
        let mut page = runtime_page();
        page["selected"] = page["models"][0].clone();
        let read = admit(&mut picker, Flight::Snapshot, page);
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let (_, actions) = picker.controls().unwrap();
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Current(0)));
        assert!(!actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(0)));
        assert!(picker.stage_action(ModelAction::Choose(0)).is_err());
        assert!(!picker.pending());
    }
}

#[test]
fn wrong_backend_setter_receipt_preserves_display_and_explicit_choice() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
    assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"high"}))));
    let before = picker.thinking_scale().unwrap();
    let rows = picker.controls().unwrap().1;
    let mut wrong = runtime_page();
    wrong["thinking"] = json!("high");
    wrong["backendId"] = json!("backend-b");
    let reply = admit(&mut picker, apply, wrong);
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(!picker.pending());
    assert_eq!(picker.display.as_ref().unwrap().notice, APPLY_FAILED);
    assert_eq!(picker.controls().unwrap(), (format!("选择思考等级\n{APPLY_FAILED}"), rows));
    assert_eq!(picker.thinking_scale().unwrap(), before);
    assert!(picker.choices_enabled());
    assert!(picker.stage_action(ModelAction::Choose(1)).is_ok());
}

#[test]
fn explicit_draft_start_retires_old_read_and_preserves_the_wire_target() {
    for navigation in [CommandNavigation::Model { provider_id: None }, CommandNavigation::Thinking { level: None }] {
        let thinking = matches!(navigation, CommandNavigation::Thinking { .. });
        let (mut picker, mut selection) = fixture(navigation);
        selection.target.session_path = None;
        selection.target.session_id = None;
        let display = picker.display.as_mut().unwrap();
        display.selection = selection.clone();
        picker.wire.set_scope(picker_scope(8, &selection));
        let cold = admit(&mut picker, Flight::Snapshot, runtime_page());
        assert!(picker.observe_runtime(Some(&selection), Some("backend-a")));
        assert!(picker.pending());
        picker.owner_event(&OwnerEvent::Response(cold), Some(&selection));
        assert!(!picker.pending());
        assert!(picker.display.as_ref().unwrap().snapshot_requested);
        assert!(picker.stage_action(ModelAction::Choose(1)).is_err());

        let mut page = runtime_page();
        page["selected"] = page["models"][0].clone();
        if thinking { page["thinking"] = Value::Null; }
        let snapshot = admit(&mut picker, Flight::Snapshot, page.clone());
        assert_eq!(snapshot.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
        picker.owner_event(&OwnerEvent::Response(snapshot), Some(&selection));
        let status = picker.runtime_status(&selection, Some("backend-a")).unwrap();
        assert!(status.can_choose_thinking);
        assert_eq!(status.model.as_deref(), Some("p/family/one · api-a"));
        assert_eq!(status.thinking.as_deref(), if thinking { None } else { Some("off") });
        assert!(!picker.show_model(&selection));
        if !thinking {
            let (_, actions) = picker.controls().unwrap();
            assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(0)));
            assert!(!actions.iter().any(|(_, action, _)| matches!(action, ModelAction::Current(_))));
            picker.act(&selection, picker.token, ModelAction::Choose(0)).unwrap();
            assert!(picker.show_model(&selection) && !picker.pending());
        }
        let apply = picker.stage_action(ModelAction::Choose(1)).unwrap();
        let wanted = if thinking {
            page["thinking"] = json!("high");
            ("setThinking", json!({"backendId":"backend-a", "level":"high"}))
        } else {
            page["selected"] = page["models"][1].clone();
            ("setModel", json!({"backendId":"backend-a", "provider":"q", "id":"two", "transport":"api-b"}))
        };
        assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(wanted));
        let receipt = admit(&mut picker, apply, page);
        assert_eq!(receipt.result.as_ref().unwrap()["target"], selection.target.wire(selection.revision));
        picker.owner_event(&OwnerEvent::Response(receipt), Some(&selection));
        let (title, actions) = picker.controls().unwrap();
        assert_eq!(title, if thinking { "选择思考等级" } else { "选择会话模型" });
        assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Current(1)));
    }
}

#[test]
fn allocation_does_not_turn_an_old_cold_reply_into_runtime_confirmation() {
    let (mut picker, bound) = fixture(CommandNavigation::Model { provider_id: None });
    let mut original = bound.clone();
    original.target = ConversationTarget::new_session(bound.target.cwd.clone());
    picker.display.as_mut().unwrap().selection = original.clone();
    picker.wire.set_scope(picker_scope(8, &original));
    let cold = json!({"availability":"unavailable", "backendId":null, "models":[],
        "thinkingLevels":[], "selected":null, "thinking":null,
        "catalogAvailability":"available", "catalog":{"source":"fixed-sdk-builtin-and-models-json",
            "models":[{"provider":"p", "id":"family/one", "transport":"api-a", "visible":true}]},
        "pagination":{"snapshotId":"cold", "provider":null, "providerOffset":0, "modelOffset":0,
            "modelTotal":1, "runtimeModelTotal":0, "catalogModelTotal":1, "subagentModelTotal":0, "pageSize":2}});
    let reply = admit(&mut picker, Flight::Snapshot, cold);
    assert!(picker.handoff_selection(&original, &bound, "backend-a", Some("backend-a")));
    assert_eq!(picker.wire.scope(), &picker_scope(8, &original));
    picker.owner_event(&OwnerEvent::Response(reply), Some(&bound));
    assert_eq!(picker.wire.scope(), &picker_scope(8, &bound));
    assert!(picker.runtime_status(&bound, Some("backend-a")).is_none());
    assert!(!picker.choices_enabled());
    assert!(!picker.take_applied_parameter(&bound));
    assert!(picker.controls().unwrap().1.iter().any(|(_, action, label)|
        matches!(action, ModelAction::Choose(_)) && label.starts_with("family/one\0")));
    assert!(matches!(picker.opening_read(), Some(Flight::Snapshot)));
}

#[test]
fn cold_catalog_pages_render_only_explicitly_visible_read_only_cards() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    // Raw catalog metadata has no visibility flag; the host decorates the wire rows.
    let catalog_row = |provider: &str, id: &str, name: &str| json!({
        "provider":provider, "id":id, "name":name, "transport":"api", "api":"api",
        "reasoning":false, "contextWindow":32768, "maxTokens":4096,
        "cost":{"input":0, "output":0, "cacheRead":0, "cacheWrite":0}
    });
    let mut disabled = catalog_row("disabled", "two", "Disabled Catalog Model");
    disabled["visible"] = json!(false);
    let mut cold = json!({
        "availability":"unavailable", "backendId":null, "models":[],
        "thinkingLevels":[], "selected":null, "thinking":null,
        "catalogAvailability":"available", "catalog":{
            "source":"fixed-sdk-builtin-and-models-json",
            "providers":[{"id":"legacy", "name":"Legacy Provider", "configured":"unknown"},
                {"id":"disabled", "name":"Disabled Provider", "configured":"unknown"}],
            "models":[catalog_row("legacy", "one", "Unmarked Catalog Model"), disabled]
        },
        "providersAvailability":"available", "providers":[
            {"id":"legacy", "name":"Legacy Provider", "configured":"unknown", "visible":true},
            {"id":"disabled", "name":"Disabled Provider", "configured":"unknown", "visible":false}
        ],
        "subagentModelsAvailability":"available", "subagentModels":[
            {"provider":"legacy", "id":"one"}, {"provider":"disabled", "id":"two"}
        ],
        "subagents":null, "authentication":"unsupported",
        "pagination":{"snapshotId":"cold-a", "provider":null, "providerOffset":0, "providerTotal":3,
            "modelOffset":0, "modelTotal":3, "runtimeModelTotal":0, "catalogModelTotal":3,
            "subagentModelTotal":3, "pageSize":2}
    });
    let read = admit(&mut picker, Flight::Snapshot, cold.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let (_, actions) = picker.controls().unwrap();
    assert_eq!(actions.iter().map(|(_, action, _)| *action).collect::<Vec<_>>(),
        [ModelAction::Close, ModelAction::Refresh]);
    // Even an entirely hidden prefix advances by the original wire stride.
    let (Some(tail @ Flight::Page(2)), false) = picker.take_admitted_flight(true, true) else { panic!("expected a read-only catalog continuation") };
    cold["pagination"]["modelOffset"] = json!(2);
    let mut enabled = catalog_row("enabled", "three", "Enabled Catalog Model");
    enabled["visible"] = json!(true);
    cold["catalog"]["models"] = json!([enabled]);
    cold["subagentModels"] = json!([{"provider":"enabled", "id":"three"}]);
    let read = admit(&mut picker, tail, cold);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let (text, actions) = picker.controls().unwrap();
    assert!(text.ends_with(CATALOG_ONLY));
    assert!(actions.iter().all(|(_, action, _)| !matches!(action, ModelAction::Current(_))));
    // Composer search consumes these projected labels.
    let matches: Vec<_> = actions.iter().filter(|(_, _, label)| label.to_lowercase().contains("catalog model")).collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].1, ModelAction::Choose(2));
    assert!(matches[0].2.starts_with("Enabled Catalog Model\0"));
    assert!(!picker.choices_enabled());
    assert!(picker.stage_action(ModelAction::Choose(2)).is_err());
    assert!(matches!(picker.take_admitted_flight(true, true), (None, false)));
    assert!(picker.runtime_status(&selection, None).is_none());
}

#[test]
fn a_withdrawn_model_keeps_its_index_but_never_produces_a_card() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let mut next = runtime_page();
    next["models"] = json!([next["models"][1].clone()]);
    next["pagination"]["runtimeModelTotal"] = json!(1);
    next["pagination"]["modelTotal"] = json!(1);
    let read = admit(&mut picker, Flight::Snapshot, next);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let (text, actions) = picker.controls().unwrap();
    assert!(!text.contains("family/one"));
    assert!(!actions.iter().any(|(_, _, label)| label.contains("family/one")));
    assert!(actions.iter().any(|(_, action, _)| *action == ModelAction::Choose(1)));
}

#[test]
fn browse_uses_latest_visibility_and_spaced_sdk_names_for_card_search() {
    let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let mut next = runtime_page();
    next["models"][0]["visible"] = json!(false);
    next["models"][0]["name"] = json!("Hidden Real SDK name");
    next["models"][1]["name"] = json!("Real SDK name");
    let read = admit(&mut picker, Flight::Snapshot, next);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let (text, actions) = picker.controls().unwrap();
    assert_eq!(text, "选择会话模型");
    assert!(actions.iter().all(|(_, action, _)| *action != ModelAction::Choose(0)));
    // Composer search consumes these projected labels.
    let matches: Vec<_> = actions.iter().filter(|(_, _, label)| label.to_lowercase().contains("real sdk name")).collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].1, ModelAction::Choose(1));
    assert!(matches[0].2.starts_with("Real SDK name\0"));
}

#[test]
fn thinking_scale_tracks_distinct_runtime_stops_without_renumbering_actions() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let before = picker.thinking_scale().unwrap();
    let mut next = runtime_page();
    next["pagination"]["snapshotId"] = json!("snapshot-b");
    next["thinkingLevels"] = json!(["off", "off", "high"]);
    let read = admit(&mut picker, Flight::Snapshot, next.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    assert_eq!(picker.thinking_scale().unwrap(), before);
    // The scale has distinct stops; slash commands require one exact match.
    assert_eq!(picker.runtime_status(&selection, Some("backend-a")).unwrap().slash_levels, ["high"]);

    next["thinkingLevels"] = json!(["high", "off"]);
    let read = admit(&mut picker, Flight::Snapshot, next.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let reordered = picker.thinking_scale().unwrap();
    assert_eq!(reordered.token, before.token);
    assert_ne!(reordered.snapshot, before.snapshot);
    assert_eq!(reordered.levels, vec![(1, "high".into()), (0, "off".into())]);
    assert_eq!(reordered.current, Some(1));

    next["pagination"]["snapshotId"] = json!("snapshot-c");
    next["thinkingLevels"] = json!(["high", "max", "max"]);
    let read = admit(&mut picker, Flight::Snapshot, next.clone());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let scale = picker.thinking_scale().unwrap();
    assert_eq!(scale.levels, vec![(1, "high".into()), (2, "max".into())]);
    assert_eq!(scale.current, None);
    let apply = picker.stage_action(ModelAction::Choose(scale.levels[1].0)).unwrap();
    assert_eq!(apply.request(picker.display.as_ref().unwrap()), Some(("setThinking", json!({"backendId":"backend-a", "level":"max"}))));

    next["thinkingLevels"] = json!([]);
    let read = admit(&mut picker, Flight::Snapshot, next);
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    assert!(picker.thinking_scale().is_none());
}

#[test]
fn provider_names_decorate_session_models_without_accepting_provider_cursors() {
    let mut page = runtime_page();
    page["providersAvailability"] = json!("available");
    page["pagination"]["providerTotal"] = json!(1);
    page["providers"] = json!([{"id":"p", "name":"Provider P", "configured":"unknown", "visible":true}]);
    let before = Model::parse(&page["models"][0]).unwrap();
    page["models"][0]["name"] = json!("Model One");
    let parsed = Page::parse(&page).unwrap();
    assert_eq!(parsed.model_label(&parsed.models[0]), "Model One\0p/family/one · api-a Provider P");
    assert_eq!(parsed.models[0], before, "display names are excluded from exact identity");
    page["pagination"]["providerOffset"] = json!(2);
    assert!(Page::parse(&page).is_none());
}

#[test]
fn owner_fault_drops_unsent_choice_but_keeps_actual_pending() {
    let (mut picker, selection) = fixture(CommandNavigation::Thinking { level: None });
    let read = admit(&mut picker, Flight::Snapshot, runtime_page());
    picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
    let first = picker.stage_action(ModelAction::Choose(1)).unwrap();
    let reply = admit(&mut picker, first, json!({"backendId":"backend-a", "thinking":"high"}));
    let next = picker.stage_action(ModelAction::Choose(0)).unwrap();
    assert!(picker.defer_if_pending(next).is_none());
    picker.owner_event(&OwnerEvent::Fault { epoch: 8, code: "fixture fault" }, Some(&selection));
    assert!(picker.pending() && picker.thinking_scale().is_none());
    picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
    assert!(!picker.pending() && picker.take_queued_flight().is_none());
}

#[test]
fn picker_retirement_drops_the_unsent_choice_but_keeps_the_actual_flight() {
    for retire in ["hidden", "route", "backend"] {
        let (mut picker, selection) = fixture(CommandNavigation::Model { provider_id: None });
        let read = admit(&mut picker, Flight::Snapshot, runtime_page());
        assert!(picker.pending() && !picker.apply_pending());
        picker.owner_event(&OwnerEvent::Response(read), Some(&selection));
        let apply = picker.stage_action(ModelAction::Choose(0)).unwrap();
        let mut payload = runtime_page();
        payload["selected"] = payload["models"][0].clone();
        let reply = admit(&mut picker, apply, payload);
        let next = picker.stage_action(ModelAction::Choose(1)).unwrap();
        assert!(picker.defer_if_pending(next).is_none());
        match retire {
            "hidden" => picker.retire_display(),
            "route" => {
                let mut stale = reply.clone();
                stale.connection_epoch -= 1;
                let mut other = selection.clone();
                other.route = "route-b".into();
                picker.owner_event(&OwnerEvent::Response(stale), Some(&other));
            }
            "backend" => { assert!(picker.observe_runtime(Some(&selection), Some("backend-b"))); }
            _ => unreachable!(),
        }
        assert!(picker.pending() && picker.apply_pending());
        assert!(!picker.choices_enabled());
        picker.open_display(&selection, CommandNavigation::Thinking { level: None }).unwrap();
        assert!(picker.search().is_some() && picker.pending() && picker.opening_read().is_none());
        picker.owner_event(&OwnerEvent::Response(reply), Some(&selection));
        assert!(!picker.pending() && !picker.apply_pending() && !picker.choices_enabled());
        assert!(picker.take_queued_flight().is_none());
        assert!(picker.opening_read().is_some());
    }
}
