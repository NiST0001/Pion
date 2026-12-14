//! Local rail intent regression and an explicit private-Wayland mounted probe; no business service.
use super::*;
use crate::chat_view::{BackendHistory, BackendRow, HistoryEdge, HistoryPlacement, history_rail};
use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent};
use pion_native_dev::history_index::{HistoryIndex, Landmark};
use std::{sync::Arc, time::Duration};

#[test]
fn early_rail_intent_survives_empty_body_remeasurement_and_focus_return() {
    const ROUTE: &str = "session:early-rail";
    with_backend_composer(|main, window, cx| {
            main.update(cx, |view, cx| {
                view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                view.set_history_input(Some(1), false, cx);
                view.set_backend_chat(ROUTE, vec![], BackendHistory::Ready, String::new(), false, None);
                view.set_history_rail(Some(history_rail::Projection { selection:1, ticket:3, display_ticket:3,
                    index:Arc::new(HistoryIndex { landmarks:(0..2).map(|i| Landmark {
                        entry_id:format!("sdk-{i}"), entry_index:i, ordinal:i + 1,
                        snippet:String::new(), message_timestamp:None,
                    }).collect(), total:2, leaf_id:Some("sdk-1".into()), source_revision:"frozen".into() }),
                    active:history_rail::ActiveEntry::Pending, busy:false, jump:Default::default() }));
                view.restore_focus = true;
            });
            let rail = main.update(cx, |view, cx| view.chat.history_navigation(
                &crate::chat_view::ChatGlassFrame::new(false), false, false, cx.entity().downgrade())).unwrap();
            let expected = main.read(cx).history_reading_gesture(ROUTE);
            assert!(expected.is_some());
            assert_eq!((rail.gesture)(window, cx), expected,
                "an indexed SDK target needs no body geometry or keyboard focus return");
            main.update(cx, |view, _cx| {
                view.set_backend_chat(ROUTE, vec![BackendRow { render_key:Some(1), sdk_id:Some("sdk-1".into()),
                    latest_page:true, user:true, text:"newly adopted body".into(), message_time:None,
                    turn_time:None, turn_files:None, user_images:None, tool_group:None, reasoning_summary:None }],
                    BackendHistory::Ready, String::new(), false, None);
            });
            assert_eq!((rail.gesture)(window, cx), expected, "body remeasurement retains the same SDK intent");
            main.update(cx, |view, cx| view.set_history_input(Some(2), false, cx));
            assert!((rail.gesture)(window, cx).is_none(), "a different selection still retires the old button");
    });
}

#[test]
fn keyword_places_separate_hits_in_one_long_code_block_and_cancels_in_place() {
    with_backend_composer(|main, window, cx| {
        let query: Rc<str> = "needle".into();
        main.update(cx, |view, cx| {
            view.set_oneiron(true, false, window, cx);
            view.set_chat_context(false, "search", CHAT_TAB, window, cx);
            view.set_topbar_inset(px(91.), cx);
            view.set_history_input(Some(1), false, cx);
            view.set_backend_chat("search", vec![BackendRow {
                render_key: Some(2), sdk_id: Some("reply".into()), latest_page: true, user: false,
                text: format!("```\nneedle\n{}needle\n```", "line\n".repeat(120)),
                message_time: None, turn_time: None, turn_files: None, user_images: None,
                tool_group: None, reasoning_summary: None,
            }], BackendHistory::Ready, String::new(), false, None);
            view.chat.present_history_layout_for_test();
        });
        let step = |steps: Option<isize>, window: &mut Window, cx: &mut App| {
            main.update(cx, |view, cx| view.set_keyword(steps.map(|n| (query.clone(), n)), cx));
            for _ in 0..5 { window.refresh(); window.draw(cx).clear(cx); }
            main.read(cx).chat.transcript_offset().y
        };
        let first = step(Some(0), window, cx);
        let second = step(Some(1), window, cx);
        assert!(second < first - px(1000.), "{first:?} -> {second:?}");
        assert_eq!(step(Some(-1), window, cx), first);
        assert_eq!(step(Some(-1), window, cx), second);
        assert_eq!(step(None, window, cx), second);
    });
}

#[test]
fn split_chat_uses_the_actual_transcript_scroll_offset() {
    const ROUTE: &str = "session:split-header";
    with_backend_composer(|main, window, cx| {
        main.update(cx, |view, cx| {
            view.set_oneiron(true, false, window, cx);
            view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            view.set_topbar_inset(px(91.), cx);
            view.set_backend_chat(ROUTE, (0..80).map(|i| BackendRow {
                render_key: Some(i + 1), sdk_id: Some(format!("header-{i}")), latest_page: true,
                user: i % 2 == 0, text: "A real scrolling transcript row.".into(),
                message_time: None, turn_time: None, turn_files: None, user_images: None,
                tool_group: None, reasoning_summary: None,
            }).collect(), BackendHistory::Ready, String::new(), false, None);
            view.chat.present_history_layout_for_test();
        });
        window.refresh();
        window.draw(cx).clear(cx);
        let scroll = main.read(cx).chat.history_scroll_for_test().expect("mounted transcript handle");
        for y in [0., -48., -160.] {
            scroll.set_offset(point(px(0.), px(y)));
            assert_eq!(main.read(cx).chat.transcript_offset().y, px(y));
        }
    });
}

/// Actual MainView -> gpui-base Root -> transcript/Composer/rail layout, with
/// synthetic rows only. Headless stays Hidden/inactive: this verifies mounting
/// and tracked range, and explicitly records the physical-input coverage gap.
#[test]
fn full_history_real_root_preserves_tracked_range_and_mounts_early_rail() {
    const ROUTE: &str = "session:root-synthetic";
    const USERS: usize = 663;
    const ROWS: usize = USERS * 26;
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let frame = ChatFrameState::default();
        let mut main = None;
        let win = cx.open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
            point(px(0.), px(0.)), size(px(900.), px(680.))))), ..Default::default() }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(),
                Picker::default(), false, frame.clone()));
            view.update(cx, |view, cx| {
                // Only the pre-existing MainView/headless presentation seam;
                // no viewport input_enabled/measuring/following flags are set.
                view.headless_picker_input = Some(true);
                view.enable_backend_composer(window, cx);
                view.set_oneiron(true, false, window, cx);
                view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                view.set_topbar_inset(px(91.), cx);
                view.set_history_input(Some(1), false, cx);
                let rows = (0..ROWS).map(|i| BackendRow { render_key: Some(i as u64 + 1),
                    latest_page: true, sdk_id: Some(format!("sdk-{i}")), user: i % 26 == 0,
                    text: if i + 1 == ROWS { "Long synthetic answer line.\n\n".repeat(2048) }
                        else { "Synthetic transcript row".into() },
                    message_time: None, turn_time: None, turn_files: None, user_images: None,
                    tool_group: None, reasoning_summary: None }).collect();
                view.set_backend_chat(ROUTE, rows, BackendHistory::Ready, String::new(), false, None);
                view.set_history_rail(Some(history_rail::Projection { selection: 1, ticket: 3, display_ticket: 3,
                    index: Arc::new(HistoryIndex { landmarks: (0..USERS).map(|i| Landmark {
                        entry_id: format!("sdk-{}", i * 26), entry_index: (i * 26) as u64,
                        ordinal: i as u64 + 1, snippet: String::new(), message_timestamp: None,
                    }).collect(), total: ROWS as u64, leaf_id: None, source_revision: "fixture".into() }),
                    active: history_rail::ActiveEntry::Pending, busy: false, jump: Default::default() }));
                view.chat.present_history_layout_for_test();
            });
            main = Some(view.clone());
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let main = main.unwrap();
            let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
            let start = std::time::Instant::now();
            for _ in 0..4 { draw(window, cx); }
            let handle = main.read(cx).chat.history_scroll_for_test().expect("Root mounted transcript");
            assert!(handle.bounds().size.height > px(300.));
            assert!(handle.max_offset().y > px(1_000_000.), "real tracked full-branch range");
            let rail = main.update(cx, |view, cx| view.chat.history_navigation(
                &crate::chat_view::ChatGlassFrame::new(false), false, false, cx.entity().downgrade())).unwrap();
            assert_eq!((rail.gesture)(window, cx), main.read(cx).history_reading_gesture(ROUTE));
            // Use the actual ScrollHandle to expose the long last row. Production
            // visibility remains Hidden, so headless supplies no follow receipt.
            handle.set_offset(point(px(0.), -handle.max_offset().y));
            for _ in 0..4 { draw(window, cx); }
            let before = handle.offset();
            handle.set_offset(point(px(0.), before.y + px(192.)));
            for _ in 0..4 { draw(window, cx); }
            assert!(handle.offset().y > before.y + px(100.));
            assert!(!frame.borrow().history_marks.is_empty(), "real Root prepaint mounted rail faces");
            let gesture = main.read(cx).history_reading_gesture(ROUTE);
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                position: handle.bounds().center(), delta: ScrollDelta::Pixels(point(px(0.), px(192.))),
                ..Default::default()
            }), cx);
            assert_eq!(main.read(cx).history_reading_gesture(ROUTE), gesture,
                "hidden headless rejects physical input; this test supplies no physical-input receipt");
            eprintln!("real-root-headless rows={ROWS} users={USERS} range={:?} faces={} elapsed_ms={}",
                handle.max_offset().y, frame.borrow().history_marks.len(), start.elapsed().as_millis());
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
#[ignore = "requires a private, active Wayland output named pion-history-test"]
fn full_history_wheel_and_click_place_the_visible_sdk_user() {
    assert_eq!(std::env::var("WAYLAND_DISPLAY").as_deref(), Ok("pion-history-test"));
    const ROUTE: &str = "session:synthetic";
    const USERS: usize = 663;
    const ROWS: usize = USERS * 26;
    let result = Rc::new(Cell::new(false));
    let finished = result.clone();
    gpui_platform::application().run(move |cx| {
        gpui_base::init(cx);
        let frame = ChatFrameState::default();
        let jump = Rc::new(RefCell::new(None));
        let mut main = None;
        let win = cx.open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
            point(px(0.), px(0.)), size(px(900.), px(680.))))), ..Default::default() }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(),
                Picker::default(), false, frame.clone()));
            view.update(cx, |view, cx| {
                view.enable_backend_composer(window, cx);
                view.set_oneiron(true, false, window, cx);
                view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                view.set_topbar_inset(px(91.), cx);
                view.set_history_input(Some(1), false, cx);
                let rows = (0..ROWS).map(|i| BackendRow { render_key: Some(i as u64 + 1),
                    latest_page: true, sdk_id: Some(format!("sdk-{i}")), user: i % 25 == 0 && i <= (USERS - 1) * 25,
                    text: "Synthetic transcript row".into(), message_time: None, turn_time: None,
                    turn_files: None, user_images: None, tool_group: None, reasoning_summary: None }).collect();
                assert!(view.set_backend_chat(ROUTE, rows, BackendHistory::Ready, String::new(), false, None));
                let landmarks = (0..USERS).map(|i| Landmark { entry_id: format!("sdk-{}", i * 25),
                    entry_index: (i * 25) as u64, ordinal: i as u64 + 1, snippet: String::new(),
                    message_timestamp: None }).collect();
                view.set_history_rail(Some(history_rail::Projection { selection: 1, ticket: 3, display_ticket: 3,
                    index: Arc::new(HistoryIndex { landmarks, total: ROWS as u64, leaf_id: None, source_revision: "fixture".into() }),
                    active: history_rail::ActiveEntry::Pending, busy: false, jump: jump.clone() }));
                cx.notify();
            });
            main = Some(view.clone());
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        let main = main.unwrap();
        let win = AnyWindowHandle::from(win);
        let clock = cx.background_executor().clone();
        cx.to_async().spawn(async move |cx| {
            let mut active = false;
            for _ in 0..160 {
                active = win.update(cx, |_, w, _| w.is_visible() && w.is_window_active()).unwrap();
                if active { break; }
                clock.timer(Duration::from_millis(25)).await;
            }
            // Always quit this isolated probe, even on an assertion failure in the async task.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                assert!(active, "a visible, active probe window is required");
                win.update(cx, |_, w, cx| {
                    let draw = |w: &mut Window, cx: &mut App| { w.refresh(); w.draw(cx).clear(cx); };
                    for _ in 0..14 { draw(w, cx); }
                    let (viewport, tail) = main.read(cx).history_viewport(ROUTE).expect("visible transcript");
                    assert!(tail.y < px(-1_000_000.), "the mounted full transcript starts at its true tail");
                    let wheel = |position, dy, w: &mut Window, cx: &mut App|
                        w.dispatch_event(PlatformInput::Scroll(ScrollEvent { position,
                            delta: ScrollDelta::Pixels(point(px(0.), px(dy))), ..Default::default() }), cx);
                    let body = point(viewport.center().x, viewport.top() + px(160.));
                    wheel(body, 192., w, cx);
                    for _ in 0..6 { draw(w, cx); }
                    let (_, manual) = main.read(cx).history_viewport(ROUTE).unwrap();
                    assert!(manual.y > tail.y + px(80.), "physical wheel should leave the tail");
                    // Start a physical mouse detent as the long final turn is still remeasuring.
                    main.update(cx, |v, _| { v.chat.advance_status(1., true, false, None); });
                    let before_line = manual;
                    let g = main.read(cx).history_reading_gesture(ROUTE).unwrap();
                    w.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: body,
                        delta: ScrollDelta::Lines(point(0., 3.)), ..Default::default() }), cx);
                    assert_ne!(main.read(cx).history_reading_gesture(ROUTE), Some(g), "wheel reached the transcript");
                    draw(w, cx);
                    main.update(cx, |v, _| { v.chat.advance_status(1.02, true, false, None); });
                    draw(w, cx);
                    let (_, manual) = main.read(cx).history_viewport(ROUTE).unwrap();
                    assert!(manual.y > before_line.y, "a detent may not disappear during a cold layout");
                    let first_face = || { let snapshot = frame.borrow(); let s = snapshot.history_marks.first().unwrap().surface;
                        assert!(s.y >= 91., "the first rail face must clear the real topbar: y={}", s.y);
                        point(px(s.x + s.width * 0.5), px(s.y + s.height * 0.5)) };
                    wheel(first_face(), 100_000., w, cx); // Scroll the independently owned rail to its start.
                    assert_eq!(main.read(cx).history_viewport(ROUTE).unwrap().1, manual);
                    draw(w, cx);
                    let mark = first_face();
                    let down = w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position: mark,
                        button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position: mark,
                        button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
                    assert!(down.default_prevented, "the button's own hitbox received the press");
                    let intent = jump.borrow_mut().take().expect("native button published the jump");
                    assert_eq!((intent.selection, intent.ticket, intent.entry_id.as_str()), (1, 3, "sdk-0"));
                    main.update(cx, |v, cx| {
                        assert_eq!(v.history_reading_gesture(ROUTE), Some(intent.gesture));
                        v.queue_history_placement(ROUTE, HistoryPlacement::Jump { entry_id: intent.entry_id }, cx);
                    });
                    for _ in 0..12 { draw(w, cx); }
                    let (id, y) = main.read(cx).history_anchor(ROUTE, HistoryEdge::Top).expect("measured exposed row");
                    assert_eq!(id, "sdk-0");
                    assert!(y.abs() <= px(2.));
                    let placed = main.read(cx).history_viewport(ROUTE).unwrap().1.y;
                    assert!(placed > manual.y + px(1_000_000.));
                    eprintln!("synthetic: scale={} detent={:?} first_mark_y={:?} painted_top={y:?}",
                        w.scale_factor(), manual.y - before_line.y, mark.y);
                }).unwrap();
            }));
            finished.set(outcome.is_ok());
            cx.update(|cx| cx.quit());
        }).detach();
    });
    assert!(result.get(), "mounted history probe failed");
}
