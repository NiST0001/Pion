use super::*;
use super::history_scroll_bench::fixture;
use super::super::{BackendRow, BackendScroll, history_rail};
use super::super::super::{BackendHistory, ChatView, MergeRowKey, ReadingRestore, ReadingRestoreAnchor, tool_group_view};
use gpui::{Element, canvas, point, prelude::*, size};
use std::cell::Cell;

fn measured_window(history: &BackendHistoryRows, window: &Window, cx: &App) -> HistoryMeasurements {
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    ms.width = px(588.);
    ms.scale = window.scale_factor();
    ms.oneiron = history.oneiron;
    ms.family = window.text_style().font_family;
    ms.code_family = crate::p4_models::panel_style::CodeFont::family(cx);
    ms
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

// The former dense Bounds vector and linear receipt scans, kept as an oracle.
fn dense_receipts(history: &BackendHistoryRows, rows: &[Bounds<Pixels>], exact: &[bool],
    viewport: Bounds<Pixels>, clip: Bounds<Pixels>, collect_merge: bool,
) -> MeasuredRows {
    let (mut top, mut bottom, mut user) = (None, None, None);
    let (mut any_visible, mut tied) = (false, false);
    let mut merge_rows = Vec::new();
    for (i, entry) in history.rows.iter().enumerate() {
        let row = rows[i];
        let id = entry.sdk_id.as_deref().filter(|id| !id.is_empty());
        if let Some(y) = history_row_relative_y(row, viewport, clip).filter(|_| exact[i]) {
            any_visible = true;
            if let Some(id) = id {
                top.get_or_insert((id, y));
                bottom = Some((id, y));
            }
            if collect_merge && f32::from(y).is_finite()
                && let Some(key) = entry.merge_key() && history.merge_index.unique(key).is_some()
            { merge_rows.push((key, y)); }
        }
        let y = row.top() - viewport.top();
        if entry.user && y <= px(0.) {
            match user {
                Some((_, best)) if y == best => tied = true,
                Some((_, best)) if y < best => {},
                _ => { user = Some((id, y)); tied = false; }
            }
        }
    }
    let anchor = if any_visible && !tied {
        user.and_then(|(id, y)| {
            let id = id?;
            let i = history.unique_sdk_user(id)?;
            let end = rows.iter().take_while(|row| row.top() <= viewport.top()).count().max(i + 1);
            exact[i..end].iter().all(|exact| *exact).then_some((id, y))
        })
    } else { None };
    let owned = |(id, y): (&str, Pixels)| (id.to_owned(), y);
    MeasuredRows { top: top.map(owned), bottom: bottom.map(owned), anchor: anchor.map(owned), any_visible, merge_rows }
}

fn compare(history: &BackendHistoryRows, rows_at: HistoryRowsAt<'_>, viewport: Bounds<Pixels>,
    clip: Bounds<Pixels>, collect_merge: bool,
) -> MeasuredRows {
    let ms = rows_at.measurements;
    let dense: Vec<_> = ms.tops.iter().zip(&ms.heights).map(|(&top, &height)| {
        let mut bounds = Bounds::new(rows_at.origin + point(px(0.), top), size(rows_at.width, height));
        bounds.origin += rows_at.delta;
        bounds
    }).collect();
    for (i, expected) in dense.iter().enumerate() {
        let actual = rows_at.bounds(i);
        for (a, e) in [(actual.origin.x, expected.origin.x), (actual.origin.y, expected.origin.y),
            (actual.size.width, expected.size.width), (actual.size.height, expected.size.height)]
        { assert_eq!(f32::from(a).to_bits(), f32::from(e).to_bits()); }
    }
    let actual = history.measure_rows(rows_at, viewport, clip, collect_merge);
    let expected = dense_receipts(history, &dense, &ms.exact, viewport, clip, collect_merge);
    assert_eq!(actual, expected, "viewport={viewport:?} clip={clip:?}");
    actual
}

fn row(i: usize, user: bool, id: Option<String>) -> BackendRow {
    BackendRow { text: String::new(), user, sdk_id: id, latest_page: true, render_key: Some(i as u64),
        message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: None, reasoning_summary: None }
}

#[test]
fn streaming_wrap_eases_from_the_painted_position_and_yields_to_reading() {
    use std::time::{Duration, Instant};
    let mut state = HistoryViewport { input_enabled: true, ..Default::default() };
    state.enter_follow();
    let pane = size(px(600.), px(400.));
    let start = Instant::now();
    let mut reply = row(2, false, None);
    reply.text = "First".into();
    let step = |state: &mut HistoryViewport, reply: &BackendRow, h: f32, ms| {
        state.follow_growth(reply, px(h), px(h - 400.), pane, 1., start + Duration::from_millis(ms))
    };
    assert_eq!(step(&mut state, &reply, 500., 0), px(0.));
    reply.text.push_str("\nSecond");
    assert_eq!(step(&mut state, &reply, 534., 600), px(34.));
    let lag = step(&mut state, &reply, 534., 630);
    assert!(lag > px(0.) && lag < px(34.));
    reply.text.push_str("\nThird");
    let burst = step(&mut state, &reply, 568., 630);
    assert!((burst - lag - px(34.)).abs() < px(0.001));
    assert!(step(&mut state, &reply, 568., 640) < burst);
    let mut last = burst;
    for ms in (656..=848).step_by(16) {
        let next = step(&mut state, &reply, 568., ms);
        assert!(next <= last);
        last = next;
    }
    assert_eq!(last, px(0.));
    reply.text.push_str("\nFourth");
    assert_eq!(step(&mut state, &reply, 602., 900), px(34.));
    assert!(state.record_input(state.gesture.scope));
    assert_eq!(state.lift_remaining(), px(0.));
    assert!(!state.following);
    state.enter_follow();
    assert_eq!(step(&mut state, &reply, 602., 920), px(0.));
    reply.render_key = Some(3);
    reply.text.push_str("new identity");
    assert_eq!(step(&mut state, &reply, 636., 930), px(0.));
}

#[test]
fn streaming_tail_leaves_manual_scroll_in_charge_through_wraps_and_reversal() {
    use gpui::{ScrollDelta, ScrollEvent, div};
    struct Probe(gpui::ScrollHandle);
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().id("stream").track_scroll(&self.0).overflow_hidden().h(px(320.)).w_full()
                .child(div().h(px(2000.)).flex_none())
        }
    }
    gpui_platform::headless().run(|cx| {
        let mut chat = ChatView::default();
        chat.set_route(false, "stream");
        let mut reply = row(2, false, None);
        reply.text = "First".into();
        chat.set_backend_chat(false, "stream", vec![reply.clone()], BackendHistory::Ready, String::new(), true);
        let scroll = chat.backend_scroll.entry((false, "stream".into())).or_default().clone();
        let handle = &scroll.handle;
        let win = cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe(handle.clone()))).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            handle.set_offset(point(px(0.), px(-640.)));
            scroll.smooth.set_animation_enabled(true);
            for (i, dy) in [3., -3.].into_iter().enumerate() {
                let before = handle.offset();
                {
                    let mut state = chat.history_viewport.borrow_mut();
                    state.input_enabled = true;
                    let scope = state.gesture.scope;
                    assert!(state.record_input(scope));
                    let gesture = state.gesture;
                    state.measured = Some(HistoryGeometry { ready: true, viewport: handle.bounds(), offset: before,
                        max_y: handle.max_offset().y, gesture, top: None, bottom: None,
                        merge_rows: vec![(MergeRowKey::Message(2), px(-300.))],
                        reading: Some(HistoryReadingMeasurement { gesture, anchor: None, at_bottom: false,
                            following: false, clip: handle.bounds() }) });
                }
                let wheel = ScrollEvent { delta: ScrollDelta::Lines(point(0., dy)), ..Default::default() };
                assert!(scroll.smooth.host_wheel(&wheel, window));
                if i == 1 {
                    reply.sdk_id = Some("saved".into());
                    chat.set_backend_chat(false, "stream", vec![reply.clone()], BackendHistory::Ready, String::new(), true);
                }
                assert!(chat.patch_assistant_tail(2, "First\nnext line"));
                assert_eq!(chat.history_viewport.borrow().merge_placement.is_some(), i == 1);
                std::thread::sleep(std::time::Duration::from_millis(2));
                assert!(chat.advance_status(0.1, true, false, None).1);
                let shift = handle.offset().y - before.y;
                assert!(shift.as_f32() * dy > 0.);
                let state = chat.history_viewport.borrow();
                assert!(!state.following);
                if let Some(merge) = &state.merge_placement { assert_eq!(merge.rows[0].1, px(-300.) + shift); }
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn streaming_long_row_keeps_its_scroll_extent_and_remeasures_in_place() {
    let mut user = row(0, true, Some("user".into()));
    user.text = "Question".into();
    let mut reply = row(1, false, None);
    let mut ms = HistoryMeasurements::default();
    let mut state = HistoryViewport { input_enabled: true, latest_page: true, latest_layout: true, ..Default::default() };
    let publish = |ms: &mut HistoryMeasurements, reply: &BackendRow| {
        let rows: TranscriptRows = vec![user.clone(), reply.clone()].into();
        ms.sync(&rows, &MergeRowIndex::new(&rows.base));
    };
    let range = |height: Pixels| (height - px(500.)).max(px(0.));
    publish(&mut ms, &reply);
    ms.set_measured(0, px(74.));
    ms.set_measured(1, px(5000.));
    let scope = state.gesture.scope;
    assert!(state.record_input(scope));
    state.wheel_to_bottom = true;
    assert!(state.wheel_owns_scroll());
    let mut old_tail = -range(ms.extent());
    assert!(state.follow_from_input(true, old_tail, -old_tail));
    assert!(!state.wheel_to_bottom && !state.wheel_owns_scroll());
    for i in 1..=32 {
        reply.text.push_str("more stream text\n");
        if i == 32 { reply.sdk_id = Some("saved-assistant".into()); }
        publish(&mut ms, &reply);
        assert_eq!(ms.next_gap(0..=1), Some(1));
        let admitted = ms.extent();
        let max = range(admitted);
        assert_eq!(-max, old_tail, "publication cannot clamp a long bubble back to its cold height");
        ms.set_measured(1, px(5000. + 18. * i as f32));
        let actual = ms.extent();
        assert_eq!(follow_offset(max, admitted, actual), old_tail);
        old_tail = follow_offset(range(actual), actual, actual);
        assert!(state.following && !state.wheel_owns_scroll());
    }
    // An adopted height above the tail changes the parent's range once. A
    // same-frame shrink may tighten it, without a second trip to the old max.
    ms.invalidate_exact();
    let mut preload = [(0, px(274.))];
    ms.adopt_preload(&mut preload);
    let admitted = ms.extent();
    assert_eq!(follow_offset(range(admitted), admitted, admitted), old_tail - px(200.));
    ms.set_measured(1, px(5046.));
    let actual = ms.extent();
    assert_eq!(follow_offset(range(admitted), admitted, actual), -range(actual));
}

fn reading_publications() -> (crate::reading_session::ReadingRows, crate::reading_session::ReadingRows) {
    use crate::reading_session::{Branch, ReadingRows, ReadingRowsVersion};
    let preview = ReadingRows { selection: 3, branch: Branch { source: "frozen".into(), total: 20,
        leaf: Some("tail-user".into()) }, preview: true, version: None };
    let full = ReadingRows { preview: false, version: Some(ReadingRowsVersion { selection: 3,
        root: 5, display_revision: 9 }), ..preview.clone() };
    (preview, full)
}

#[test]
fn context_upgrade_keeps_the_unpainted_sdk_restore_only_for_its_original_intent() {
    use HistoryReadingPlacementResult::{Applied, Pending, Retired};
    for change in ["none", "unpainted trial", "wheel", "selection", "revision", "total", "leaf"] {
        let (preview, mut full) = reading_publications();
        let mut chat = ChatView::default();
        chat.set_route(false, "route");
        let tail = row(1, true, Some("tail-user".into()));
        chat.publish_backend_chat(false, "route", vec![tail.clone()], BackendHistory::Ready, String::new(), false, Some(preview));
        let gesture = chat.history_reading_gesture("route").unwrap();
        let live = Rc::new(Cell::new(true));
        let placement = || HistoryPlacement::Restore(ReadingRestore { live: live.clone(),
            anchor: Some(ReadingRestoreAnchor { user: "tail-user".into(), relative_y: px(-12.), legacy: false, relay: None }) });
        assert!(chat.queue_history_reading_placement("route", 8, gesture, placement()));
        match change {
            "unpainted trial" => chat.history_viewport.borrow_mut().reading_placement =
                Some((8, ReadingPlacement::Prepared(placement(), Applied))),
            "wheel" => {
                let mut viewport = chat.history_viewport.borrow_mut();
                viewport.input_enabled = true;
                assert!(viewport.record_input(gesture.scope));
            }
            "selection" => full.selection += 1,
            "revision" => full.branch.source.push_str("-new"),
            "total" => full.branch.total += 1,
            "leaf" => full.branch.leaf = Some("new-leaf".into()),
            _ => {},
        }
        chat.publish_backend_chat(false, "route", vec![row(0, true, Some("older".into())), tail],
            BackendHistory::Ready, String::new(), false, Some(full));
        if matches!(change, "none" | "unpainted trial") {
            assert_eq!(chat.take_history_reading_placement("route", 8), Pending);
            assert!(matches!(&chat.history_viewport.borrow().reading_placement,
                Some((8, ReadingPlacement::Pending(target))) if target == &placement()));
        } else {
            assert_eq!(chat.take_history_reading_placement("route", 8), Retired, "{change}");
        }
    }
}

#[test]
fn measured_jump_retargets_from_the_painted_offset_and_releases_input() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let clock = |ms| now + Duration::from_millis(ms);
    let viewport = rect(0., 0., 400., 280.);
    let step = |previous, ms, y, target| HistoryJumpMotion::step(previous, clock(ms),
        point(px(0.), px(y)), px(target), viewport, 1.);
    let (a, first) = step(None, 0, 0., -1200.);
    assert_eq!(a, px(0.));
    let (b, second) = step(first, 120, 0., -1200.);
    assert!(b < a && b > px(-1200.));
    let (c, _) = step(second, 120, f32::from(b), -1000.);
    assert_eq!(b, c, "same-frame remeasurement starts at the displayed pose");
    let (end, done) = step(second, 480, f32::from(b), -1000.);
    assert_eq!(end, px(-1000.));
    assert!(done.is_none());
    let mut state = HistoryViewport { input_enabled: true, jump_motion: second,
        placement: Some(HistoryPlacement::Jump { entry_id: "user".into() }), ..Default::default() };
    assert!(!state.wheel_owns_scroll());
    assert!(state.record_input(state.gesture.scope));
    assert!(state.jump_motion.is_none() && state.placement.is_none() && state.wheel_owns_scroll());
}

#[test]
fn queued_jump_survives_context_upgrade_only_for_the_same_sdk_user_and_source() {
    for change in ["same", "selection", "source", "source with equal rows", "missing user", "ambiguous user", "gesture", "host retirement"] {
        let (preview, mut full) = reading_publications();
        let mut chat = ChatView::default();
        chat.set_route(false, "route");
        let user = row(1, true, Some("tail-user".into()));
        chat.publish_backend_chat(false, "route", vec![user.clone()], BackendHistory::Ready, String::new(), false, Some(preview));
        let jump = || HistoryPlacement::Jump { entry_id: "tail-user".into() };
        chat.queue_history_placement("route", jump());
        assert_eq!(chat.history_viewport.borrow().placement, Some(jump()));
        let mut rows = vec![row(0, true, Some("older".into())), user.clone()];
        match change {
            "selection" => full.selection += 1,
            "source" => full.branch.source.push_str("-new"),
            "source with equal rows" => {
                full.branch.source.push_str("-new");
                rows.remove(0);
            }
            "missing user" => rows[1].user = false,
            "ambiguous user" => rows.push(BackendRow { render_key: Some(2), ..user }),
            "gesture" => {
                let mut viewport = chat.history_viewport.borrow_mut();
                viewport.input_enabled = true;
                let scope = viewport.gesture.scope;
                assert!(viewport.record_input(scope));
            }
            "host retirement" => chat.retire_history_placement(),
            _ => {},
        }
        chat.publish_backend_chat(false, "route", rows, BackendHistory::Ready, String::new(), false, Some(full));
        assert_eq!(chat.history_viewport.borrow().placement, (change == "same").then(jump), "{change}");
        if change == "same" {
            let backend = chat.backend.as_ref().unwrap();
            assert_eq!(backend.merge_index.unique_sdk_user(&backend.rows.base, "tail-user"), Some(1));
        }
    }
}

#[test]
fn history_layout_measured_accepts_a_current_blank_viewport_without_a_reading_receipt() {
    let (_, full) = reading_publications();
    let version = full.version.unwrap();
    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    chat.publish_backend_chat(false, "route", vec![row(0, true, Some("tail-user".into()))],
        BackendHistory::Ready, String::new(), false, Some(full));
    let scroll = BackendScroll::default();
    let handle = scroll.handle.clone();
    chat.backend_scroll.insert((false, "route".into()), scroll);
    let publish_blank = |chat: &ChatView, ready, settled| {
        let mut state = chat.history_viewport.borrow_mut();
        state.input_enabled = settled;
        state.measuring_visible = !settled;
        state.measured = Some(HistoryGeometry { ready, gesture: state.gesture, viewport: handle.bounds(),
            offset: handle.offset(), max_y: handle.max_offset().y, top: None, bottom: None, merge_rows: vec![], reading: None });
        let generation = state.generation;
        state.finish_reading_paint(generation);
    };

    assert!(!chat.history_layout_measured("route"), "no layout yet");
    publish_blank(&chat, true, true);
    assert!(chat.history_layout_measured("route"));
    assert!(!chat.short_history_tail(version.root), "manual reading keeps the current window");
    chat.history_viewport.borrow_mut().enter_follow();
    assert!(chat.short_history_tail(version.root), "a stationary short tail can extend without a wheel event");
    assert!(!chat.short_history_tail(version.root + 1), "wait for the new page to be measured");
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.bottom_clip = Some(rect(0., 0., 600., 400.));
        state.latest_layout = true;
        state.following = false;
    }
    assert!(chat.history_bottom_clip("route", false).is_none());
    assert!(chat.history_bottom_clip("route", true).is_some());
    assert!(chat.history_anchor("route", HistoryEdge::Top).is_none());
    assert!(chat.history_reading_measurement("route").is_none());
    assert!(chat.history_save_measurement("route", version).is_none());
    assert!(!chat.history_layout_measured("other"));

    handle.set_offset(point(px(0.), px(-1.)));
    assert!(!chat.history_layout_measured("route"), "old scroll position");
    publish_blank(&chat, false, true);
    assert!(!chat.history_layout_measured("route"), "settled non-Ready frame");
    publish_blank(&chat, true, false);
    assert!(!chat.history_layout_measured("route"), "physical input during remeasurement is insufficient");
    publish_blank(&chat, true, true);
    let scope = chat.history_reading_gesture("route").unwrap().scope;
    assert!(chat.history_viewport.borrow_mut().record_input(scope));
    assert!(!chat.history_layout_measured("route"), "new gesture even without scroll motion");
    publish_blank(&chat, true, true);
    assert!(chat.history_layout_measured("route"));
    chat.queue_history_placement("route", HistoryPlacement::Top);
    assert!(!chat.history_layout_measured("route"), "placement invalidates geometry");
    publish_blank(&chat, true, true);
    chat.set_route(false, "other");
    chat.set_route(false, "route");
    assert!(!chat.history_layout_measured("route"), "a returning route does not inherit its prior geometry");
}

#[test]
fn reading_save_waits_for_the_published_complete_root_to_paint_even_with_equal_rows() {
    let (preview, full) = reading_publications();
    let version = full.version.unwrap();
    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    let rows = vec![row(0, true, Some("tail-user".into()))];
    chat.publish_backend_chat(false, "route", rows.clone(), BackendHistory::Ready, String::new(), false, Some(preview));
    let old_rows = chat.backend_publication("route").unwrap().0;
    let scroll = BackendScroll::default();
    let handle = scroll.handle.clone();
    chat.backend_scroll.insert((false, "route".into()), scroll);
    let layout = |chat: &ChatView| {
        let mut state = chat.history_viewport.borrow_mut();
        state.input_enabled = true;
        state.measured = Some(HistoryGeometry { ready: true, gesture: state.gesture, viewport: handle.bounds(), offset: handle.offset(),
            top: None, bottom: None, max_y: handle.max_offset().y, merge_rows: vec![],
            reading: Some(HistoryReadingMeasurement { anchor: Some(("tail-user".into(), px(-12.))),
                at_bottom: false, following: false, clip: handle.bounds(), gesture: state.gesture }),
        });
        state.generation
    };
    let preview_frame = layout(&chat);
    chat.history_viewport.borrow_mut().finish_reading_paint(preview_frame);
    assert!(chat.history_reading_measurement("route").is_some());
    assert!(chat.history_save_measurement("route", version).is_none(), "pump can adopt full while preview is still painted");
    assert!(chat.set_history_reading_rows("route", Some(full)));
    assert!(old_rows.ptr_eq(&chat.backend_publication("route").unwrap().0));
    let full_frame = layout(&chat);
    chat.history_viewport.borrow_mut().finish_reading_paint(preview_frame);
    assert!(chat.history_save_measurement("route", version).is_none(), "stale paint cannot admit the new layout");
    chat.history_viewport.borrow_mut().finish_reading_paint(full_frame);
    assert!(chat.history_save_measurement("route", version).is_some());
    for wrong in [crate::reading_session::ReadingRowsVersion { root: version.root + 1, ..version },
        crate::reading_session::ReadingRowsVersion { display_revision: version.display_revision + 1, ..version }]
    {
        assert!(chat.history_save_measurement("route", wrong).is_none());
    }
}

#[test]
fn transcript_input_rearms_follow_only_at_the_verified_tail() {
    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    let latest = row(0, true, Some("user".into()));
    chat.set_backend_chat(false, "route", vec![latest.clone()], BackendHistory::Ready, String::new(), true);
    let clip = rect(0., 0., 600., 400.);
    let scope = chat.history_viewport.borrow().gesture.scope;
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.input_enabled = true;
        state.latest_page = true;
        state.latest_layout = true;
        state.bottom_clip = Some(clip);
        state.enter_follow();
    }
    assert!(chat.history_bottom_clip("route", false).is_none());
    assert_eq!(chat.history_bottom_clip("route", true).map(|(clip, _)| clip), Some(clip));
    {
        let mut state = chat.history_viewport.borrow_mut();
        assert!(state.record_input(scope));
        assert!(state.wheel_owns_scroll());
        // The pagination threshold and passive layout clamping do not follow.
        assert!(!state.follow_from_input(true, px(-960.), px(1000.)));
        assert!(!state.follow_from_input(false, px(-970.), px(970.)));
        assert!(!state.following);
    }
    assert!(chat.history_reading_measurement("route").is_none());
    assert_eq!(chat.history_bottom_clip("route", false).map(|(clip, _)| clip), Some(clip));
    {
        let mut state = chat.history_viewport.borrow_mut();
        assert!(state.follow_from_input(true, px(-970.), px(970.)));
        assert!(!state.wheel_owns_scroll());
    }
    chat.set_backend_chat(false, "route", vec![BackendRow { latest_page: false, ..latest }], BackendHistory::Ready, String::new(), false);
    let mut state = chat.history_viewport.borrow_mut();
    assert!(!state.following);
    assert!(!state.follow_from_input(true, px(-970.), px(970.)), "a page tail is not the conversation tail");
}

#[test]
fn explicit_return_retires_older_navigation_and_hides_during_placement() {
    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    chat.set_backend_chat(false, "route", vec![row(0, true, Some("tail".into()))],
        BackendHistory::Ready, String::new(), true);
    {
        let mut state = chat.history_viewport.borrow_mut();
        state.measuring_visible = true;
        state.latest_page = true;
        state.bottom_clip = Some(rect(0., 0., 600., 400.));
    }
    let (_, previous) = chat.history_bottom_clip("route", false).unwrap();
    assert!(!chat.history_viewport.borrow_mut().request_bottom_follow(true, px(-10.)));
    assert!(chat.history_bottom_clip("route", false).is_none(), "End already targets the tail");
    chat.history_viewport.borrow_mut().pending_bottom_input = None;
    chat.queue_history_placement("route", HistoryPlacement::FollowBottom);
    let current = chat.history_reading_gesture("route").unwrap();
    assert_eq!(current.scope, previous.scope);
    assert_ne!(current.generation, previous.generation);
    assert!(chat.history_bottom_clip("route", false).is_none());
    let mut reply = row(1, false, None);
    reply.text = "live update".into();
    chat.set_backend_chat(false, "route", vec![row(0, true, Some("tail".into())), reply],
        BackendHistory::Ready, String::new(), true);
    assert_eq!(chat.history_viewport.borrow().placement, Some(HistoryPlacement::FollowBottom));
}

#[test]
fn latest_end_and_no_motion_down_survive_measurement_and_live_growth() {
    for end in [true, false] {
        let mut chat = ChatView::default();
        chat.set_route(false, "route");
        let mut reply = row(0, false, None);
        chat.set_backend_chat(false, "route", vec![reply.clone()], BackendHistory::Ready, String::new(), true);
        {
            let mut state = chat.history_viewport.borrow_mut();
            state.selection = Some(1);
            state.measuring_visible = true;
            state.latest_page = true;
            // A short transcript: both the admitted and newly measured range
            // fit the viewport while the height itself still needs readmission.
            state.measuring_tail_max = (!end).then_some(history_scroll_max(px(320.), px(400.)));
            let scope = state.gesture.scope;
            assert!(state.record_input(scope));
            if end {
                assert!(!state.request_bottom_follow(true, px(0.)));
            } else {
                assert!(!state.follow_from_input(true, px(0.), px(0.)));
            }
            assert!(!state.settle_bottom_input(px(0.), px(0.)) && !state.following);
        }
        reply.text = "live output now overflows".into();
        chat.set_backend_chat(false, "route", vec![reply], BackendHistory::Ready, String::new(), true);
        let mut state = chat.history_viewport.borrow_mut();
        let max = history_scroll_max(px(550.), px(400.));
        assert!(!state.settle_bottom_input(px(0.), max));
        state.input_enabled = true;
        state.measuring_visible = false;
        state.latest_layout = true;
        assert!(state.settle_bottom_input(px(0.), max));
        assert!(state.following && !state.wheel_owns_scroll());
        assert!(!state.settle_bottom_input(-max, max), "the input is consumed once");
    }
}

#[test]
fn downward_input_prefers_measured_tail_over_parent_max() {
    for (toward_bottom, y, retains_intent) in [(true, -1000., true), (true, -960., false),
        (false, -1000., false), (true, -1200., false)]
    {
        let mut state = HistoryViewport { selection: Some(7), measuring_visible: true, latest_page: true,
            measuring_tail_max: Some(px(1000.)), ..Default::default() };
        let scope = state.gesture.scope;
        assert!(state.record_input(scope));
        assert!(!state.follow_from_input(toward_bottom, px(y), px(1200.)));
        assert_eq!(matches!(state.current_bottom_input(), Some(BottomInput::Seek)), retains_intent);
        state.invalidate();
        state.latest_layout = true;
        assert_eq!(state.settle_bottom_input(px(y), px(1040.)), retains_intent, "tail can grow before readmission");
    }
}

#[test]
fn deferred_tail_input_rejects_provisional_edges_new_gestures_and_old_pages() {
    let latest = || HistoryViewport { selection: Some(2), measuring_visible: true, latest_page: true, ..Default::default() };
    let (top, end, max) = (px(0.), px(-100.), px(100.));
    let mut state = latest();
    assert!(!state.follow_from_input(true, top, top)); // Provisional zero max.
    state.latest_layout = true;
    assert!(!state.settle_bottom_input(top, max));

    let mut state = latest();
    state.request_bottom_follow(true, end);
    let scope = state.gesture.scope;
    assert!(state.record_input(scope)); // Up, even if the native handle cannot move yet.
    state.latest_layout = true;
    assert!(!state.settle_bottom_input(end, max));

    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    let reply = row(0, false, None);
    chat.set_backend_chat(false, "route", vec![reply.clone()], BackendHistory::Ready, String::new(), true);
    *chat.history_viewport.borrow_mut() = latest();
    chat.history_viewport.borrow_mut().request_bottom_follow(true, end);
    chat.set_backend_chat(false, "route", vec![BackendRow { latest_page: false, ..reply.clone() }],
        BackendHistory::Ready, String::new(), false);
    {
        let mut state = chat.history_viewport.borrow_mut();
        assert!(!state.request_bottom_follow(true, end));
        assert!(state.pending_bottom_input.is_none());
    }
    chat.set_backend_chat(false, "route", vec![reply], BackendHistory::Ready, String::new(), true);
    let mut state = chat.history_viewport.borrow_mut();
    state.latest_page = true;
    state.latest_layout = true;
    assert!(!state.settle_bottom_input(end, max) && !state.following);
}

#[test]
fn middle_click_stats_use_existing_gaps_without_reflow() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let mut user = row(1, true, Some("user".into()));
                user.text = "Question".into();
                user.message_time = Some("2026-11-27 20:19:47 +08:00".into());
                let mut reply = row(2, false, Some("reply".into()));
                reply.text = "Answer".into();
                reply.turn_time = Some("完成时间 · 耗时 1小时5分24秒 · SDK 估算 · $6.515241".into());
                let mut history = fixture(vec![user, reply].into());
                history.viewport.borrow_mut().synthetic_layout = true;
                let viewport = rect(0., 0., 240., 480.);
                let zero = point(px(0.), px(0.));
                let mut baseline = None;
                let cache = history.scroll.measurements.clone();
                cache.borrow_mut().sync(&history.rows, &history.merge_index);
                for shown in [false, true, false] {
                    history.show_metadata = shown;
                    let elements = history.prepaint_rows(viewport, zero, viewport, viewport, viewport,
                        px(0.), zero, window, cx);
                    assert_eq!(elements.len(), if shown { 4 } else { 2 });
                    let mut ms = cache.borrow_mut();
                    let geometry = (ms.extent(), ms.tops().to_vec(), ms.heights.clone());
                    assert_eq!(baseline.get_or_insert_with(|| geometry.clone()), &geometry);
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn pending_end_paints_the_physical_view_until_bounded_tail_measurement_settles() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                const LAST: usize = 159;
                let history = fixture((0..=LAST).map(|i| {
                    let mut row = row(i, true, Some(i.to_string()));
                    row.text = if i == LAST { "The new tail is much taller. ".repeat(150) } else { "Body".into() };
                    row
                }).collect::<Vec<_>>().into());
                // Headless stays hidden; pass synthetic viewport visibility to the layout adapter.
                history.scroll.showed_rows.set(true);
                let viewport = rect(0., 0., 600., 200.);
                let mut ms = measured_window(&history, window, cx);
                let height = history.measure_row(0, ms.width, None, window, cx);
                for i in 0..32 { ms.set_measured(i, height); }
                let physical = -ms.tops()[4];
                // End already reached the parent's old max; the new tail is many screens away.
                {
                    let mut state = history.viewport.borrow_mut();
                    state.latest_page = true;
                    state.measuring_visible = true;
                    let scope = state.gesture.scope;
                    assert!(state.record_input(scope));
                    assert!(!state.request_bottom_follow(true, physical));
                }
                let mut admitted = viewport.size.height - physical;
                assert!(ms.extent() - admitted > viewport.size.height * 10.);
                let offset = point(px(0.), physical);
                let mut waiting_frames = 0;
                window.with_absolute_element_offset(offset, |window| {
                    for _ in 0..12 {
                        let before = ms.exact[32..].iter().filter(|&&exact| exact).count();
                        let bounds = Bounds::new(window.pixel_snap_point(offset), size(viewport.size.width, admitted));
                        let (layouts, elements, settled, occupied) = history.layout_visible(bounds,
                            window.pixel_snap_point(offset), viewport, viewport, viewport, px(0.), &mut ms, true, window, cx);
                        let max = history_scroll_max(occupied, viewport.size.height);
                        let mut state = history.viewport.borrow_mut();
                        state.latest_layout = settled;
                        if settled {
                            assert!(waiting_frames > 0);
                            assert!(state.settle_bottom_input(physical, max));
                            window.with_element_offset(point(px(0.), -max - physical), |window| {
                                assert!(elements.iter().any(|(i, _)| *i == LAST
                                    && history_row_relative_y(layouts.bounds(*i, window), viewport, viewport).is_some()));
                            });
                            return;
                        }
                        assert!(!state.settle_bottom_input(physical, max));
                        assert!(elements.iter().any(|(i, _)| *i < 32
                            && history_row_relative_y(layouts.bounds(*i, window), viewport, viewport).is_some()));
                        let after = layouts.measurements.exact[32..].iter().filter(|&&exact| exact).count();
                        assert!(after <= before + 1, "at most one offscreen tail measurement per waiting frame");
                        admitted = occupied;
                        waiting_frames += 1;
                    }
                    panic!("End never settled");
                });
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn pending_end_settles_during_consecutive_same_height_tail_deltas() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                const LAST: usize = 159;
                let mut rows: Vec<_> = (0..=LAST).map(|i| {
                    let mut row = row(i, i != LAST, (i != LAST).then(|| i.to_string()));
                    row.text = if i == LAST { "Streaming" } else { "Body" }.into();
                    row
                }).collect();
                let mut history = fixture(rows.clone().into());
                // Exercise visible geometry without changing the headless platform's hidden state.
                history.scroll.showed_rows.set(true);
                let viewport = rect(0., 0., 600., 240.);
                let mut ms = measured_window(&history, window, cx);
                let body_height = history.measure_row(0, ms.width, None, window, cx);
                for i in (0..32).chain(LAST - 16..LAST) { ms.set_measured(i, body_height); }
                let tail_height = history.measure_row(LAST, ms.width, None, window, cx);
                ms.set_measured(LAST, tail_height);
                let mut admitted = ms.extent();
                let mut physical = -ms.tops()[4];
                {
                    let mut state = history.viewport.borrow_mut();
                    state.latest_page = true;
                    state.measuring_visible = true;
                    let scope = state.gesture.scope;
                    assert!(state.record_input(scope));
                    assert!(!state.request_bottom_follow(true, physical));
                }
                for frame in 0..5 {
                    if frame == 0 { rows[LAST].text.push_str("\n\nSecond paragraph"); }
                    else { rows[LAST].text.push_str(" x"); }
                    // One earlier gap must also progress despite the recurring tail delta.
                    if frame == 1 { rows[LAST - 1].text.push('.'); }
                    history.rows = rows.clone().into();
                    history.merge_index = Rc::new(MergeRowIndex::new(&history.rows.base));
                    history.generation = history.viewport.borrow_mut().invalidate();
                    assert!(ms.sync(&history.rows, &history.merge_index));
                    assert!(!ms.exact[LAST]);
                    assert_eq!(ms.extent(), admitted);
                    let offset = point(px(0.), physical);
                    window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(viewport.size.width, admitted));
                        let (layouts, elements, settled, occupied) = history.layout_visible(bounds,
                            snapped, viewport, viewport, viewport, px(0.), &mut ms, true, window, cx);
                        if frame == 0 { assert!(occupied > admitted, "the new paragraph must change extent"); }
                        else { assert_eq!(occupied, admitted, "subsequent deltas keep the same height"); }
                        let max = history_scroll_max(occupied, viewport.size.height);
                        let mut state = history.viewport.borrow_mut();
                        state.latest_layout = settled;
                        assert_eq!(settled, frame >= 2, "End must settle while deltas are still arriving");
                        assert_eq!(state.settle_bottom_input(physical, max), frame == 2);
                        assert_eq!(state.following, frame >= 2);
                        if settled {
                            window.with_element_offset(point(px(0.), -max - physical), |window| {
                                for target in [LAST - 1, LAST] {
                                    assert!(elements.iter().any(|(i, _)| *i == target
                                        && history_row_relative_y(layouts.bounds(*i, window), viewport, viewport).is_some()));
                                }
                            });
                            physical = -max;
                        } else {
                            assert!(elements.iter().all(|(i, _)| *i < 32));
                            assert!(elements.iter().any(|(i, _)|
                                history_row_relative_y(layouts.bounds(*i, window), viewport, viewport).is_some()));
                        }
                        assert!(layouts.measurements.exact[32..LAST - 16].iter().all(|&exact| !exact));
                        admitted = occupied;
                    });
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn preload_batches_take_nearest_unknown_rows_from_each_side() {
    let mut ms = HistoryMeasurements::default();
    assert!(ms.preload_candidates(px(0.), px(456.), 0..0, true).is_empty());

    let history = fixture((0..32).map(|i| row(i, false, None)).collect::<Vec<_>>().into());
    ms.sync(&history.rows, &history.merge_index);
    // Four 114 px slots are visible, with three more screens on each side.
    let (top, height) = (ms.tops()[10], px(456.));
    assert!(ms.preload_candidates(top, px(0.), 10..10, true).is_empty());
    assert_eq!(ms.preload_candidates(top, height, 10..14, false), [14, 15]);
    for expected in [[9, 14, 8, 15], [7, 16, 6, 17], [5, 18, 4, 19], [3, 20, 2, 21], [1, 22, 0, 23]] {
        let batch = ms.preload_candidates(top, height, 10..14, true);
        assert_eq!(batch, expected);
        for i in batch {
            ms.set_measured(i, px(96.));
        }
    }
    assert_eq!(ms.preload_candidates(top, height, 10..14, true), [24, 25]);
    for i in [24, 25] { ms.set_measured(i, px(96.)); }
    assert!(ms.preload_candidates(top, height, 10..14, true).is_empty());

    // A short viewport still gets the same nearest-first batch budget.
    ms.invalidate_exact();
    let edge_height = px(100.);
    assert_eq!(ms.preload_candidates(px(0.), edge_height, 0..1, true), [1, 2]);
    let end_top = ms.extent() - edge_height;
    assert_eq!(ms.preload_candidates(end_top, edge_height, 31..32, true), [30, 29]);
}

#[test]
fn preload_band_keeps_overlapping_long_rows_and_caps_tall_viewports() {
    let history = fixture((0..60).map(|i| row(i, false, None)).collect::<Vec<_>>().into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    ms.set_measured(4, px(1600.));
    ms.invalidate_exact(); // Keep the long height as a hint while requiring fresh layout.
    for i in [5].into_iter().chain(10..13).chain(22..53) {
        ms.set_measured(i, px(96.));
    }

    // Row 4 starts 1732 px above the viewport and overlaps both upper bands.
    let top = ms.tops()[6];
    assert_eq!(ms.preload_candidates(top, px(456.), 6..10, true), [4, 13, 14]);
    // A tall viewport admits row 53 at 3534 px but not row 54 at 3648 px.
    assert_eq!(ms.preload_candidates(top, px(1824.), 6..22, true), [4, 53, 3]);
}

#[test]
fn staged_heights_preserve_geometry_until_adoption_and_use_a_row_beyond_the_gutter() {
    let mut rows: Vec<_> = (0..6).map(|i| row(i, false, None)).collect();
    rows[4].render_key = rows[2].render_key; // Row 2 intersects the clip but has no unique key.
    let history = fixture(rows.into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    for i in 1..=3 { ms.set_measured(i, px(96.)); }
    let extent = ms.extent();
    let viewport = rect(0., 235., 100., 200.);
    let mut pending = [(0, px(196.)), (4, px(72.))];
    let receipts = |ms: &HistoryMeasurements, dy| history.measure_rows(HistoryRowsAt { measurements: ms,
        origin: point(px(0.), px(0.)), width: px(100.), delta: point(px(0.), px(dy)) }, viewport, viewport, true);
    assert_eq!(ms.index_at(viewport.top()), 1); // Row 1 ends at 228; the clip begins in its trailing gap.
    assert_eq!(receipts(&ms, 0.).merge_rows, [(MergeRowKey::Message(3), px(125.))]);
    assert_eq!(ms.extent(), extent);
    assert_eq!(ms.next_gap(0..=5), Some(0));

    ms.adopt_preload(&mut pending);
    assert_eq!(ms.extent(), extent + px(76.));
    assert_eq!(receipts(&ms, -100.).merge_rows, [(MergeRowKey::Message(3), px(125.))]);
    assert_eq!(ms.next_gap(0..=5), Some(5));

    ms.rollback_preload(pending.into());
    assert_eq!(ms.extent(), extent);
    assert_eq!(ms.next_gap(0..=5), Some(0));
    assert_eq!(ms.next_gap(1..=5), Some(4));
    assert_eq!(receipts(&ms, 0.).merge_rows, [(MergeRowKey::Message(3), px(125.))]);
}

#[test]
fn preload_rollback_restores_the_reachable_offset_after_viewport_growth() {
    let history = fixture(vec![row(0, true, Some("user".into())), row(1, false, None), row(2, false, None)].into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    ms.set_measured(2, px(100.));
    ms.invalidate_exact();
    ms.set_measured(0, px(1190.));
    ms.set_measured(1, px(42.));
    let old_viewport = rect(0., 0., 600., 400.);
    let offset = point(px(0.), px(-850.));
    let mut state = HistoryViewport { input_enabled: true, selection: Some(7), ..Default::default() };
    let mut preload = HistoryPreload { heights: vec![(2, px(0.))], merge: None, generation: 0,
        gesture: state.gesture, selection: state.selection, following: false, viewport: old_viewport, clip: old_viewport,
        offset, max_y: history_scroll_max(ms.extent(), old_viewport.size.height), window_size: size(px(800.), px(600.)),
        clearance: px(0.), top_inset: px(0.) };
    ms.adopt_preload(&mut preload.heights);
    let admitted_height = ms.extent();
    assert_eq!(preload.max_y, px(1000.));
    assert!(offset.y >= -history_scroll_max(admitted_height, old_viewport.size.height));
    ms.rollback_preload(std::mem::take(&mut preload.heights));
    let restored_height = ms.extent();
    assert_eq!(ms.next_gap(0..=2), Some(2));

    // GPUI's parent already clamped using the warm extent and larger viewport.
    let trial = |state: &HistoryViewport, height: f32| {
        let max = history_scroll_max(admitted_height, px(height));
        let physical = point(offset.x, offset.y.max(-max));
        preload.rollback_y(state, physical, max, history_scroll_max(restored_height, px(height)))
    };
    assert_eq!(trial(&state, 400.), None);
    let restored_y = trial(&state, 500.).unwrap();
    assert_eq!(restored_y, px(-850.)); // -800 with preload, -900 after rollback.
    assert_eq!(clamp_preload_rollback(restored_y, restored_height, px(500.)), restored_y);
    // In the same frame, the trial exposes row 2 and its real height shrinks the range again.
    ms.set_measured(2, px(0.));
    let final_height = ms.extent();
    assert_eq!(history_scroll_max(final_height, px(500.)), px(800.));
    assert_eq!(clamp_preload_rollback(restored_y, final_height, px(500.)), px(-800.));
    assert_eq!(trial(&state, 570.), Some(px(-830.))); // A genuine geometry clamp remains.
    assert_eq!(trial(&state, 1350.), Some(px(-50.))); // The admitted range lost all overflow.
    assert_eq!(preload.rollback_y(&state, point(px(0.), px(-790.)), px(800.), px(900.)), None);
    state.following = true;
    assert_eq!(trial(&state, 500.), None);
    state.following = false;
    state.selection = Some(8);
    assert_eq!(trial(&state, 500.), None);
    state.selection = preload.selection;
    let scope = state.gesture.scope;
    assert!(state.record_input(scope));
    assert_eq!(trial(&state, 500.), None, "newer input wins even at the same clamped offset");
}

#[test]
fn indexed_receipts_match_dense_geometry_through_reflow_and_shifted_trials() {
    let history = fixture((0..257).map(|i| {
        let id = match i % 23 { 0 => None, 1 => Some(String::new()), 2 => Some("ambiguous".into()), _ => Some(i.to_string()) };
        let mut row = row(i, i % 7 == 0, id);
        if i % 31 == 0 { row.render_key = Some(0); }
        row
    }).collect::<Vec<_>>().into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    for pass in 0..3 {
        for i in 0..history.rows.len() {
            if pass != 0 || i % 11 != 2 {
                let height = match i % 9 { 0 => 0., 1 => 489.375, _ => (i % 80) as f32 + 0.125 };
                ms.set_measured(i, px(height));
            }
        }
        if pass == 2 { ms.invalidate_exact(); ms.set_measured(200, px(300.125)); }
        ms.extent();
        let origin = point(px(5.375), px(-8142.125));
        for scale in [1., 1.25, 1.5, 2.] {
            let snap = |y: f32| (y * scale).round() / scale;
            for step in 0..128 {
                let dy = snap(300.3125 - step as f32 * 113.25) - snap(-711.375);
                let at = HistoryRowsAt { measurements: &ms, origin, width: px(173.25), delta: point(px(0.5), px(dy)) };
                let viewport = rect(0., -0.375, 170.75, 279.625);
                let clip = rect(2., if step % 3 == 0 { 18.375 } else { -0.375 }, 170.75, 247.75);
                let clip = history_reading_clip(viewport, clip, px(0.), px([0., 82.375, 259.125][step % 3]));
                compare(&history, at, viewport, clip, step % 2 == 0);
            }
        }
    }
}

#[test]
fn receipt_keeps_same_top_ties_and_never_falls_back_past_unpersisted_or_inexact_user() {
    let history = fixture(vec![row(0, true, Some("saved".into())), row(1, true, Some("next".into())),
        row(2, false, Some("reply".into())), row(3, true, None), row(4, false, Some("live-reply".into()))].into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    for (i, height) in [64., 53., 0., 50., 80.].into_iter().enumerate() { ms.set_measured(i, px(height)); }
    ms.extent();
    let at = HistoryRowsAt { measurements: &ms, origin: point(px(0.), px(2_f32.powi(30))), width: px(100.),
        delta: point(px(0.), px(-2_f32.powi(30))) };
    let viewport = rect(0., 8., 100., 350.);
    // Raise the origin farther so the first two user tops collapse to zero,
    // while the live user still falls below the reference.
    let at = HistoryRowsAt { origin: point(px(0.), px(2_f32.powi(31))), delta: point(px(0.), px(-2_f32.powi(31))), ..at };
    assert_eq!(at.top(0), at.top(1));
    let receipt = compare(&history, at, viewport, viewport, true);
    assert!(receipt.any_visible && receipt.anchor.is_none());
    assert_eq!(receipt.top, Some(("saved".into(), px(-8.))));
    let viewport = rect(0., 260., 100., 200.);
    assert!(compare(&history, at, viewport, viewport, true).anchor.is_none());

    ms.invalidate_exact();
    ms.set_measured(0, px(64.));
    ms.set_measured(2, px(56.));
    ms.extent();
    let at = HistoryRowsAt { measurements: &ms, origin: point(px(0.), px(-122.)), width: px(100.), delta: point(px(0.), px(0.)) };
    let viewport = rect(0., 0., 100., 86.);
    let receipt = compare(&history, at, viewport, viewport, true);
    assert!(receipt.any_visible && receipt.anchor.is_none(), "estimated newer user shadows older measured user");
}

#[test]
fn rail_resamples_at_composer_edge_and_counts_an_exposed_fragment() {
    use history_rail::ActiveEntry::*;
    let history = fixture(vec![row(0, true, Some("first".into())), row(1, false, Some("reply".into())),
        row(2, true, Some("next".into())), row(3, true, None)].into());
    let mut ms = HistoryMeasurements::default();
    ms.sync(&history.rows, &history.merge_index);
    // The first user is offscreen and has only a height hint. The measured
    // reply above the Composer certifies its relative row order at this offset.
    ms.set_measured(1, px(320.));
    ms.set_measured(2, px(64.));
    ms.set_measured(3, px(64.));
    ms.extent();
    let at = HistoryRowsAt { measurements: &ms, origin: point(px(0.), px(-360.)), width: px(100.),
        delta: point(px(0.), px(0.)) };
    let clip = rect(0., 0., 100., 384.);
    let first = Measured(Some("first".into()));
    let next = Measured(Some("next".into()));
    let sample = |top| {
        let turn = history.reading_turn(at, clip, top);
        (turn.rail_entry(), turn.tool_user(Some(99)))
    };
    assert_eq!(sample(Some(at.top(2))), (first.clone(), Some(0)), "row touching the top from below is still covered");
    assert_eq!(sample(Some(at.top(2) + px(0.125))), (next.clone(), Some(2)), "an exposed fragment owns the turn");
    assert_eq!(sample(Some(at.top(2) - px(12.))), (first, Some(0)), "a fold resamples at the same scroll offset");
    assert_eq!(sample(Some(at.top(3) + px(1.))), (Measured(None), Some(3)), "the live key has its own turn before SDK backfill");
    assert_eq!(sample(None), (Pending, Some(99)));
    assert_eq!(sample(Some(clip.top())), (Retired, None));
    assert!(history.measure_rows(at, clip, clip, false).anchor.is_none(), "lamp evidence does not certify a save anchor");

    let scrolled = HistoryRowsAt { delta: point(px(0.), px(-24.)), ..at };
    assert_eq!(history.reading_turn(scrolled, clip, Some(at.top(2))).rail_entry(), next);
    ms.invalidate_exact();
    ms.set_measured(1, px(320.));
    ms.extent();
    let unsettled = HistoryRowsAt { measurements: &ms, origin: point(px(0.), px(-360.)), width: px(100.),
        delta: point(px(0.), px(0.)) };
    assert_eq!(history.reading_turn(unsettled, clip, Some(unsettled.top(2) + px(1.))), HistoryTurnSample::Pending);
}

#[test]
fn drawer_follows_private_turns_without_rail_and_retires_old_actions() {
    let user = |key, sdk: Option<&str>| BackendRow { text: "same prompt".into(), ..row(key, true, sdk.map(str::to_owned)) };
    let tool = |key, owner, call: &str| BackendRow {
        tool_group: Some(Rc::new(tool_group_view::Group::new(tool_group_view::Scope {
            epoch: 1, selection: 1, source: None, leaf: None,
        }, vec![tool_group_view::Call { id: Some(call.into()), name: "read".into(), path: None, parameters: None,
            status: tool_group_view::Status::Success, detail: tool_group_view::Detail::Unavailable, images: None, image_source: None }])
            .with_user_key(owner))), ..row(key, false, None)
    };
    let mut chat = ChatView::default();
    chat.set_route(false, "session-a");
    let publish = |chat: &mut ChatView, rows| chat.set_backend_chat(false, "session-a", rows, BackendHistory::Loading, String::new(), false);
    let a = user(1, Some("sdk-a"));
    let b = user(2, None);
    let c = user(3, None);
    let ta = tool(10, Some(1), "a");
    let tb = tool(11, Some(2), "b");
    assert!(publish(&mut chat, vec![a.clone(), ta.clone()]));
    let scroll = BackendScroll::default();
    let handle = scroll.handle.clone();
    chat.backend_scroll.insert((false, "session-a".into()), scroll);
    let sample = |chat: &ChatView, turn| {
        let mut viewport = chat.history_viewport.borrow_mut();
        viewport.input_enabled = true;
        viewport.rail_layout = Some(HistoryRailLayout {
            pose: HistoryRowPose { origin: Default::default(), width: px(100.), delta: Default::default() },
            clip: handle.bounds(), viewport: handle.bounds(), offset: handle.offset(), max_y: handle.max_offset().y,
            gesture: viewport.gesture, rail_valid: false, turn,
        });
        viewport.generation
    };
    let shown = |chat: &ChatView| {
        let turn = chat.history_viewport.borrow().displayed_user();
        chat.backend.as_ref().unwrap().activities.iter().filter_map(|row| row.tool_group.as_deref())
            .filter(|group| group.belongs_to_turn(turn)).filter_map(|group| group.user_key()).collect::<Vec<_>>()
    };
    let measured = |key| HistoryTurnSample::Measured { sdk_id: None, user_key: key };
    let generation = sample(&chat, measured(Some(1)));
    assert!(chat.apply_activity_turn_sample(generation));
    assert_eq!(shown(&chat), [1], "one user works without any rail projection");
    assert_eq!(chat.history_active_entry("session-a", true), history_rail::ActiveEntry::Retired);
    assert!(publish(&mut chat, vec![a.clone(), ta.clone(), b.clone(), tb, c.clone(), tool(12, None, "unowned")]));
    let pending = sample(&chat, HistoryTurnSample::Pending);
    assert!(!chat.apply_activity_turn_sample(pending));
    assert_eq!(shown(&chat), [1]);
    let original = chat.activity_generation;
    let mounted = chat.backend_publication("session-a").unwrap().0;
    let generation = sample(&chat, measured(Some(2)));
    assert!(!chat.tool_turn_current(Some(1), original), "the paint receipt blocks an old action before the drawer updates");
    assert!(chat.apply_activity_turn_sample(generation));
    assert_eq!(shown(&chat), [2], "the live user with the same text owns a different tool group");
    assert!(chat.tool_turn_current(Some(2), chat.activity_generation));
    assert!(mounted.ptr_eq(&chat.backend_publication("session-a").unwrap().0));
    let generation = sample(&chat, measured(Some(3)));
    assert!(chat.apply_activity_turn_sample(generation));
    assert!(shown(&chat).is_empty(), "the latest user has no tools");
    assert_eq!(chat.backend.as_ref().unwrap().activities.len(), 3, "reconcile retains all groups");
    let generation = sample(&chat, measured(Some(1)));
    assert!(chat.apply_activity_turn_sample(generation));
    assert!(!chat.tool_turn_current(Some(1), original), "returning to a turn only admits new actions");

    for cleared in [measured(None), HistoryTurnSample::Retired] {
        let generation = sample(&chat, cleared);
        assert!(chat.apply_activity_turn_sample(generation));
        let generation = sample(&chat, HistoryTurnSample::Pending);
        assert!(!chat.apply_activity_turn_sample(generation));
        assert!(shown(&chat).is_empty());
        let generation = sample(&chat, measured(Some(1)));
        assert!(chat.apply_activity_turn_sample(generation));
    }
    assert!(publish(&mut chat, vec![a.clone(), ta.clone(), a.clone()]));
    let generation = sample(&chat, HistoryTurnSample::Pending);
    assert!(!chat.apply_activity_turn_sample(generation));
    assert!(shown(&chat).is_empty(), "a duplicate private key invalidates the last display");
    assert!(publish(&mut chat, vec![a.clone(), ta.clone()]));
    let old_frame = sample(&chat, measured(Some(1)));
    assert!(chat.apply_activity_turn_sample(old_frame));
    let groups = chat.backend.as_ref().unwrap().activities.clone();
    chat.set_route(false, "session-b");
    assert!(shown(&chat).is_empty());
    chat.set_route(false, "session-a");
    assert!(Rc::ptr_eq(&groups, &chat.backend.as_ref().unwrap().activities));
    assert!(!publish(&mut chat, vec![a, ta]), "the unchanged document is already mounted");
    let generation = sample(&chat, HistoryTurnSample::Pending);
    assert!(!chat.apply_activity_turn_sample(old_frame));
    assert!(!chat.apply_activity_turn_sample(generation));
    assert!(shown(&chat).is_empty(), "A→B→A waits for new paint even with the same private key");
}

#[test]
fn history_extension_preserves_the_painted_row_during_growth_and_reversal() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let viewport = rect(0., 0., 600., 480.);
                let clearance = px(82.);
                let inset = px(91.);
                let clip = history_reading_clip(viewport, viewport, inset, clearance);
                let mut ms = HistoryMeasurements::default();
                let mut old = point(px(0.), px(-500.));
                let relative_y = px(-21.);
                for (start, end) in [(80, 160), (40, 160), (0, 160), (0, 200), (0, 500)] {
                    let mut history = fixture((start..end).map(|i| BackendRow {
                        text: "Body ".repeat(1 + i % 7 * 8), latest_page: end == 500,
                        ..row(i, true, Some(i.to_string()))
                    }).collect::<Vec<_>>().into());
                    history.top_inset = inset;
                    history.scroll.showed_rows.set(true);
                    history.viewport.borrow_mut().placement = Some(HistoryPlacement::Preserve {
                        entry_id: "84".into(), relative_y,
                    });
                    ms.sync(&history.rows, &history.merge_index);
                    let occupied = history.occupied_height(ms.extent(), clearance);
                    let max = history_scroll_max(occupied, viewport.size.height);
                    old.y = old.y.max(-max);
                    old.y = window.with_absolute_element_offset(old, |window| {
                        let snapped = window.pixel_snap_point(old);
                        let bounds = Bounds::new(viewport.origin + snapped, size(viewport.size.width, occupied));
                        let (layouts, elements, _, _) = history.layout_visible(bounds, snapped,
                            viewport, viewport, clip, clearance, &mut ms, true, window, cx);
                        assert!(elements.iter().any(|(i, _)| *i == 84 - start));
                        let y = history.preserved_origin(history.viewport.borrow().placement.as_ref(),
                            &layouts, viewport, old, max, window).unwrap();
                        window.with_element_offset(point(px(0.), y - old.y), |window| {
                            let actual = layouts.bounds(84 - start, window).top() - history.reading_reference(viewport);
                            assert!((actual - relative_y).abs() <= px(0.5 / window.scale_factor()));
                        });
                        y
                    });
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn measuring_a_distant_turn_keeps_the_reading_window_painted() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let viewport = rect(0., 0., 600., 480.);
                let clearance = px(120.);
                let inset = px(91.);
                let clip = history_reading_clip(viewport, viewport, inset, clearance);
                for source in ["scroll", "delta", "refresh"] {
                    let mut history = fixture((0..40).map(|i| BackendRow {
                        text: if i == 0 { "Long question. ".repeat(240) } else { format!("Reply {i}") },
                        ..row(i, i == 0, Some(i.to_string()))
                    }).collect::<Vec<_>>().into());
                    history.top_inset = inset;
                    history.scroll.showed_rows.set(true);
                    let mut ms = measured_window(&history, window, cx);
                    let anchor = 10;
                    let relative = px(-8.);
                    {
                        let mut state = history.viewport.borrow_mut();
                        state.synthetic_layout = true;
                        if source != "scroll" {
                            ms.set_measured(anchor, history.measure_row(anchor, ms.width, None, window, cx));
                            if source == "delta" {
                                state.merge_placement = Some(MergePlacement { gesture: state.gesture,
                                    rows: vec![(MergeRowKey::Message(anchor as u64), relative)] });
                            } else {
                                state.placement = Some(HistoryPlacement::Preserve {
                                    entry_id: anchor.to_string(), relative_y: relative,
                                });
                            }
                        }
                    }
                    let admitted = history.occupied_height(ms.extent(), clearance);
                    let offset = point(px(0.), relative - ms.tops()[anchor]);
                    *history.scroll.measurements.borrow_mut() = ms;
                    history.scroll.handle.set_offset(offset);
                    let elements = window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(viewport.size.width, admitted));
                        history.prepaint_rows(bounds, snapped, viewport, viewport, clip, clearance, offset, window, cx)
                    });
                    let ms = history.scroll.measurements.borrow();
                    assert!(ms.exact[0] && ms.heights[0] > viewport.size.height * 2.);
                    let painted = HistoryRowsAt { measurements: &ms,
                        origin: history.row_origin(window.pixel_snap_point(history.scroll.handle.offset())),
                        width: ms.width, delta: Default::default() };
                    let expected = (0..history.rows.len()).filter(|&i| history_row_intersects(painted.bounds(i), viewport)).count();
                    assert_eq!(elements.len(), expected, "visible replies skipped on {source}");
                    assert_eq!(painted.top(anchor) - clip.top(), relative, "reading position moved on {source}");
                    assert!(!history.viewport.borrow().following);
                    assert!(!ms.exact[1] && !ms.exact[39], "keep distant rows virtual");
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn scrolling_releases_only_distant_entities_and_keeps_measured_slots() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let viewport = rect(0., 0., 600., 480.);
                let mut history = fixture((0..100).map(|i| BackendRow {
                    text: format!("**reply {i}**"), ..row(i, false, Some(i.to_string()))
                }).collect::<Vec<_>>().into());
                history.viewport.borrow_mut().synthetic_layout = true;
                history.scroll.showed_rows.set(true);
                *history.scroll.measurements.borrow_mut() = measured_window(&history, window, cx);
                let mut paint = |history: &BackendHistoryRows, i: usize| {
                    let mut ms = history.scroll.measurements.borrow_mut();
                    let height = history.occupied_height(ms.extent(), px(0.));
                    let offset = point(px(0.), -ms.tops()[i]);
                    drop(ms);
                    history.scroll.handle.set_offset(offset);
                    window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(viewport.size.width, height));
                        let elements = history.prepaint_rows(bounds, snapped, viewport, viewport, viewport,
                            px(0.), offset, window, cx);
                        assert!(!elements.is_empty());
                    });
                };
                let scroll = |history: &BackendHistoryRows| {
                    let mut state = history.viewport.borrow_mut();
                    state.input_enabled = true;
                    let scope = state.gesture.scope;
                    assert!(state.record_input(scope));
                };
                paint(&history, 0);
                let first = history.entities.borrow()[&0].entity_id();
                let height = history.scroll.measurements.borrow().heights[0];
                scroll(&history);
                paint(&history, 5);
                assert_eq!(history.entities.borrow()[&0].entity_id(), first, "the buffer keeps nearby rows");
                // A new parent extent may clamp the handle without a scroll event.
                paint(&history, 55);
                assert_eq!(history.entities.borrow()[&0].entity_id(), first, "reflow must keep resident rows");
                scroll(&history);
                paint(&history, 60);
                assert!(!history.entities.borrow().contains_key(&0));
                let far = history.entities.borrow()[&60].entity_id();
                {
                    let mut ms = history.scroll.measurements.borrow_mut();
                    assert!(ms.exact[0] && ms.evicted.contains_key(&0));
                    assert_eq!(ms.heights[0], height);
                    assert_eq!(history.rows[0].text, "**reply 0**");
                    let top = ms.tops()[1];
                    assert_eq!(ms.preload_candidates(top, viewport.size.height, 1..5, true)[0], 0);
                }
                // The first frame after reattachment may correct the offset.
                history.viewport.borrow_mut().retire();
                history.generation = history.viewport.borrow().generation;
                paint(&history, 0);
                assert_eq!(history.entities.borrow()[&60].entity_id(), far);
                assert_ne!(history.entities.borrow()[&0].entity_id(), first);
                assert!(!history.scroll.measurements.borrow().evicted.contains_key(&0));
                scroll(&history);
                paint(&history, 1);
                assert!(!history.entities.borrow().contains_key(&60));
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn returning_routes_keep_the_tail_or_the_first_visible_sdk_row_on_the_first_frame() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let viewport = rect(0., 0., 600., 480.);
                let clearance = px(146.);
                let inset = px(91.);
                let clip = history_reading_clip(viewport, viewport, inset, clearance);
                let mut chat = ChatView::default();
                let select = |chat: &mut ChatView, route: &str, revision, end, cx: &mut App| {
                    chat.set_route(false, route);
                    chat.set_history_input(Some(revision), false, cx);
                    let rows = (0..end).map(|i| BackendRow {
                        text: format!("**{route}** reply {i}"), ..row(i, i % 2 == 0, Some(format!("{route}-{i}")))
                    }).collect();
                    chat.set_backend_chat(false, route, rows, BackendHistory::Ready, String::new(), false);
                    chat.backend_scroll.entry((false, route.into())).or_default().clone()
                };
                for (route, revision) in [("a", 1), ("b", 2)] {
                    let scroll = select(&mut chat, route, revision, 20, cx);
                    scroll.showed_rows.set(true);
                    scroll.handle.set_offset(point(px(0.), px(-1200.)));
                    chat.history_viewport.borrow_mut().enter_follow();
                }
                let mut cached_message = None;
                for (route, revision, tail) in [("a", 3, true), ("b", 4, true), ("a", 5, false)] {
                    let scroll = select(&mut chat, route, revision, 21, cx);
                    let mut history = fixture(chat.backend.as_ref().unwrap().rows.clone());
                    history.top_inset = inset;
                    history.scroll = scroll;
                    history.entities = history.scroll.entities.clone();
                    history.viewport = chat.history_viewport.clone();
                    history.generation = history.viewport.borrow().generation;
                    history.viewport.borrow_mut().synthetic_layout = true;
                    if revision == 5 {
                        // Even a transient empty parent extent must not lose the SDK anchor.
                        history.scroll.handle.set_offset(Default::default());
                        assert_eq!(Some(history.entities.borrow()[&20].entity_id()), cached_message);
                    }
                    let mut ms = history.scroll.measurements.borrow_mut();
                    ms.sync(&history.rows, &history.merge_index);
                    let admitted = history.occupied_height(ms.extent(), clearance);
                    drop(ms);
                    let offset = history.scroll.handle.offset();
                    let elements = window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(viewport.size.width, admitted));
                        history.prepaint_rows(bounds, snapped, viewport, viewport, clip, clearance, offset, window, cx)
                    });
                    assert!(!elements.is_empty());
                    let ms = history.scroll.measurements.borrow();
                    let y = history.scroll.handle.offset().y + inset;
                    let mut state = history.viewport.borrow_mut();
                    assert_eq!(state.following, tail, "{route} revision {revision}");
                    if tail {
                        assert_eq!(y + ms.tops[20] + ms.heights[20], clip.bottom() - px(14.));
                    } else {
                        assert_eq!(y + ms.tops[6], clip.top() - px(8.));
                    }
                    if revision == 3 {
                        cached_message = Some(history.entities.borrow()[&20].entity_id());
                        // Hiding a pane releases atlas allocations, not the parsed message rows.
                        let image = std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(image::RgbaImage::new(1, 1))]));
                        chat.history_image_atlas.borrow_mut().insert(image.id, image);
                        chat.retire_history_images(window);
                        assert!(chat.history_image_atlas.borrow().is_empty());
                        assert!(history.entities.borrow().contains_key(&20));
                        state.begin_navigation(true);
                        let handle = &history.scroll.handle;
                        handle.set_offset(point(px(0.), px(-8.) - ms.tops[6]));
                        state.measured = Some(HistoryGeometry { ready: true, gesture: state.gesture, viewport: handle.bounds(),
                            offset: handle.offset(), max_y: handle.max_offset().y, top: Some(("a-6".into(), px(-8.))),
                            bottom: None, reading: None, merge_rows: vec![] });
                    }
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn code_blocks_preserve_toolbar_height_first_tail_and_upward_scroll() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let viewport = rect(0., 0., 600., 480.);
                let clearance = px(120.);
                for first in [true, false] {
                    let mut history = fixture((0..12).map(|i| BackendRow {
                        text: if i == 6 { format!("```text\n{}```\n\n```\nend\n```", "test line\n".repeat(60)) }
                            else { format!("Message {i}") },
                        ..row(i, i != 6, Some(i.to_string()))
                    }).collect::<Vec<_>>().into());
                    history.row_actions = true;
                    history.top_inset = px(91.);
                    let clip = history_reading_clip(viewport, viewport, history.top_inset, clearance);
                    let mut ms = measured_window(&history, window, cx);
                    let inert = history.measure_row(6, ms.width, None, window, cx);
                    history.links = Some(Rc::new(crate::chat_view::MarkdownLinkScope { epoch: 1,
                        selection: crate::backend_chat::Selection { route: "a".into(), revision: 1,
                            target: pion_native_dev::conversation_state::ConversationTarget::new_session("/w".into()) },
                        history_revision: None, branch_leaf: None }));
                    let active = history.render_row(6, false, None, window, cx).layout_as_root(size(
                        gpui::AvailableSpace::Definite(ms.width), gpui::AvailableSpace::MinContent), window, cx);
                    assert_eq!(inert, active.height);
                    assert!(inert > viewport.size.height);
                    history.scroll.showed_rows.set(!first);
                    history.viewport.borrow_mut().synthetic_layout = true;
                    if !first {
                        history.viewport.borrow_mut().direction = Some(HistoryEdge::Top);
                        ms.set_measured(7, history.measure_row(7, ms.width, None, window, cx));
                    }
                    let offset = point(px(0.), if first { px(0.) } else { px(35.) - ms.tops()[7] });
                    let admitted = history.occupied_height(ms.extent(), clearance);
                    *history.scroll.measurements.borrow_mut() = ms;
                    history.scroll.handle.set_offset(offset);
                    window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(viewport.size.width, admitted));
                        history.prepaint_rows(bounds, snapped, viewport, viewport, clip, clearance, offset, window, cx)
                    });
                    let mut ms = history.scroll.measurements.borrow_mut();
                    let y = history.scroll.handle.offset().y;
                    if first {
                        assert_eq!(y + history.occupied_height(ms.extent(), clearance), viewport.size.height);
                    } else {
                        assert_eq!(y + ms.tops()[7], px(35.));
                    }
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn waiting_tail_stays_on_screen_when_a_preceding_row_gains_height() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let mut history = fixture((0..12).map(|i| BackendRow {
                    text: if i == 10 { "Earlier answer. ".repeat(240) } else { format!("Message {i}") },
                    ..row(i, i != 10, Some(i.to_string()))
                }).collect::<Vec<_>>().into());
                history.top_inset = px(91.);
                history.scroll.showed_rows.set(true);
                history.viewport.borrow_mut().synthetic_layout = true;
                history.viewport.borrow_mut().enter_follow();
                let viewport = rect(0., 0., 600., 480.);
                let clearance = px(120.);
                let clip = history_reading_clip(viewport, viewport, history.top_inset, clearance);
                let cache = &history.scroll.measurements;
                let mut ms = measured_window(&history, window, cx);
                // The question was already painted; a refreshed row above it still has its hint.
                ms.set_measured(11, history.measure_row(11, ms.width, None, window, cx));
                let admitted = history.occupied_height(ms.extent(), clearance);
                *cache.borrow_mut() = ms;
                let offset = point(px(0.), viewport.size.height - admitted);
                let snapped = window.pixel_snap_point(offset);
                history.scroll.handle.set_offset(offset);
                let elements = window.with_absolute_element_offset(offset, |window| {
                    let bounds = Bounds::new(snapped, size(viewport.size.width, admitted));
                    history.prepaint_rows(bounds, snapped, viewport, viewport, clip, clearance, offset, window, cx)
                });
                let mut ms = cache.borrow_mut();
                assert!(history.occupied_height(ms.extent(), clearance) - admitted > viewport.size.height);
                let y = history.scroll.handle.offset().y + history.top_inset + ms.tops()[11];
                assert_eq!(y + ms.heights[11], clip.bottom() - px(14.), "waiting must keep the question in place");
                assert_eq!(elements.len(), 2, "the long reply and the last question both prepaint");

                // Replay the parent layout with its new extent, no gesture or token.
                let actual = history.occupied_height(ms.extent(), clearance);
                let offset = history.scroll.handle.offset();
                assert_eq!(offset.y, viewport.size.height - actual);
                window.with_absolute_element_offset(offset, |window| {
                    let snapped = window.pixel_snap_point(offset);
                    let bounds = Bounds::new(snapped, size(viewport.size.width, actual));
                    let (layouts, rows, settled, next) = history.layout_visible(bounds, snapped,
                        viewport, viewport, clip, clearance, &mut ms, true, window, cx);
                    assert!(settled && next == actual);
                    assert_eq!(layouts.bounds(11, window).bottom(), clip.bottom() - px(14.));
                    assert_eq!(rows.last().unwrap().0, 11);
                });
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn divider_reflow_keeps_visible_messages_on_every_drag_frame() {
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                for following in [false, true] {
                    let mut history = fixture((0..12).map(|i| BackendRow {
                        text: if i == 0 || (following && i == 10) { "Long message before the anchor. ".repeat(130) }
                            else { format!("Message {i}") },
                        ..row(i, true, Some(i.to_string()))
                    }).collect::<Vec<_>>().into());
                    history.top_inset = px(91.);
                    history.scroll.showed_rows.set(true);
                    history.viewport.borrow_mut().synthetic_layout = true;
                    history.viewport.borrow_mut().following = following;
                    let cache = history.scroll.measurements.clone();
                    let clearance = px(80.);
                    let mut offset = {
                        let mut ms = measured_window(&history, window, cx);
                        for i in 0..history.rows.len() {
                            ms.set_measured(i, history.measure_row(i, px(588.), None, window, cx));
                        }
                        let y = if following { px(480.) - history.occupied_height(ms.extent(), clearance) }
                            else { -ms.tops()[1] - px(8.) };
                        *cache.borrow_mut() = ms;
                        point(px(0.), y)
                    };
                    for width in [300., 740., 320., 600.] {
                        let viewport = rect(0., 0., width, 480.);
                        let clip = history_reading_clip(viewport, viewport, history.top_inset, clearance);
                        let admitted = history.occupied_height(cache.borrow_mut().extent(), clearance);
                        let snapped = window.pixel_snap_point(offset);
                        let bounds = Bounds::new(snapped, size(px(width), admitted));
                        history.scroll.handle.set_offset(offset);
                        let elements = window.with_absolute_element_offset(offset, |window| {
                            history.prepaint_rows(bounds, snapped, viewport, viewport, clip, clearance, offset, window, cx)
                        });
                        let mut ms = cache.borrow_mut();
                        let actual = history.occupied_height(ms.extent(), clearance);
                        assert!((actual - admitted).abs() > viewport.size.height, "fixture must rewrap by a screen");
                        offset = history.scroll.handle.offset();
                        let expected = if following { viewport.size.height - actual } else { -ms.tops()[1] - px(8.) };
                        assert!((offset.y - expected).abs() <= px(1.), "width {width}, follow {following}: {offset:?} vs {expected:?}");
                        let visible = HistoryRowsAt { measurements: &ms, origin: history.row_origin(window.pixel_snap_point(offset)),
                            width: px(width - 12.), delta: point(px(0.), px(0.)) };
                        let count = (0..history.rows.len()).filter(|&i| history_row_intersects(visible.bounds(i), viewport)).count();
                        assert!(count > 0);
                        assert_eq!(elements.len(), count, "no missing visible rows on drag");
                        let state = history.viewport.borrow();
                        assert_eq!(state.following, following);
                        assert!(state.measured.is_none() && !state.reading_painted);
                    }
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn scrollable_header_inset_preserves_first_row_tail_and_sdk_restore() {
    use HistoryReadingPlacementResult::Applied;
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, cx| {
                let rows: TranscriptRows = (0..10).map(|i| BackendRow { text: "Body".into(),
                    ..row(i, true, Some(i.to_string())) }).collect::<Vec<_>>().into();
                for inset in [0., 91.] {
                    let mut history = fixture(rows.clone());
                    history.top_inset = px(inset);
                    history.scroll.showed_rows.set(true);
                    let viewport = rect(0., 91. - inset, 600., 280. + inset);
                    let clearance = px(60.);
                    let reading_clip = history_reading_clip(viewport, viewport, history.top_inset, clearance);
                    assert_eq!(reading_clip, rect(0., 91., 600., 220.));
                    let mut ms = measured_window(&history, window, cx);
                    let height = history.measure_row(0, px(588.), None, window, cx);
                    for i in 0..history.rows.len() { ms.set_measured(i, height); }
                    let extent = ms.extent();
                    let occupied = history.occupied_height(extent, clearance);
                    assert_eq!(occupied, extent + clearance + px(inset));
                    let expected_max = history_scroll_max(extent + clearance, px(280.));
                    assert_eq!(history_scroll_max(occupied, viewport.size.height), expected_max);

                    let mut state = history.viewport.borrow_mut();
                    state.placement = Some(HistoryPlacement::Top);
                    drop(state);
                    let zero = point(px(0.), px(0.));
                    let bounds = Bounds::new(viewport.origin, size(viewport.size.width, occupied));
                    window.with_absolute_element_offset(zero, |window| {
                        let (layouts, elements, settled, actual) = history.layout_visible(bounds, zero,
                            viewport, viewport, reading_clip, clearance, &mut ms, true, window, cx);
                        assert!(settled && elements.first().is_some_and(|(i, _)| *i == 0));
                        assert_eq!(actual, occupied);
                        assert_eq!(layouts.bounds(0, window).top(), px(109.));
                        assert_eq!(layouts.bounds(0, window).size.height, height);
                        assert_eq!(layouts.measurements.tops[0], px(18.));
                    });

                    {
                        let mut state = history.viewport.borrow_mut();
                        state.placement = None;
                        state.latest_page = true;
                        state.measuring_visible = true;
                        assert!(!state.request_bottom_follow(true, px(0.)));
                    }
                    window.with_absolute_element_offset(zero, |window| {
                        let (layouts, elements, settled, actual) = history.layout_visible(bounds, zero,
                            viewport, viewport, reading_clip, clearance, &mut ms, true, window, cx);
                        assert!(settled, "End can use the true already-admitted tail range");
                        let max = history_scroll_max(actual, viewport.size.height);
                        let mut state = history.viewport.borrow_mut();
                        state.latest_layout = settled;
                        assert!(state.settle_bottom_input(px(0.), max) && state.following);
                        drop(state);
                        assert_eq!(follow_offset(max, occupied, actual), -expected_max);
                        window.with_element_offset(point(px(0.), -max), |window| {
                            let last = history.rows.len() - 1;
                            assert!(elements.iter().any(|(i, _)| *i == last));
                            let tail = layouts.bounds(last, window);
                            assert_eq!(tail.bottom(), reading_clip.bottom() - px(14.));
                        });
                    });

                    // At this offset row 0 is wholly under the header; row 1
                    // is exposed. Its predecessor still belongs in replay.
                    history.viewport.borrow_mut().following = false;
                    let offset = point(px(0.), -(height + px(28.)));
                    window.with_absolute_element_offset(offset, |window| {
                        let snapped = window.pixel_snap_point(offset);
                        let scrolled = Bounds::new(viewport.origin + snapped, bounds.size);
                        let (layouts, elements, settled, _) = history.layout_visible(scrolled, snapped,
                            viewport, viewport, reading_clip, clearance, &mut ms, true, window, cx);
                        assert!(settled);
                        let first = layouts.bounds(0, window);
                        assert_eq!(history_row_relative_y(first, viewport, viewport).is_some(), inset > 0.);
                        if inset > 0. { assert!(elements.iter().any(|(i, _)| *i == 0)); }
                        let sample = history.measure_rows(layouts.at(window), viewport, reading_clip, true);
                        assert_eq!(sample.top, Some(("1".into(), px(8.))));
                        assert_eq!(sample.anchor, Some(("0".into(), px(18.) + offset.y)));
                        let restore = HistoryPlacement::Restore(ReadingRestore { live: Rc::new(Cell::new(true)),
                            anchor: Some(ReadingRestoreAnchor { user: "0".into(), relative_y: px(-30.), legacy: false, relay: None }) });
                        assert_eq!(history.resolve_reading_placement(&restore, &layouts, viewport, reading_clip, offset,
                            expected_max, window), (Some(px(-48.)), Applied));
                    });
                }
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn rail_reads_the_same_frame_composer_clip_in_paint() {
    use history_rail::ActiveEntry::*;
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, _, _| {
                [0., 91.].map(|inset| {
                    let mut history = fixture(vec![row(0, true, Some("first".into())),
                        row(1, true, Some("next".into()))].into());
                    history.top_inset = px(inset);
                    let top = Rc::new(Cell::new(None));
                    let reads = Rc::new(Cell::new(0));
                    history.composer_top = Some(Rc::new({
                        let (top, reads) = (top.clone(), reads.clone());
                        move || { reads.set(reads.get() + 1); top.get() }
                    }));
                    let viewport = rect(0., 91. - inset, 200., 209. + inset);
                    let clip = history_reading_clip(viewport, viewport, history.top_inset, px(0.));
                    let pose = HistoryRowPose { origin: history.row_origin(viewport.origin), width: px(160.), delta: Default::default() };
                    let mut ms = history.scroll.measurements.borrow_mut();
                    ms.sync(&history.rows, &history.merge_index);
                    for i in 0..2 { ms.set_measured(i, px(64.)); }
                    ms.extent();
                    let at = HistoryRowsAt { measurements: &ms, origin: pose.origin, width: pose.width, delta: pose.delta };
                    let next_top = at.top(1);
                    drop(ms);
                    let mut state = history.viewport.borrow_mut();
                    state.input_enabled = true;
                    state.rail_layout = Some(HistoryRailLayout { pose, clip, viewport, offset: Default::default(),
                        max_y: px(0.), gesture: state.gesture, rail_valid: true, turn: HistoryTurnSample::Pending });
                    drop(state);
                    (history, top, reads, next_top)
                })
            }, |bounds, probes, window, cx| {
                for (mut history, top, reads, next_top) in probes {
                    assert_eq!(reads.get(), 0);
                    for (edge, expected, user_key) in [(next_top, "first", 0), (next_top + px(0.125), "next", 1)] {
                        // Simulate the Composer sibling publishing its new clip
                        // after the transcript prepaint, with no scroll change.
                        top.set(Some(edge));
                        history.paint(None, None, bounds, &mut (px(0.), None), &mut Vec::new(), window, cx);
                        let state = history.viewport.borrow();
                        let turn = &state.rail_layout.as_ref().unwrap().turn;
                        assert_eq!(turn.rail_entry(), Measured(Some(expected.into())));
                        assert_eq!(turn.tool_user(None), Some(user_key));
                    }
                    assert_eq!(reads.get(), 2);
                }
            }).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn restore_trials_keep_geometry_frozen_and_use_the_correct_clearance_reference() {
    use HistoryReadingPlacementResult::*;
    struct Probe;
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            canvas(|_, window, _| {
                let history = fixture(vec![row(0, true, Some("user".into())), row(1, false, Some("reply".into())),
                    row(2, false, Some("later".into())), row(3, true, None)].into());
                let mut ms = HistoryMeasurements::default();
                ms.sync(&history.rows, &history.merge_index);
                for i in [0, 1, 3] { ms.set_measured(i, px(82.)); }
                ms.extent();
                let viewport = rect(0., 0., 200., 200.);
                let clip = history_reading_clip(viewport, viewport, px(0.), px(70.));
                let live = Rc::new(Cell::new(true));
                let restore = |y, legacy, relay| HistoryPlacement::Restore(ReadingRestore {
                    live: live.clone(), anchor: Some(ReadingRestoreAnchor { user: "user".into(), relative_y: px(y), legacy, relay }),
                });
                let old = point(px(0.), px(-5.25));
                window.with_absolute_element_offset(old, |window| {
                    let layouts = HistoryLayouts { measurements: &ms, origin: point(px(0.), window.pixel_snap(old.y)),
                        width: px(100.), snapped_offset: window.pixel_snap_point(old), jump_step: None, reflow: None };
                    let frozen = layouts.bounds(0, window);
                    let resolve = |target, clip, max, window: &mut Window| history.resolve_reading_placement(
                        &target, &layouts, viewport, clip, old, px(max), window);
                    assert_eq!(resolve(restore(-20., false, None), clip, 300., window), (Some(px(-38.)), Applied));
                    let legacy_reference = 0.38 * 130.;
                    assert_eq!(resolve(restore(-100., true, None), clip, 300., window),
                        (Some(px(legacy_reference - 100. - 18.)), Applied));
                    assert_eq!(layouts.bounds(0, window), frozen);
                    let clipped = rect(0., 5., 200., 125.);
                    assert_eq!(resolve(restore(-20., false, None), clipped, 300., window), (None, Pending));
                    assert_eq!(resolve(restore(-201., false, None), clip, 300., window), (None, Pending));
                    let relay = ReadingRelay { entry: "reply".into(), relative_y: px(80.), height: px(82.),
                        viewport, clip, scale: window.scale_factor() };
                    assert_eq!(resolve(restore(-20., false, Some(relay.clone())), clip, 300., window), (Some(px(-38.)), Applied));
                    assert_eq!(resolve(restore(-20., false, Some(relay)), history_reading_clip(viewport, viewport, px(0.), px(71.)), 300., window),
                        (None, Unattainable));
                    let (None, Extend(HistoryEdge::Bottom, candidates)) = resolve(restore(-125., false, None), clip, 50., window)
                        else { panic!("expected forward relay"); };
                    assert_eq!(candidates.iter().map(|relay| (relay.entry.as_str(), relay.relative_y)).collect::<Vec<_>>(),
                        vec![("user", px(-125.)), ("reply", px(-25.))]);
                    live.set(false);
                    assert_eq!(resolve(restore(-20., false, None), clip, 300., window), (None, Retired));
                    assert_eq!(layouts.bounds(0, window), frozen);
                });
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(|cx| {
        cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Probe)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
