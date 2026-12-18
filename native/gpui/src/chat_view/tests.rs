use super::*;
#[cfg(target_os = "linux")]
use super::native_markdown_blocks::OwnedBlocks;

#[test]
fn empty_transcript_keeps_results_and_omits_routine_load_copy() {
    let mut backend = BackendChat::default();
    assert!(backend.notice().is_none());
    backend.history = BackendHistory::Loading;
    assert!(backend.notice().is_none());
    backend.history = BackendHistory::Ready;
    assert_eq!(backend.notice().unwrap().0, SharedString::from("暂无可显示的消息"));
    backend.history = BackendHistory::Error("读取中断".into());
    assert_eq!(backend.notice().unwrap().0, SharedString::from("读取对话失败：读取中断"));
}

#[test]
fn session_control_requests_use_the_rendered_selection_and_capability() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    let controls = SessionControls { revision: 7, can_model: true, ..SessionControls::default() };
    assert!(!chat.set_session_controls("b", controls.clone()));
    assert!(chat.set_session_controls("a", controls.clone()));
    assert!(!chat.set_session_controls("a", controls.clone()));
    let first = chat.session_generation[SessionControl::Model.index()];
    assert_eq!(chat.session_request(SessionControl::Model, first), Some(SessionControlRequest {
        route: "a".to_owned(), control: SessionControl::Model, mode: None, yolo: None, subagents: None, revision: 7,
    }));
    assert!(chat.session_request(SessionControl::Plan, first).is_none());
    assert!(chat.set_session_controls("a", SessionControls { revision: 8, ..controls.clone() }));
    assert!(chat.session_request(SessionControl::Model, first).is_none());
    let second = chat.session_generation[SessionControl::Model.index()];
    chat.set_route(true, "a");
    assert!(!chat.set_session_controls("a", controls.clone()));
    chat.set_route(false, "a");
    assert!(chat.session_request(SessionControl::Model, second).is_none());
    assert!(chat.set_session_controls("a", controls));
    assert!(chat.session_request(SessionControl::Model, first).is_none());
}

#[test]
fn run_indicator_tracks_the_current_session_even_without_lamps() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    chat.use_backend();
    chat.set_quiet_status(true);
    chat.set_ui_lights_enabled(false);
    chat.set_session_controls("a", SessionControls::default());
    assert_eq!(chat.run_indicator(), Some(false));
    chat.set_backend_status("a", "", true);
    assert_eq!(chat.run_indicator(), Some(true));
    chat.set_route(false, "b");
    assert_eq!(chat.run_indicator(), None);
    chat.set_session_controls("b", SessionControls::default());
    assert_eq!(chat.run_indicator(), Some(false));
}

#[test]
fn bot_route_uses_local_status_even_with_a_matching_backend_route_name() {
    let mut chat = ChatView::default();
    chat.set_route(false, "tide");
    chat.use_backend();
    assert!(chat.backend.is_some());

    chat.set_route(true, "tide");
    chat.use_backend();
    assert!(!chat.set_backend_chat(false, "tide", Vec::new(), BackendHistory::Ready, String::new(), false));
    assert!(chat.backend.is_none());
    assert_eq!(chat.status_space(HEADER_HEIGHT, 300.).detail, 126.);

    chat.set_route(false, "tide");
    chat.use_backend();
    assert_eq!(chat.status_space(HEADER_HEIGHT, 300.).detail, 288.);
}

#[test]
fn slash_budget_requires_one_whole_row_beyond_drawer_clearance() {
    let mut chat = ChatView::default();
    chat.set_route(true, "bot");
    let space = chat.status_space(HEADER_HEIGHT, 8.);
    assert!(ChatView::status_action_fits(space, StatusAction::Detail));
    assert!(!ChatView::slash_detail_fits(space));
    for bot in [true, false] {
        chat.set_route(bot, "session");
        let space = |detail| chat.status_space(HEADER_HEIGHT, detail);
        assert!(!ChatView::slash_detail_fits(space(43.75)));
        assert!(ChatView::slash_detail_fits(space(44.)));
    }
}

#[test]
fn slash_keys_require_the_open_pose_and_dismissal_restores_manual_intent() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    chat.set_slash_detail(true);
    chat.view().disclosure.advance(0.060, false);
    let partial = chat.view().disclosure.amount;
    assert!(partial > 0. && partial < 1.);
    assert!(chat.slash_detail_requested());
    assert!(!chat.slash_detail_interactive());
    chat.set_slash_detail(false);
    assert_eq!(chat.view().disclosure.amount, partial); // Reverse from the displayed pose.
    assert!(!chat.view().disclosure.open);
    assert!(!chat.persistent_detail_requested());

    chat.advance_status(0., true, true, None);
    chat.toggle_detail();
    chat.set_slash_detail(true);
    assert!(chat.slash_detail_interactive()); // Reduced motion opens immediately.
    chat.set_slash_detail(false);
    assert!(!chat.slash_detail_interactive());
    assert!(chat.persistent_detail_requested());
    assert_eq!(chat.view().disclosure.amount, 1.);
}

#[test]
fn only_explicit_command_open_reopens_the_current_route_after_a_fold() {
    gpui_platform::headless().run(|cx| {
        let _ = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let panel = cx.new(|cx| crate::backend_interactions::InteractionPanel::new(window, cx));
            let mut chat = ChatView::default();
            chat.set_route(false, "a");
            chat.use_backend();
            chat.set_queue_slot(panel.clone());
            chat.status_immediate = true;
            chat.toggle_queue();
            assert!(chat.queue_selected() && chat.backend_drawer_open());
            chat.set_slash_detail(true);
            chat.toggle_queue();
            assert!(!chat.queue_selected() && !chat.backend_drawer_open());
            chat.toggle_queue();
            assert!(!chat.open_command_drawer("b", cx));
            assert!(chat.open_command_drawer("a", cx));
            assert!(chat.backend_drawer_open());
            assert!(!chat.queue_selected());
            chat.toggle_detail();
            chat.set_backend_chat(false, "a", Vec::new(), BackendHistory::Ready, "updated".into(), false);
            assert!(!chat.backend_drawer_open());
            chat.set_slash_detail(true);
            assert!(!chat.backend_drawer_requested(false));
            assert!(chat.open_command_drawer("a", cx));
            assert!(!chat.slash_detail_requested());
            assert!(!chat.set_slash_detail(false));
            assert!(chat.backend_drawer_open());
            chat.set_route(true, "a");
            assert!(!chat.open_command_drawer("a", cx));
            panel
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn history_reading_placement_receipt_is_single_use_and_input_retires_pending() {
    use HistoryReadingPlacementResult::*;
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    chat.set_backend_chat(false, "a", vec![BackendRow {
        sdk_id: Some("sdk-a".into()), user: true, text: "hello".into(),
        render_key: Some(1), latest_page: true, message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None,
    }], BackendHistory::Ready, String::new(), false);
    let gesture = chat.history_reading_gesture("a").unwrap();
    assert!(chat.queue_history_reading_placement("a", 1, gesture, HistoryPlacement::Bottom));
    assert_eq!(chat.take_history_reading_placement("a", 2), Retired);
    assert_eq!(chat.take_history_reading_placement("a", 1), Pending);
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.reading_placement = Some((1, ReadingPlacement::Finished(Unattainable)));
    }
    assert_eq!(chat.take_history_reading_placement("a", 1), Unattainable);
    assert_eq!(chat.take_history_reading_placement("a", 1), Retired);

    assert!(chat.queue_history_reading_placement("a", 2, gesture, HistoryPlacement::Bottom));
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.input_enabled = true;
        assert!(!state.record_input(gesture.scope.wrapping_add(1)));
        assert!(state.record_input(gesture.scope));
    }
    assert_eq!(chat.take_history_reading_placement("a", 2), Retired);
    assert!(!chat.queue_history_reading_placement("a", 3, gesture, HistoryPlacement::Bottom));
    chat.set_route(false, "b");
    chat.set_route(false, "a");
    let new_scope = chat.history_reading_gesture("a").unwrap();
    assert_ne!(new_scope.scope, gesture.scope);
    assert_eq!(new_scope.generation, 0);
}

#[test]
fn history_anchor_rejects_stale_offset_and_route_and_error_retires_placement() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    let rows = vec![BackendRow {
        sdk_id: Some("sdk-a".into()), user: true, text: "hello".into(),
        render_key: Some(1), latest_page: true, message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None,
    }];
    chat.set_backend_chat(false, "a", rows.clone(), BackendHistory::Ready, String::new(), false);
    let scroll = BackendScroll::default();
    let handle = scroll.handle.clone();
    handle.set_offset(gpui::point(px(0.), px(-79.)));
    chat.backend_scroll.insert((false, "a".into()), scroll);
    let gesture = chat.history_reading_gesture("a").unwrap();
    chat.history_viewport.borrow_mut().measured = Some(HistoryGeometry {
        ready: true, gesture,
        viewport: handle.bounds(), offset: handle.offset(),
        top: Some(("sdk-a".into(), px(-21.5))), bottom: None,
        max_y: handle.max_offset().y, reading: None, merge_rows: Vec::new(),
    });
    assert_eq!(chat.history_anchor("a", HistoryEdge::Top), Some(("sdk-a".into(), px(-21.5))));
    assert_eq!(chat.history_anchor("b", HistoryEdge::Top), None);
    handle.set_offset(gpui::point(px(0.), px(-80.)));
    assert_eq!(chat.history_anchor("a", HistoryEdge::Top), None);

    chat.queue_history_placement("a", HistoryPlacement::Top);
    assert_eq!(chat.history_viewport.borrow().placement, Some(HistoryPlacement::Top));
    chat.set_backend_chat(false, "a", rows, BackendHistory::Error("failed".into()), String::new(), false);
    assert!(chat.history_viewport.borrow().placement.is_none());
    chat.set_route(false, "b");
    chat.set_route(false, "a");
    assert!(chat.history_anchor("a", HistoryEdge::Top).is_none());
    assert_eq!(handle.offset().y, px(-80.));
}

#[test]
fn snapshot_sdk_lookup_counts_all_rows_and_live_tail_shadows_saved_user() {
    let saved = BackendRow { render_key: Some(1), latest_page: true, sdk_id: Some("saved".into()),
        user: true, text: String::new(), message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None };
    let rows = [
        BackendRow { sdk_id: Some("dup".into()), render_key: None, ..saved.clone() },
        BackendRow { sdk_id: Some("dup".into()), user: false, ..saved.clone() },
        BackendRow { sdk_id: Some("dup".into()), ..saved.clone() },
        BackendRow { sdk_id: Some("assistant".into()), user: false, ..saved.clone() },
        BackendRow { sdk_id: Some(String::new()), ..saved.clone() },
        saved.clone(),
        BackendRow { sdk_id: None, render_key: Some(2), ..saved },
    ];
    let index = MergeRowIndex::new(&rows);
    assert_eq!(index.unique_sdk_user(&rows, "saved"), Some(5));
    assert_eq!(index.unique_sdk("dup"), None);
    assert_eq!(index.unique_sdk("assistant"), Some(3));
    assert_eq!(index.unique_sdk_user(&rows, "assistant"), None);
    assert_eq!(index.unique_sdk(""), Some(4));
    assert_eq!(index.unique_sdk_user(&rows, ""), None);
    assert_eq!(index.unique(MergeRowKey::Message(1)), None);
    assert_eq!(index.unique(MergeRowKey::Message(2)), Some(6));
}

#[test]
fn latest_merge_retains_measured_live_key_through_disk_attachment_until_input() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    let live = BackendRow { render_key: Some(2), latest_page: true, sdk_id: None,
        user: true, text: "live".into(), message_time: None, turn_time: None, turn_files: None, user_images: None,
        tool_group: None, reasoning_summary: None };
    let removed = BackendRow { render_key: Some(1), ..live.clone() };
    let rows = vec![removed, live.clone()];
    chat.set_backend_chat(false, "a", rows.clone(), BackendHistory::Ready, String::new(), false);
    let snapshot = chat.backend.as_ref().unwrap().rows.clone();
    let index = chat.backend.as_ref().unwrap().merge_index.clone();
    assert!(chat.set_backend_chat(false, "a", rows, BackendHistory::Ready, "busy".into(), true));
    let backend = chat.backend.as_ref().unwrap();
    assert!(Rc::ptr_eq(&snapshot, &backend.rows));
    assert!(Rc::ptr_eq(&index, &backend.merge_index));
    let scroll = BackendScroll::default();
    let handle = scroll.handle.clone();
    chat.backend_scroll.insert((false, "a".into()), scroll);
    let gesture = chat.history_reading_gesture("a").unwrap();
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.input_enabled = true;
        state.measured = Some(HistoryGeometry {
            ready: true, gesture,
            viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            top: None, bottom: None,
            merge_rows: vec![(MergeRowKey::Message(1), px(-12.)), (MergeRowKey::Message(2), px(40.))],
            reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: false, following: false, clip: handle.bounds(), gesture }),
        });
    }
    let disk = BackendRow { sdk_id: Some("sdk-2".into()), text: "persisted".into(), ..live };
    chat.set_backend_chat(false, "a", vec![disk.clone()], BackendHistory::Ready, String::new(), false);
    let backend = chat.backend.as_ref().unwrap();
    assert!(!Rc::ptr_eq(&index, &backend.merge_index));
    assert_eq!(backend.merge_index.unique_sdk_user(&backend.rows.base, "sdk-2"), Some(0));
    chat.set_backend_chat(false, "a", vec![BackendRow { text: "updated".into(), ..disk }],
        BackendHistory::Ready, String::new(), false);
    let mut state = chat.history_viewport.borrow_mut();
    let pending = state.merge_placement.as_ref().unwrap();
    assert_eq!(pending.rows, vec![(MergeRowKey::Message(2), px(40.))]);
    assert_eq!(pending.gesture, gesture);
    assert!(state.placement.is_none());
    assert!(state.record_input(gesture.scope));
    assert!(state.merge_placement.is_none());
}

#[test]
fn history_edge_input_requires_a_measured_ready_edge_and_consumes_once() {
    let handle = ScrollHandle::new();
    let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
    let ready_frame = || HistoryGeometry {
        ready: true, gesture: Default::default(),
        viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
        top: Some(("sdk-top".into(), px(12.))), bottom: Some(("sdk-bottom".into(), px(20.))),
        reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: true, following: false,
            clip: handle.bounds(), gesture: Default::default() }),
        merge_rows: Vec::new(),
    };
    let now = Instant::now();
    // A short page is at both edges; only a directional event creates work.
    view.measured = Some(ready_frame());
    assert!(view.edge_input.is_none());
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now));
    let first = view.take_edge_input().unwrap();
    assert_eq!(first.anchor.as_ref().unwrap().0, "sdk-top");
    assert_eq!(view.edge_snapshot(&handle, HistoryEdge::Top), Some(first.clone()));
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(120)));
    assert!(view.edge_input.is_none());
    view.edge_pending = true;
    view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Touch);
    assert!(view.edge_input.is_none());
    assert_ne!(view.edge_snapshot(&handle, HistoryEdge::Top), Some(first));
    view.edge_pending = false;
    view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Touch);
    assert!(view.edge_input.is_none(), "a pending pan cannot replay at settlement");
    view.retire();
    assert!(view.edge_snapshot(&handle, HistoryEdge::Bottom).is_none());
}

#[test]
fn history_edge_finishes_after_async_scroll_measurement_once() {
    let handle = ScrollHandle::new();
    let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
    // The handler precedes the ready frame, as with a smooth wheel tick.
    view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Wheel(Instant::now()));
    assert!(view.edge_armed);
    assert!(view.edge_input.is_none());
    view.measured = Some(HistoryGeometry {
        ready: true, gesture: view.gesture,
        viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
        top: Some(("sdk-top".into(), px(12.))), bottom: Some(("sdk-bottom".into(), px(20.))),
        reading: Some(HistoryReadingMeasurement { anchor: None, at_bottom: true, following: false,
            clip: handle.bounds(), gesture: Default::default() }),
        merge_rows: Vec::new(),
    });
    view.measure_edge_input(&handle);
    assert_eq!(view.take_edge_input().unwrap().anchor.unwrap().0, "sdk-bottom");
    view.measure_edge_input(&handle);
    assert!(view.take_edge_input().is_none(), "layout alone never chains another page");
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Touch);
    view.edge_pending = true;
    view.measure_edge_input(&handle);
    view.edge_pending = false;
    view.measure_edge_input(&handle);
    assert!(view.take_edge_input().is_none(), "pending settlement never replays a stroke");
}

#[test]
fn short_extensions_share_one_stroke_only_across_new_anchored_measurements() {
    let mut chat = ChatView::default();
    chat.set_route(false, "a");
    let rows = vec![BackendRow { sdk_id: Some("seam".into()), render_key: Some(1),
        ..history_rows::content_row("question", true) }];
    chat.set_backend_chat(false, "a", rows, BackendHistory::Ready, String::new(), false);
    let handle = chat.backend_scroll.entry((false, "a".into())).or_default().handle.clone();
    let viewport = chat.history_viewport.clone();
    let measure = |y: f32, anchored: bool| {
        let mut state = viewport.borrow_mut();
        let row = anchored.then(|| ("seam".into(), px(y)));
        state.placement = None;
        state.measured = Some(HistoryGeometry { ready: true, gesture: state.gesture,
            viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            top: row.clone(), bottom: row, reading: None, merge_rows: vec![] });
        state.measure_edge_input(&handle);
    };
    let start = |edge| {
        measure(-2., true);
        let mut state = viewport.borrow_mut();
        state.selection = Some(7);
        state.input_enabled = true;
        state.directed_input(&handle, edge, EdgeStroke::Key { repeat: false });
        state.take_edge_input().unwrap()
    };
    let place = |chat: &mut ChatView, input: &HistoryEdgeInput| {
        let (entry_id, relative_y) = input.anchor.clone().unwrap();
        chat.queue_history_placement("a", HistoryPlacement::Preserve { entry_id, relative_y });
        chat.continue_history_edge("a", input);
        viewport.borrow_mut().measure_edge_input(&handle);
        assert!(chat.take_history_edge().is_none(), "wait for this page's actual layout");
    };
    for edge in [HistoryEdge::Top, HistoryEdge::Bottom] {
        let mut input = start(edge);
        for y in [-3., -7., -7.] { // a single row, another short page, then only drawer activity
            place(&mut chat, &input);
            measure(y, true);
            input = chat.take_history_edge().unwrap();
            assert_eq!(input.edge, edge);
            assert_eq!(input.anchor.as_ref().unwrap().1, px(y));
            assert!(chat.take_history_edge().is_none());
        }
        place(&mut chat, &input);
        measure(-7., false);
        measure(-7., true);
        assert!(chat.take_history_edge().is_none(), "missing seam ends the fill");
    }
    let old = start(HistoryEdge::Top);
    let _ = start(HistoryEdge::Bottom);
    place(&mut chat, &old);
    measure(0., true);
    assert!(chat.take_history_edge().is_none(), "a reversal cancels the earlier direction");

    let now = Instant::now();
    let wheel = |ms| viewport.borrow_mut().directed_input(&handle, HistoryEdge::Top,
        EdgeStroke::Wheel(now + Duration::from_millis(ms)));
    wheel(0);
    let mut input = chat.take_history_edge().unwrap();
    for n in 1..8 {
        place(&mut chat, &input);
        wheel(n * 10);
        measure(-8., true);
        input = chat.take_history_edge().unwrap();
    }
    place(&mut chat, &input);
    measure(-8., true);
    wheel(100);
    assert!(chat.take_history_edge().is_none(), "one wheel burst shares the same eight pages");
    wheel(250);
    let next = chat.take_history_edge().unwrap();
    place(&mut chat, &next);
    chat.set_route(false, "b");
    measure(-8., true);
    assert!(chat.take_history_edge().is_none());
}

#[test]
fn history_unanchored_window_needs_new_physical_input_for_each_page() {
    let handle = ScrollHandle::new();
    let mut view = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
    view.measured = Some(HistoryGeometry {
        ready: true, gesture: view.gesture,
        viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
        top: None, bottom: None, merge_rows: Vec::new(), reading: None,
    });
    let now = Instant::now();
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now));
    let input = view.take_edge_input().unwrap();
    assert!(input.anchor.is_none());
    view.edge_pending = true;
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(250)));
    assert_eq!(input.direction_generation, view.direction_generation,
        "same-direction pending input preserves the original measured row receipt");
    view.edge_pending = false;
    view.measure_edge_input(&handle);
    assert!(view.take_edge_input().is_none(), "response/layout never scans the next physical window");
    view.directed_input(&handle, HistoryEdge::Top, EdgeStroke::Wheel(now + Duration::from_millis(500)));
    assert!(view.take_edge_input().is_some());
    view.measured.as_mut().unwrap().ready = false;
    view.directed_input(&handle, HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(750)));
    assert!(view.take_edge_input().is_none(), "unready frames carry no source input receipt");
}

#[test]
fn transcript_wheel_uses_retained_handle_and_host_clock_without_extra_input() {
    let source = include_str!("scroll_input.rs");
    let adapter = include_str!("history_rows.rs").split("impl Default for BackendScroll {").nth(1).unwrap()
        .split("\n}\n").next().unwrap();
    assert!(adapter.contains("SmoothScrollHandle::new(handle.clone())"));
    let wheel = source.split("viewport = viewport.on_scroll(move |event, window, cx| {").nth(1).unwrap()
        .split("/// Wheel/keyboard/scrollbar receipts").next().unwrap();
    assert!(wheel.contains("state.record_input(input.scope)"));
    assert!(wheel.contains("state.directed_input(&input.handle, edge, stroke)"));
    assert!(wheel.contains("!state.accepts_physical_scroll()"));
    assert!(wheel.contains("!preedit && !cx.reduce_motion() && input.smooth.host_wheel(event, window)"));
    let advance = include_str!("activity.rs").split("pub fn advance_status(").nth(1).unwrap().split("pub fn replay_status").next().unwrap();
    assert!(advance.contains("smooth.advance_host("));
    assert!(advance.contains("state.measure_edge_input(handle)"));
    assert!(advance.contains("state.wheel_owns_scroll()"));
    assert!(!advance.contains("record_input("));
    assert!(!advance.contains("on_next_frame("));
}

impl HistoryEdgeInput {
    pub(crate) fn measured_top_for_test(id: &str) -> Self {
        Self { selection: 1, edge: HistoryEdge::Top, scope: 1,
            direction_generation: 1, anchor: Some((id.into(), px(-26.))),
            viewport: Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(800.), px(700.))),
            offset: gpui::point(px(0.), px(0.)), max_y: px(3000.) }
    }
}

#[test]
fn history_edge_prefetch_distance_keeps_true_bottom_separate() {
    let mut input = HistoryEdgeInput::measured_top_for_test("message");
    input.offset.y = px(-2100.);
    assert!(input.prefetch_only());
    input.offset.y = px(-1390.);
    assert!(!input.prefetch_only(), "extend before the user hits the upper boundary");
    assert!(!history_edge_at(input.offset.y, input.max_y, input.edge));
    input.edge = HistoryEdge::Bottom;
    input.offset.y = px(-2300.);
    assert!(!input.prefetch_only());
    assert!(!history_edge_at(input.offset.y, input.max_y, input.edge));
    input.anchor = None;
    assert!(input.prefetch_only(), "without a measured seam keep the current content");
    input.offset.y = px(-2910.);
    assert!(!input.prefetch_only());
    assert!(!history_edge_near(px(f32::NAN), px(400.), HistoryEdge::Top, px(96.)));
}

#[test]
fn history_direction_latch_needs_fresh_input_after_wheel_burst_or_key_repeat() {
    let now = Instant::now();
    let mut latch = EdgeLatch::default();
    assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now)));
    assert!(!latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(120))));
    assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(240))));
    assert!(!latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(360))));
    assert!(latch.enter(HistoryEdge::Bottom, EdgeStroke::Wheel(now + Duration::from_millis(500))));
    assert!(!latch.enter(HistoryEdge::Top, EdgeStroke::Key { repeat: true }));
    assert!(latch.enter(HistoryEdge::Top, EdgeStroke::Key { repeat: false }));
    assert!(!history_edge_at(px(-12.), px(40.), HistoryEdge::Top));
    assert!(!history_edge_at(px(-12.), px(40.), HistoryEdge::Bottom));
    assert!(history_edge_at(px(-39.75), px(40.), HistoryEdge::Bottom));
}

#[cfg(target_os = "linux")]
#[test]
fn inline_status_stays_unpainted_in_both_color_modes() {
    use gpui::Refineable;

    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let frame = ChatGlassFrame::new(true);
            let mut chat = ChatView::default();
            chat.set_route(true, "tide");
            for forced in [false, true] {
                for header in [HEADER_HEIGHT, COMPACT_HEADER_HEIGHT] {
                    for detail in [0., 18., 84., 192.] {
                        for amount in [0., 0.25, 1.] {
                            let disclosure = &mut chat.view().disclosure;
                            disclosure.open = amount > 0.;
                            disclosure.amount = amount;
                            let mut status = chat.render(&frame, forced, false, StatusSpace { header, run_band: 0., detail, picker_detail: detail },
                                true, true, window, cx, |_, _, _| {}, |_, _, _, _| {}, |_, _, _, _| {}, None);
                            let default = gpui::Style::default();
                            let style = default.clone().refined(status.style().clone());
                            assert!(style.background.is_none());
                            assert!(style.border_color.is_none());
                            assert_eq!(style.border_widths, default.border_widths);
                            assert_eq!(style.margin, default.margin);
                            assert_eq!(style.corner_radii.to_pixels(px(16.)).top_left, px(0.));
                            assert_eq!(style.size.height, px(header + detail * amount).into());
                            assert_eq!(style.min_size.height, px(header).into());
                        }
                    }
                }
            }
            div()
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[cfg(target_os = "linux")]
#[test]
fn assistant_bubble_fits_markdown_and_wraps_at_the_measured_pane() {
    use gpui::{WindowBounds, WindowOptions, bounds, point, size};

    struct Probe(ChatFrameState, bool);
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let frame = ChatGlassFrame::new(true);
            let receipts = PaintReceipts::default();
            let pane = |width: f32| {
                let assistant = |index, source: &str| {
                    let mut markdown = OwnedBlocks::default();
                    markdown.update(source);
                    let body = markdown.render(false, false, false, 0., &receipts, false, None, None, 0);
                    message_body(index, MessageBodyRole::Assistant, body, &frame, false, self.1)
                };
                div().id(("bubble-test-pane", width as usize)).w(px(width)).flex_none().overflow_hidden().child(history_rail::transcript_column(
                    div().w_full().pr(px(12.)).flex().flex_col()
                        .child(assistant(0, "**Done.** The draft is ready."))
                        .child(message(1, true, "Thanks!", &frame, false, self.1))
                        .child(assistant(2, &"The draft is ready for another quick review. ".repeat(4)))
                        .child(assistant(3, &"uninterrupted".repeat(10))),
                ))
            };
            let panes = div().size_full().flex().items_start().child(pane(820.)).child(pane(270.));
            frame.finish(panes, self.0.clone())
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        // Keep the window width unchanged: the second pane supplies its own smaller constraint.
        let options = || WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
            point(px(0.), px(0.)), size(px(1120.), px(1000.)),
        ))), ..Default::default() };
        for oneiron in [true, false] {
            let snapshot = ChatFrameState::default();
            let _window = cx.open_window(options(), |_, cx| cx.new(|_| Probe(snapshot.clone(), oneiron))).unwrap();
            let snapshot = snapshot.borrow();
            let glass: Vec<_> = snapshot.glass.iter().map(|g| &g.surface).collect();
            let [short, user, prose, token, narrow_short, narrow_user, narrow_prose, narrow_token] = glass.as_slice()
                else { panic!("expected four measured bubbles per pane"); };
            assert_eq!(short.x, history_rail::GUTTER_WIDTH);
            assert_eq!(narrow_short.x, 820. + history_rail::GUTTER_WIDTH);
            assert!(short.width > user.width && short.width < 400.);
            assert!(narrow_short.width <= short.width);
            assert!(narrow_short.width <= 270. - 12. - history_rail::GUTTER_WIDTH);
            assert_eq!(user.x + user.width, 820. - 12.);
            assert_eq!(narrow_user.x + narrow_user.width, 1090. - 12.);
            let lights = snapshot.message_lights(glass.len(), None, None).collect::<Vec<_>>();
            assert_eq!(lights.len(), glass.len());
            assert_eq!(lights.iter().map(|l| l.id).collect::<std::collections::HashSet<_>>().len(), glass.len());
            assert_eq!(snapshot.message_lights(2, None, None).count(), 2);
            for (i, (light, face)) in lights.iter().zip(&glass).enumerate() {
                let user = i % 4 == 1;
                assert_eq!(light.id >> 32, if user { 9201 } else { 9200 });
                assert_eq!(light.center[0], if user { face.x + face.width - 9. } else { face.x + 9. });
                let pion_raytrace_lab::ui_material::UiLightShape::MountedSegment { end, plane_z, .. } = light.shape
                    else { panic!("missing mounted message strip"); };
                assert_eq!(light.center[0], end[0]);
                assert!(light.center[1] > face.y && end[1] < face.y + face.height);
                assert!(plane_z > pion_raytrace_lab::scene::GLASS_FRONT_Z);
            }
            assert_eq!(snapshot.message_lights(1, Some(**short), None).count(), 0);
            let overlay = bounds(point(px(user.x), px(user.y + user.height * 0.5)), size(px(user.width), px(200.)));
            let partial = snapshot.message_lights(2, None, Some(overlay)).last().unwrap();
            let pion_raytrace_lab::ui_material::UiLightShape::MountedSegment { clip: Some(clip), .. } = partial.shape
                else { panic!("expected scrolled lamp clip"); };
            assert_eq!(clip[3], overlay.top().as_f32());
            for (wide, narrow) in [(prose, narrow_prose), (token, narrow_token)] {
                assert_eq!(wide.x + wide.width, 820. - 12.);
                assert_eq!(narrow.x + narrow.width, 1090. - 12.);
                assert!(narrow.height > wide.height);
            }
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn inline_status_gutter_clears_the_shared_cap_including_its_forced_border() {
    for header in [HEADER_HEIGHT, COMPACT_HEADER_HEIGHT] {
        let shape = ComposerShape::new(header);
        for width in [6., 12., 35., 79., 102., 139., 140., 153., 154., 720.] {
            let radius = shape.corner(width, 102. + header);
            let gutter = CAP_SIDE_RATIO * (width * 0.5).min(shape.radius);
            // Allow for a pixel of layout snapping toward the outline.
            let distance = (radius - gutter + 1.).max(0.).hypot((radius - CAP_CLEARANCE).max(0.));
            assert!(distance <= radius - 1., "header {header}, width {width}");
        }
    }
}

#[test]
fn glass_preserves_shape_when_scroll_mask_cuts_through_it() {
    let rect = [20., 27., 120., 75.];
    let glass = clipped_surface(rect, [0., 48., 300., 160.], [280., 200.], bubble_corner).unwrap();
    assert_eq!(glass.clip, [0., 48., 280., 160.]);
    assert_eq!((glass.surface.y, glass.surface.height, glass.surface.corner_radius), (27., 48., BUBBLE_RADIUS));
    assert!(clipped_surface(rect, [0., 75., 300., 160.], [280., 200.], bubble_corner).is_none());
}

#[test]
fn local_replay_runs_each_stage_and_then_releases_stage_ownership() {
    let count = BOT_STAGES.len();
    let mut status = Status::default();
    assert!(!status.advance_replay(STAGE_SECONDS * count as f64, count));
    assert_eq!(status.stage, 0);
    assert!(status.replay.is_none());
    status.replay(count, false);
    assert!(!status.advance_replay(0.1, count));
    for stage in 1..count {
        assert!(status.advance_replay(STAGE_SECONDS, count));
        assert_eq!(status.stage, stage);
    }
    assert!(!status.advance_replay(STAGE_SECONDS, count));
    assert!(status.replay.is_none());
    assert!(!status.advance_replay(0.1, count));
    assert_eq!(status.stage, count - 1);
}

#[test]
fn lamp_admission_requires_visible_unblocked_nonreceipt_status() {
    assert!(ChatGlassFrame::new(false).status_lamps(false, false, false).is_none());
    let frame = ChatGlassFrame::new(true);
    for forced in [false, true] {
        for panel in [false, true] {
            for receipt in [false, true] {
                assert_eq!(frame.status_lamps(forced, panel, receipt).is_some(), !(forced || panel || receipt));
            }
        }
    }
}

#[test]
fn hover_retires_across_routes_details_and_picker_projection() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    let lane = Bounds { origin: gpui::point(px(20.), px(60.)), size: gpui::size(px(100.), px(12.)) };
    let enter = StatusPointer::Move(Some((lane, lane.center())));
    assert_eq!(chat.advance_status(0., false, true, None), (false, false));
    assert!(chat.status_pointer(&enter, true));
    assert_eq!(chat.advance_status(1., false, true, None), (false, false));
    assert_eq!(chat.view().status.stage, 0);
    assert!(chat.set_route(false, "motion"));
    assert!(chat.set_route(true, "tide"));
    assert!(!chat.hover.retire());
    assert!(chat.status_pointer(&enter, true));
    chat.toggle_detail();
    assert!(!chat.hover.retire());
    assert!(chat.status_pointer(&enter, true));
    let receipt = Some((1, PickerPhase::Selected));
    assert_eq!(chat.advance_status(2., false, true, receipt), (true, false));
    assert!(!chat.status_pointer(&enter, true));
    chat.replay_status(receipt);
    assert!(!chat.hover.retire());
    assert!(chat.status_pointer(&enter, true));
    assert!(chat.status_pointer(&enter, false));
    assert!(!chat.hover.retire());
}

#[test]
fn ambient_clock_keeps_ticking_after_replay_and_stage_entry_settle() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    assert_eq!(chat.advance_status(0., true, false, None), (false, true));
    assert_eq!(chat.advance_status(0.016, true, false, None), (true, true));
    chat.replay_status(None);
    for tick in 1..=600 {
        assert!(chat.advance_status(f64::from(tick) / 60., true, false, None).1);
    }
    let status = &chat.view().status;
    assert_eq!(status.stage, BOT_STAGES.len() - 1);
    assert!(status.replay.is_none());
    assert!(!status.wave.moving());
    assert_eq!(chat.advance_status(10.016, true, false, None), (true, true));
    assert_eq!(chat.advance_status(10.016, true, false, None), (false, true));
    assert_eq!(chat.view().status.stage, BOT_STAGES.len() - 1);
}

#[test]
fn ambient_clock_reanchors_after_each_gate() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    // Inactive and F12 disable motion; hidden or Settings suspend the
    // status outright. Reduced motion and forced colors share immediate mode.
    for (index, gate) in ["inactive", "F12", "hidden", "settings", "reduced", "forced"].into_iter().enumerate() {
        let now = index as f64 * 1000.;
        assert!(chat.advance_status(now, true, false, None).1);
        assert_eq!(chat.advance_status(now + 0.016, true, false, None), (true, true));
        match gate {
            "hidden" | "settings" => chat.suspend_status(),
            "inactive" | "F12" => assert_eq!(chat.advance_status(now + 80., false, false, None), (false, false), "{gate}"),
            _ => assert_eq!(chat.advance_status(now + 80., true, true, None), (false, false), "{gate}"),
        }
        assert_eq!(chat.status_anchor, None, "{gate}");
        assert_eq!(chat.advance_status(now + 91., true, false, None), (false, true), "{gate}");
        assert_eq!(chat.advance_status(now + 91.016, true, false, None), (true, true), "{gate}");
    }
}

#[test]
fn chat_message_roles_remain_available_without_visible_role_labels() {
    let source = include_str!("../chat_view.rs").split("fn message_body(").nth(1).unwrap()
        .split("fn status_copy(").next().unwrap();
    assert!(source.contains(".role(gpui::Role::Group).aria_label(label)"));
    assert!(source.contains("MessageBodyRole::Assistant => (\"chat-assistant-message\", \"助手\")"));
    assert!(source.contains("let avatar = (forced && !oneiron).then("));
    assert!(!source.contains("ContextSummary"));
    assert!(!source.contains("\"你\""));
    assert_eq!(source.matches("\"助手\"").count(), 1);
}

#[test]
fn status_uses_only_visible_active_time_and_preserves_route_preview() {
    let mut chat = ChatView::default();
    chat.set_route(true, "a");
    chat.replay_status(None);
    assert_eq!(chat.advance_status(1., true, false, None), (false, true));
    chat.advance_status(2., true, false, None);
    let elapsed = chat.view().status.replay;
    assert_eq!(elapsed, Some(0.125));
    assert!((status_delta(Some(2.), 2.1) - 0.1).abs() < 1.0e-9);
    assert_eq!(chat.advance_status(10., false, false, None), (false, false));
    chat.set_route(false, "b");
    assert_eq!(chat.advance_status(100., true, false, None), (false, false));
    chat.replay_status(None);
    assert_eq!(chat.advance_status(100., true, false, None), (false, false));
    assert_eq!(chat.view().status.replay, None);
    chat.set_route(true, "a");
    assert_eq!(chat.advance_status(1000., true, false, None), (false, true));
    assert_eq!(chat.view().status.replay, elapsed);
}

#[test]
fn disabled_status_lights_stop_idle_ticks_but_keep_replay_and_disclosure() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    assert_eq!(chat.advance_status(0., true, false, None), (false, true));
    chat.set_ui_lights_enabled(false);
    assert_eq!(chat.advance_status(1., true, false, None), (false, false));
    chat.replay_status(None);
    assert_eq!(chat.advance_status(2., true, false, None), (false, true));
    chat.advance_status(2.02, true, false, None);
    assert!(chat.view().status.replay.is_some_and(|elapsed| elapsed > 0.));
    chat.view().status.replay = None;
    chat.toggle_detail();
    assert_eq!(chat.advance_status(3., true, false, None), (false, true));
}

#[test]
fn picker_receipt_is_static_and_preempts_local_playback() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    chat.replay_status(None);
    for tick in 0..=100 {
        chat.advance_status(f64::from(tick) / 60., true, false, None);
    }
    assert!(chat.view().status.wave.moving());
    for (i, phase) in [PickerPhase::Waiting, PickerPhase::Unconfirmed, PickerPhase::Cancelled, PickerPhase::Selected].into_iter().enumerate() {
        let now = 2. + i as f64;
        let picker = Some((11, phase));
        assert_eq!(chat.advance_status(now, true, false, picker), (true, false));
        assert_eq!(chat.advance_status(now + 0.02, true, false, picker), (false, false));
        let status = &chat.view().status;
        assert!(status.replay.is_none());
        assert_eq!(status.picker_projection(), Some(phase));
        // The hidden entry ease stays frozen behind the static receipt.
        assert!(status.wave.moving());
    }
    let picker = Some((11, PickerPhase::Selected));
    assert_eq!(chat.advance_status(10., false, true, picker), (false, false));
    assert_eq!(chat.advance_status(20., true, false, picker), (false, false));
    chat.replay_status(picker);
    assert_eq!(chat.advance_status(21., true, false, picker), (false, true));
    assert_eq!(chat.view().status.replay, Some(0.));
    assert_eq!(chat.advance_status(21.016, true, false, picker), (true, true));
}

#[test]
fn real_picker_supersedes_demo_and_reduced_motion_steps_without_replay() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    chat.advance_status(0., false, true, None);
    chat.replay_status(None);
    assert_eq!(chat.view().status.stage, 1);
    assert!(chat.view().status.replay.is_none());
    for phase in [PickerPhase::Waiting, PickerPhase::Unconfirmed, PickerPhase::Selected] {
        let (_, moving) = chat.advance_status(0., false, true, Some((1, phase)));
        assert!(!moving);
        assert_eq!(chat.view().status.picker_projection(), Some(phase));
        assert_eq!(chat.view().status.replay_allowed(), phase == PickerPhase::Selected);
    }
    chat.replay_status(Some((1, PickerPhase::Selected)));
    assert_eq!(chat.view().status.picker_projection(), None);
    chat.advance_status(0., false, true, Some((2, PickerPhase::Selected)));
    assert_eq!(chat.view().status.picker_projection(), Some(PickerPhase::Selected));
}

#[test]
fn disclosure_reverses_from_its_presented_pose_and_pauses_per_route() {
    let mut chat = ChatView::default();
    chat.toggle_detail();
    assert_eq!(chat.advance_status(4., true, false, None), (false, true));
    chat.advance_status(4.075, true, false, None);
    let open = chat.view().disclosure.amount;
    assert!((0.55..0.62).contains(&open));
    chat.toggle_detail();
    assert_eq!(chat.view().disclosure.amount, open);
    chat.advance_status(4.085, true, false, None);
    chat.advance_status(4.11, true, false, None);
    let part = chat.view().disclosure.amount;
    assert!(part > 0. && part < open);
    chat.set_route(true, "elsewhere");
    chat.advance_status(90., true, false, None);
    assert_eq!(chat.view().disclosure.amount, 0.);
    chat.set_route(false, "");
    chat.advance_status(120., true, false, None);
    assert_eq!(chat.view().disclosure.amount, part);
    chat.advance_status(120.125, true, false, None);
    assert_eq!(chat.view().disclosure.amount, 0.);
    chat.toggle_detail();
    chat.advance_status(130., true, false, None);
    chat.advance_status(130.01, true, false, None);
    assert!(chat.view().disclosure.moving());
    assert_eq!(chat.advance_status(200., false, true, None), (true, false));
    assert_eq!(chat.view().disclosure.amount, 1.);
    chat.toggle_detail();
    assert_eq!(chat.view().disclosure.amount, 0.);
}

#[test]
fn receipt_only_borrows_the_present_clock_for_an_explicit_fold() {
    let mut chat = ChatView::default();
    chat.set_route(true, "tide");
    let receipt = Some((4, PickerPhase::Selected));
    assert_eq!(chat.advance_status(0., true, false, receipt), (true, false));
    chat.toggle_detail();
    assert_eq!(chat.advance_status(20., true, false, receipt), (false, true));
    for t in [20.045, 20.09] {
        assert_eq!(chat.advance_status(t, true, false, receipt), (true, true));
    }
    assert_eq!(chat.advance_status(20.14, true, false, receipt), (true, false));
    assert_eq!(chat.advance_status(200., true, false, receipt), (false, false));
    let view = chat.view();
    assert_eq!(view.disclosure.amount, 1.);
    assert_eq!((view.status.stage, view.status.replay, view.status.picker), (0, None, receipt));
}

#[test]
fn session_records_follow_the_issuing_route_and_never_arm_a_replay() {
    let mut chat = ChatView::default();
    let route = "10:/demo/pion/demo/sessions/motion";
    chat.set_route(false, route);
    assert!(chat.observe_session_picker(route, (1, PickerPhase::Waiting)));
    chat.set_route(false, "other");
    assert!(!chat.observe_session_picker(route, (1, PickerPhase::Selected)));
    assert!(chat.view().activity.records().is_empty());
    chat.set_route(false, route);
    chat.replay_status(None);
    assert_eq!(chat.advance_status(0., true, false, None), (false, false));
    assert_eq!(chat.view().activity.records().len(), 3);
    let key = RecordKey::Picker(1);
    assert!(!chat.show_record(Some(key))); // folded
    chat.advance_status(0., false, true, None);
    chat.toggle_detail();
    assert!(!chat.show_record(Some(RecordKey::Picker(99))));
    assert!(chat.show_record(Some(key)));
    assert_eq!(chat.view().activity.get(key).unwrap().state_label(), "已选择");
    chat.set_route(true, route); // Same text, different owner.
    assert!(!chat.show_record(Some(key)));
    chat.set_route(false, route);
    assert_eq!(chat.view().selected_record, Some(key));
    assert!(chat.show_record(None));
    assert_eq!(chat.view().status.replay, None);
}

#[test]
fn each_route_and_mode_retains_its_own_expansion() {
    let mut chat = ChatView::default();
    chat.set_route(true, "a");
    chat.toggle_detail();
    chat.set_route(true, "b");
    assert!(!chat.view().disclosure.open);
    chat.set_route(false, "a");
    assert!(!chat.view().disclosure.open);
    chat.set_route(true, "a");
    assert!(chat.view().disclosure.open);
    assert!(!chat.set_route(true, "a"));
}
