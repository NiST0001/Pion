use super::*;
use crate::conversation_state::ConversationTarget;
use serde_json::json;

#[test]
fn task_status_marks_are_distinct_and_share_a_larger_face() {
    let states = ["pending", "in_progress", "completed", "waiting", "blocked", "cancelled", "deleted"];
    assert!(icons::SIZE >= 24.);
    let marks: Vec<_> = states.iter().map(|state| icons::strokes(state)).collect();
    for (i, paths) in marks.iter().enumerate() {
        assert!(paths.iter().all(|path| path.len() >= 2));
        assert!(paths.iter().flatten().flatten().all(|v| (3. ..=21.).contains(v)));
        for previous in &marks[..i] { assert_ne!(paths, previous, "{}", states[i]); }
    }
}

#[test]
fn dependencies_and_pauses_survive_projection_without_inflating_progress() {
    let rows = tasks(&json!([
        {"id":1,"title":"接口","status":"completed"},
        {"id":2,"title":"发布","status":"waiting","reason":"等待授权"},
        {"id":3,"title":"回访","status":"blocked","blockedBy":[1,2],"reason":"等待发布"},
        {"id":4,"title":"旧入口","status":"cancelled"},
        {"id":5,"title":"重复项","status":"deleted"}
    ])).unwrap();
    assert_eq!(rows[2].label(), "#3  回访");
    assert_eq!(rows[2].reason.as_deref(), Some("等待发布"));
    let deps = &rows[2].dependencies;
    assert_eq!(deps.iter().map(|d| (d.id.as_str(), d.state.as_deref())).collect::<Vec<_>>(),
        [("1", Some("completed")), ("2", Some("waiting"))]);
    assert_eq!(rows[2].accessibility_label(), "受阻，#3  回访，等待发布，依赖 #1（已完成）、#2（等待确认）");
    assert!(rows[0].dependency_row(NativePalette::Contrast).is_none());
    let p = dock::Progress::count(&rows);
    assert!(p.open());
    assert_eq!(p.label(), "已完成 1 / 3 · 已取消 1 项");
    let cancelled = dock::Progress::count(&rows[3..]);
    assert!(!cancelled.open());
    assert_eq!(cancelled.label(), "已取消 1 项");
    assert!(!dock::Progress::count(&[rows[0].clone(), rows[3].clone()]).open());
}

#[test]
fn dependency_marks_follow_the_current_snapshot_and_leave_unknown_ids_unmarked() {
    for state in ["pending", "in_progress", "completed", "cancelled", "deleted"] {
        let rows = tasks(&json!([
            {"id":3, "title":"发布", "status":"pending", "blockedBy":[2,8]},
            {"id":2, "title":"构建", "status":state}
        ])).unwrap();
        assert_eq!(rows[0].dependencies[0].state.as_deref(), Some(state));
        assert_eq!(rows[0].dependencies[1].state, None);
        assert_eq!(rows[0].accessibility_label(), format!("待处理，#3  发布，依赖 #2（{}）、#8", task_status(state)));
        assert_eq!(rows[0].label(), "#3  发布");
    }
}

#[test]
fn complete_snapshots_keep_all_tasks_runs_and_tools() {
    let title = "任务".repeat(4097);
    let mut items = vec![json!({"status":"pending", "title":"x"}); 4097];
    items[4096]["title"] = json!(title);
    let projected = tasks(&Value::Array(items)).unwrap();
    assert_eq!(projected.len(), 4097);
    assert_eq!(projected[4096].title, title);

    let tool = json!({"name":"read", "state":"completed"});
    let run = json!({"id":"run", "state":"completed", "tools":vec![tool; 201]});
    let projected = runs(&Value::Array(vec![run; 51])).unwrap();
    assert_eq!(projected.len(), 51);
    assert_eq!(projected[50].tools.len(), 201);
}

#[cfg(target_os = "linux")]
#[test]
fn dock_cards_wrap_and_expand_in_place_without_changing_the_snapshot() {
    use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
        WindowBounds, WindowOptions, bounds, point, size};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(dock::CardLayout::default());
        #[derive(Default)]
        struct MenuFace(Cell<Option<gpui::Bounds<gpui::Pixels>>>);
        impl gpui::Global for MenuFace {}
        cx.set_global(MenuFace::default());
        cx.set_global(panel_style::PanelGlass {
            picker: |_, _, _| None,
            regular: |_, _| div().absolute().into_any_element(),
            selection: |_, _| div().absolute().into_any_element(),
            menu: |_, _, radius| {
                assert_eq!(radius, 16.);
                Some(gpui::canvas(|bounds, _, cx| cx.global::<MenuFace>().0.set(Some(bounds)), |_, _, _, _| {})
                    .absolute().inset_0().size_full().into_any_element())
            },
            menu_item: |_, _| div().absolute().into_any_element(),
        });
        for width in [960., 330.] {
            let mut view = None;
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(900.))))),
                ..Default::default()
            }, |window, cx| {
                let panel = cx.new(|cx| RustTasksPanel::new(Rc::new(Cell::new(0)), window, cx));
                panel.update(cx, |panel, cx| {
                    panel.dock = true;
                    panel.transport.set_scope(BusinessScope { target: Some(ConversationTarget {
                        cwd: "/p".into(), session_path: Some("/p/a.jsonl".into()), session_id: Some("a".into()),
                    }), epoch: 7, selection: 3, active: true });
                    panel.display.scope = Some(json!({"backendId":"test-backend"}));
                    panel.display.task_unknown = false;
                    panel.display.tasks = tasks(&json!([
                        {"status":"deleted","title":"移除"},
                        {"id":1,"status":"in_progress","title":"检查较长的任务标题在窄分栏里是否会换行", "activeForm":"正在检查",
                            "description":"展开查看完整的任务说明。".repeat(5)},
                        {"id":2,"status":"completed","title":"完成第一步"},
                        {"id":3,"status":"blocked","title":"后续任务","reason":"等待前置操作","blockedBy":[1,2,4,5,6,7,8,9]}
                    ]));
                    cx.notify();
                });
                view = Some(panel.clone());
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let rows = cx.global::<dock::CardLayout>().0.take();
                assert_eq!(rows.len(), 3);
                assert!(rows.iter().all(|r| r.right() <= px(width) && r.size.height >= px(48.)), "{rows:?}");
                let position = rows[0].center();
                for open in [true, false] {
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let panel = view.as_ref().unwrap().read(cx);
                    assert_eq!(panel.selection == Some(Selection::Live(1)), open);
                    assert!(panel.pending.is_none());
                    let next = cx.global::<dock::CardLayout>().0.take();
                    assert_eq!(next[0].size.height > rows[0].size.height, open);
                    assert!(next[1].top() > next[0].bottom());
                }
                let panel = view.as_ref().unwrap();
                panel.update(cx, |panel, cx| panel.open_menu(None, position, window, cx));
                window.refresh();
                window.draw(cx).clear(cx);
                let single = cx.global::<MenuFace>().0.take().unwrap();
                assert_eq!(single.size.width, px(192.));
                assert!(single.right() <= px(width));
                let position_new = single.center();
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position: position_new, click_count: 1, ..Default::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position: position_new, click_count: 1, ..Default::default()
                }), cx);
                panel.update(cx, |panel, cx| {
                    let form = panel.form.as_ref().expect("right-click add opens the editor");
                    form.subject.update(cx, |input, cx| input.set_value("  手动新增  ", window, cx));
                    panel.task_command("save", None, window, cx);
                    let (ticket, _, read) = panel.pending.as_ref().unwrap();
                    assert_eq!(read.operation(), "edit");
                    assert_eq!(read.args(panel.display.scope.as_ref(), 3).unwrap(), json!({
                        "backendId":"test-backend", "change":{"action":"create","subject":"手动新增","description":""}
                    }));
                    panel.receive(&Response { connection_epoch: 7, ticket: *ticket, id: *ticket,
                        method: crate::agent_wire::AgentMethod::BusinessRequest,
                        result: Ok(json!({"payload":{"status":"applied"}})) }, cx);
                    assert!(panel.form.is_none());
                    let Some((ticket, _, Read::Snapshot)) = panel.pending else { panic!("missing refresh") };
                    let payload = json!({
                        "scope":{"cwd":"/p","sessionPath":"/p/a.jsonl","sessionId":"a","backendId":"test-backend","revision":2},
                        "runs":[],"runsState":"available","taskState":"available","tasks":[
                            {"status":"deleted","title":"移除"},
                            {"id":1,"status":"in_progress","title":"原任务","description":"展开查看完整的任务说明。"},
                            {"id":2,"status":"completed","title":"完成第一步"},
                            {"id":3,"status":"blocked","title":"后续任务"},
                            {"id":4,"status":"pending","title":"手动新增"}
                        ]
                    });
                    panel.receive(&Response { connection_epoch: 7, ticket, id: ticket,
                        method: crate::agent_wire::AgentMethod::BusinessRequest, result: Ok(json!({"payload":payload})) }, cx);
                    assert_eq!(panel.display.tasks.as_ref().unwrap().last().unwrap().title, "手动新增");
                });
                window.refresh();
                window.draw(cx).clear(cx);
                assert!(cx.global::<MenuFace>().0.take().is_none());
                let position = cx.global::<dock::CardLayout>().0.take().first().unwrap().center();
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right, position, click_count: 1, ..Default::default()
                }), cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let actions = cx.global::<MenuFace>().0.take().unwrap();
                assert_eq!(actions.size.width, single.size.width);
                assert!(actions.size.height > single.size.height && actions.right() <= px(width));
                view.as_ref().unwrap().update(cx, |panel, cx| {
                    assert_eq!(panel.menu.as_ref().unwrap().id, Some(1));
                    panel.task_command("update", Some(1), window, cx);
                    assert!(panel.form.is_some());
                    panel.task_command("save", Some(1), window, cx);
                    let (_, _, read) = panel.pending.as_ref().unwrap();
                    let args = read.args(panel.display.scope.as_ref(), 3).unwrap();
                    assert_eq!(args["backendId"], "test-backend");
                    assert_eq!(args["change"]["id"], 1);
                    assert_eq!(args["change"]["action"], "update");
                    let reply = |ticket, result| Response { connection_epoch: 7, ticket, id: ticket,
                        method: crate::agent_wire::AgentMethod::BusinessRequest, result };
                    let ticket = panel.pending.as_ref().unwrap().0;
                    panel.receive(&reply(ticket, Err("failed".into())), cx);
                    assert!(panel.form.is_some() && panel.notice.is_some());
                    panel.task_command("save", Some(1), window, cx);
                    let ticket = panel.pending.as_ref().unwrap().0;
                    panel.receive(&reply(ticket, Ok(json!({"payload":{"status":"applied"}}))), cx);
                    assert!(panel.form.is_none());
                    assert!(matches!(panel.pending, Some((_, _, Read::Snapshot))));
                    assert_eq!(panel.display.tasks.as_ref().unwrap()[1].state, "in_progress");
                    let initial = panel.pending.as_ref().unwrap().0;
                    panel.refresh_dock(cx);
                    panel.refresh_dock(cx);
                    assert_eq!(panel.pending.as_ref().unwrap().0, initial);
                    panel.receive(&reply(initial, Ok(json!({"payload":{"status":"persisted-display"}}))), cx);
                    assert!(matches!(panel.pending, Some((id, _, Read::Snapshot)) if id > initial));
                    assert!(!panel.snapshot_queued);
                    assert_eq!(panel.display.tasks.as_ref().unwrap()[1].state, "in_progress");
                });
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[cfg(target_os = "linux")]
#[test]
fn task_cards_keep_pixel_scroll_and_retire_wheel_motion_on_input_or_hide() {
    use gpui::{AnyWindowHandle, PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, bounds, point, size};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(520.), px(320.))))),
            ..Default::default()
        }, |window, cx| cx.new(|cx| {
            let mut panel = RustTasksPanel::new(Rc::new(Cell::new(0)), window, cx);
            panel.dock = true;
            panel.transport.set_scope(BusinessScope { target: Some(ConversationTarget::new_session("/p".into())),
                epoch: 1, selection: 1, active: true });
            panel.display.task_unknown = false;
            panel.display.tasks = tasks(&Value::Array((1..=12).map(|id|
                json!({"id":id,"title":format!("任务 {id}"),"status":"pending"})).collect()));
            panel
        })).unwrap();
        AnyWindowHandle::from(win).update(cx, |view, window, cx| {
            let panel = view.downcast::<RustTasksPanel>().unwrap();
            let scroll = panel.read(cx).tree_scroll.clone();
            window.draw(cx).clear(cx);
            let handle = scroll.native();
            let position = handle.bounds().center();
            let wheel = ScrollEvent { position, delta: ScrollDelta::Lines(point(0., -3.)), ..Default::default() };
            assert!(scroll.host_wheel(&wheel, window));
            assert_eq!(handle.offset().y, px(0.));
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                position, delta: ScrollDelta::Pixels(point(px(0.), px(-28.))), ..Default::default()
            }), cx);
            assert_eq!(handle.offset().y, px(-28.));
            assert_eq!(scroll.advance_host(true), (false, false));
            for (reduced, palette) in [(true, NativePalette::default()), (false, NativePalette::Contrast), (false, NativePalette::default())] {
                cx.set_reduce_motion(reduced);
                panel.update(cx, |panel, cx| panel.set_palette(palette, cx));
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(scroll.host_wheel(&wheel, window), !reduced && palette != NativePalette::Contrast);
            }
            panel.update(cx, |panel, cx| {
                let scope = BusinessScope { active: false, ..panel.transport.scope().clone() };
                panel.set_presentation(scope, true, cx);
            });
            assert_eq!(scroll.advance_host(true), (false, false));
            assert_eq!(handle.offset().y, px(-28.));
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

// These regressions drive the retained data without opening a GPUI window.
#[test]
fn snapshot_and_child_list_reject_foreign_owner_and_preserve_deadline() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[]})));
    let mut list = json!({"scope":source, "readOnly":true, "revision":1, "sessions":[{"backendId":"b", "cwd":"/p", "parentSessionPath":null, "parentSessionId":null, "id":"c", "name":"n", "status":"completed", "revision":1, "runtimeId":"r", "parentToolCallId":"t", "truncated":false, "retentionRemainingMs":1000}]});
    let start = Instant::now();
    assert!(state.child_list(&scope, &list, start));
    let deadline = state.children[0].deadline;
    list["revision"] = json!(2);
    assert!(state.child_list(&scope, &list, start + Duration::from_millis(500)));
    assert_eq!(state.children[0].deadline, deadline);
    let foreign = BusinessScope {
        selection: 3,
        ..scope.clone()
    };
    assert!(!state.child_list(&foreign, &list, start));
    list["sessions"][0]["runtimeId"] = json!("other");
    assert!(!state.child_list(&scope, &list, start));
    assert_eq!(state.children[0].runtime, "r");
}

#[test]
fn display_tasks_accept_explicit_clear_and_preserve_complete_status() {
    assert!(tasks(&json!([])).unwrap().is_empty());
    let parsed = tasks(&json!([
        {"title":"pending", "status":"pending"},
        {"title":"done", "status":"completed"}
    ]))
    .unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[1].state, "completed");
    assert!(tasks(&json!([{"title":"unknown", "status":"invented"}])).is_none());
    assert!(tasks(&Value::Null).is_none());
}

#[test]
fn run_usage_unknown_is_preserved() {
    let parsed = runs(&json!([{"id":"run", "state":"completed", "usage":{}, "tools":[]}])).unwrap();
    assert_eq!(parsed[0].total, None);
    assert_eq!(runs(&json!([])).unwrap().len(), 0);
    assert!(runs(&Value::Null).is_none());
}

#[test]
fn run_detail_updates_only_the_matching_selection_and_run() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1, selection: 2, active: true,
    };
    let source = json!({"cwd":"/p", "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({
        "scope":source, "taskState":"unavailable", "runsState":"available",
        "runs":[{"id":"r", "state":"running", "tools":[]}]
    })));
    let detail = json!({"scope":source, "run":{
        "id":"r", "state":"completed", "usage":{"total":17}, "tools":[{"name":"read", "state":"done"}]
    }});
    let other = BusinessScope { selection: 3, ..scope.clone() };
    assert!(!state.run_detail(&other, &detail));
    assert_eq!(state.runs[0].state, "running");
    assert!(state.run_detail(&scope, &detail));
    assert_eq!(state.runs[0].total, Some(17));
    assert_eq!(state.runs[0].tools[0].name, "read");
    let mut unknown = detail;
    unknown["run"]["id"] = json!("other");
    assert!(!state.run_detail(&scope, &unknown));
    assert_eq!(state.runs.len(), 1);
}

#[test]
fn only_accepted_live_snapshot_marks_empty_data_unavailable() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let snapshot = json!({
        "scope": {"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1},
        "taskState":"unavailable", "runsState":"unavailable", "runs":[]
    });
    let mut state = TaskState::default();
    assert_eq!((state.live_task_note(), state.run_window_note()), (None, None));

    assert!(state.snapshot(&scope, &snapshot));
    assert_eq!(state.live_task_note(), Some("任务数据不可用"));
    assert_eq!(state.run_window_note(), Some("运行数据不可用"));

    state.suspend_live();
    assert_eq!((state.live_task_note(), state.run_window_note()), (None, None));
}

#[test]
fn history_snapshot_never_replaces_live_tasks_or_enables_live_details() {
    let mut target = ConversationTarget::new_session("/p".into());
    target.session_path = Some("/s".into());
    target.session_id = Some("s".into());
    let scope = BusinessScope {
        target: Some(target),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":"/s", "sessionId":"s", "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[{"title":"live","status":"in_progress"}]})));
    let receipt = json!({"status":"persisted-display", "taskState":"unavailable", "runsState":"unavailable", "childrenState":"unavailable", "persistedDisplay":{
        "status":"persisted-display", "target":{"cwd":"/p", "sessionPath":"/s", "sessionId":"s", "selectionRevision":2},
        "sourceRevision":format!("nh1:{}", "a".repeat(64)), "leafId":"leaf", "tasks":[{"title":"archive", "status":"completed", "description":"recorded detail"}]
    }});
    assert!(state.persisted_snapshot(&scope, &receipt));
    assert!(state.task_unknown && state.runs_unknown);
    assert_eq!(state.live_task_note(), Some("既有快照"));
    assert_eq!(state.run_window_note(), None);
    let live = &state.tasks.as_ref().unwrap()[0];
    assert_eq!(live.title, "live");
    assert_eq!(task_status(&live.state), "进行中");
    let (revision, leaf) = state.persisted_receipt.as_ref().unwrap();
    assert_eq!(Some(revision.as_str()), receipt["persistedDisplay"]["sourceRevision"].as_str());
    assert_eq!(leaf.as_deref(), Some("leaf"));
    assert_eq!(
        state.persisted_tasks.as_ref().unwrap()[0]
            .description
            .as_deref(),
        Some("recorded detail")
    );
    assert!(Read::Run("r".into()).args(state.scope.as_ref(), scope.selection).is_none());
    let next = json!({"scope":source, "runs":[], "runsState":"unavailable", "taskState":"available", "tasks":[]});
    assert!(state.snapshot(&scope, &next));
    assert_eq!(state.live_task_note(), None);
    assert_eq!(state.run_window_note(), Some("运行数据不可用"));
    assert!(state.tasks.as_ref().unwrap().is_empty());
    assert_eq!(state.persisted_tasks.as_ref().unwrap()[0].title, "archive");
}

#[test]
fn child_detail_requires_exact_read_only_source_and_nonrenewed_deadline() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1});
    let snapshot = json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[]});
    let summary = json!({"backendId":"b", "cwd":"/p", "parentSessionPath":null, "parentSessionId":null, "id":"c", "name":"n", "status":"completed", "revision":1, "runtimeId":"r", "parentToolCallId":"t", "truncated":false, "retentionRemainingMs":1000});
    let list = json!({"scope":source, "readOnly":true, "revision":1, "sessions":[summary]});
    let start = Instant::now();
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &snapshot));
    assert!(state.child_list(&scope, &list, start));
    state.suspend_live();
    assert!(state.snapshot(&scope, &snapshot));
    assert!(state.child_list(&scope, &list, start + Duration::from_millis(500)));
    let requested = state.children[0].clone();
    assert_eq!(
        Read::Child(requested.clone()).args(state.scope.as_ref(), scope.selection),
        Some(json!({"id":"c", "backendId":"b", "revision":1}))
    );
    let mut detail = json!({"scope":source, "readOnly":true, "session":summary});
    detail["session"]["rows"] = json!([{"id":"1", "kind":"tool", "text":"[link](https://example.test)", "toolName":"read", "state":"completed"}]);
    let projection = state
        .child_detail(&scope, &detail, &requested, start)
        .unwrap();
    assert_eq!(projection.rows[0].text, "[link](https://example.test)");
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start + Duration::from_secs(1))
            .is_none()
    );
    detail["session"]["parentToolCallId"] = json!("foreign");
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start)
            .is_none()
    );
    detail["session"]["parentToolCallId"] = json!("t");
    detail["readOnly"] = json!(false);
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start)
            .is_none()
    );
}
