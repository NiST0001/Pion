use super::*;
use crate::composer_view::{ComposerBounds, composer_shell};
use gpui::{AnyWindowHandle, Context, Entity, Render, WindowBounds, WindowOptions, point, size};
use pion_raytrace_lab::ui_material::UiLightShape;

struct FoldLayout {
    chat: ChatView,
    header: f32,
    editor: f32,
    frame: ChatFrameState,
    shell: ComposerBounds,
    footer: Rc<RefCell<Bounds<Pixels>>>,
    forced: bool,
    blocked: bool,
    header_effects: bool,
    drawer_effects: bool,
    picker_detail: Option<f32>,
}

impl Render for FoldLayout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Mirror the measured-area budget; the editor stand-in has its already-measured height.
        let available = window.viewport_size().height.as_f32() - 91.;
        let bottom = (available - 102. - self.header - 8.).clamp(1., 24.);
        let mut space = self.chat.status_space(self.header, available - bottom - self.header - self.editor);
        if let Some(picker_detail) = self.picker_detail { space.picker_detail = picker_detail; }
        let frame = ChatGlassFrame::new(true);
        // Keep transcript layout without a live owner for link activation.
        let history = self.chat.transcript(&ChatGlassFrame::new(false), self.forced, self.blocked,
            gpui::WeakEntity::new_invalid());
        let mut status = self.chat.render(&frame, self.forced, self.blocked, space, self.header_effects, self.drawer_effects, window, cx,
            |_, _, _| {}, |_, _, _, _| {}, |_, _, _, _| {}, None);
        assert!(status.style().background.is_none());
        let footer = self.footer.clone();
        let editor = canvas(move |bounds, _, _| *footer.borrow_mut() = bounds, |_, _, _, _| {})
            .w_full().h(px(self.editor)).flex_shrink_0();
        // Require a fresh global measurement even on same-size redraws.
        *self.shell.borrow_mut() = None;
        let shape = ComposerShape::new(self.header);
        let shell = composer_shell(self.shell.clone(), self.forced, shape, Some(status.into_any_element()), editor);
        frame.finish(div().size_full().flex().flex_col()
            .child(div().h(px(91.)).flex_none())
            .child(div().flex_1().min_h(px(0.)).flex().flex_col().items_center()
                .px(px(24.)).pb(px(bottom)).overflow_hidden()
                .child(div().w_full().min_h(px(0.)).flex_1().flex().flex_col().justify_end()
                    .child(history).child(shell))), self.frame.clone())
    }
}

#[test]
fn completion_disclosure_retires_without_changing_manual_detail() {
    let mut chat = ChatView::default();
    chat.set_route(false, "local-a");
    chat.status_immediate = true;
    assert!(chat.set_slash_detail(true));
    assert!(chat.view().disclosure.open);
    assert!(!chat.persistent_detail_requested());
    assert!(chat.set_slash_detail(false));
    assert_eq!(chat.view().disclosure.amount, 0.);

    chat.toggle_detail();
    assert!(chat.persistent_detail_requested());
    assert!(chat.set_slash_detail(true));
    assert!(chat.set_slash_detail(false));
    assert_eq!(chat.view().disclosure.amount, 1.);
    chat.set_slash_detail(true);
    chat.set_route(false, "local-b");
    chat.set_route(false, "local-a");
    assert!(chat.persistent_detail_requested());
    assert!(!chat.slash_detail_requested());
}

#[test]
fn cold_status_fold_keeps_the_measured_footer_and_detail_insets_stable() {
    // Headless windows lay out synchronously on open, with no desktop window or GPU.
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        assert_eq!([HEADER_HEIGHT, COMPACT_HEADER_HEIGHT, CAP_CLEARANCE], [52., 38., 6.]);
        for (width, height, header, editor, bottom, detail) in [
            (768., 600., HEADER_HEIGHT, 102., 24., 126.), // Complete single-line shell
            (768., 600., HEADER_HEIGHT, 174., 24., 126.), // Bot, three editor rows
            (96., 313., HEADER_HEIGHT, 138., 24., 8.),   // short, two editor rows; percentage cap
            (768., 232., COMPACT_HEADER_HEIGHT, 102., 1., 0.), // compact, header only
        ] {
            let mut stage_columns = None;
            let mut full_viewport = None;
            for amount in [0., 0.25, 0.5, 1., 0.5, 0.25] {
                let mut chat = ChatView::default();
                chat.set_route(true, "tide");
                let route = chat.view();
                route.disclosure.open = amount > 0.;
                route.disclosure.amount = amount;
                let scroll = route.detail.clone();
                let frame = ChatFrameState::default();
                let shell = ComposerBounds::default();
                let footer = Rc::new(RefCell::new(Bounds::default()));
                let window = cx.open_window(options(width, height), |_, cx| cx.new(|_| FoldLayout {
                    chat, header, editor, frame: frame.clone(), shell: shell.clone(), footer: footer.clone(),
                    forced: false, blocked: false, header_effects: true, drawer_effects: true, picker_detail: None,
                })).unwrap();

                let footer_y = height - bottom - editor;
                assert_eq!(edges(*footer.borrow()), [24., footer_y, width - 24., height - bottom]);
                let shown = detail * amount;
                let measured = assert_shell(&frame, &shell, &footer, header, shown);
                if width == 768. {
                    let columns: Vec<_> = frame.borrow().status_lights.iter().filter(|l| (9100..9110).contains(&l.id))
                        .map(|l| (l.id, l.center[0])).collect(); // Includes the measured marker column beside the label.
                    assert!(!columns.is_empty());
                    assert_eq!(stage_columns.get_or_insert_with(|| columns.clone()), &columns);
                }
                let viewport = edges(scroll.bounds());
                if shown == 0. {
                    assert_eq!(viewport, [0.; 4]);
                } else {
                    assert_detail_viewport(viewport, &shell, footer_y, detail);
                    assert_eq!(*full_viewport.get_or_insert(viewport), viewport);
                }
                AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                    let view = root.downcast::<FoldLayout>().ok().unwrap();
                    redraw(&view, window, cx, |layout| layout.forced = true);
                    assert_eq!(assert_shell(&frame, &shell, &footer, header, shown), measured);
                    assert!(frame.borrow().status_lights.is_empty());
                    assert_eq!(edges(*footer.borrow()), [24., footer_y, width - 24., height - bottom]);
                    assert_eq!(edges(scroll.bounds()), viewport);
                }).unwrap();
            }
        }
        quit(cx);
    });
}

fn options(width: f32, height: f32) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui::bounds(
            point(px(0.), px(0.)), size(px(width), px(height)),
        ))),
        ..Default::default()
    }
}

fn quit(cx: &App) {
    cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
}

impl FoldLayout {
    // Drive the same model actions as the composer; no platform events.
    fn action(&mut self, action: StatusAction) {
        match action {
            StatusAction::Detail => self.chat.toggle_detail(),
            StatusAction::Queue => self.chat.toggle_queue(),
            StatusAction::Record(key) => assert!(self.chat.show_record(Some(key))),
            StatusAction::Records => assert!(self.chat.show_record(None)),
            StatusAction::Replay | StatusAction::Session(..) => panic!("not an activity drawer action"),
        }
    }
}

fn redraw<T>(
    view: &Entity<FoldLayout>,
    window: &mut Window,
    cx: &mut App,
    change: impl FnOnce(&mut FoldLayout) -> T,
) -> T {
    let result = view.update(cx, |layout, cx| {
        let result = change(layout);
        cx.notify();
        result
    });
    window.refresh();
    window.draw(cx).clear(cx);
    result
}

fn assert_shell(
    frame: &ChatFrameState,
    shell: &ComposerBounds,
    footer: &RefCell<Bounds<Pixels>>,
    header: f32,
    shown: f32,
) -> [f32; 4] {
    let [left, editor_top, right, bottom] = edges(*footer.borrow());
    let measurement = shell.borrow();
    let measurement = measurement.as_ref().expect("shared shell should publish its global bounds and corner");
    let measured = edges(measurement.bounds);
    let top = measured[1];
    assert_eq!([measured[0], measured[2], measured[3]], [left, right, bottom]);
    let baseline: f32 = if header == COMPACT_HEADER_HEIGHT { 70. } else { 77. };
    assert_eq!(measurement.corner_radius, baseline.min((right - left) * 0.5));
    let expected_top = editor_top - header - shown;
    if shown.fract() == 0. {
        assert_eq!(top, expected_top);
    } else {
        // Only fractional animated samples may snap by a pixel.
        assert!((top - expected_top).abs() <= 1., "shell top {top}, expected {expected_top}");
    }

    let snapshot = frame.borrow();
    assert!(snapshot.glass.is_empty(), "status must not publish separate chat glass");
    let header_bottom = top + header;
    for light in &snapshot.status_lights {
        let [x, y] = light.center;
        assert!((top..header_bottom).contains(&y));
        let extent = match light.shape {
            UiLightShape::Disc { radius } => [x - radius, y - radius, x + radius, y + radius],
            UiLightShape::Ring { radius, stroke } => {
                let r = radius + stroke * 0.5;
                [x - r, y - r, x + r, y + r]
            }
            UiLightShape::Segment { end: [ex, ey], stroke }
            | UiLightShape::FadedSegment { end: [ex, ey], stroke }
            | UiLightShape::GradedSegment { end: [ex, ey], stroke, .. } => {
                let r = stroke * 0.5;
                [x.min(ex) - r, y.min(ey) - r, x.max(ex) + r, y.max(ey) + r]
            }
            UiLightShape::ClippedDisc { clip, .. }
            | UiLightShape::ClippedRing { clip, .. }
            | UiLightShape::ClippedSegment { clip, .. }
            | UiLightShape::ClippedGradedSegment { clip, .. } => clip,
            UiLightShape::FilmBand { left: a, right: b } => [a[0], a[1].min(b[1]), b[0], a[2].max(b[2])],
            shape => panic!("unexpected status lamp shape: {shape:?}"),
        };
        assert!(extent[0] >= left && extent[1] >= top && extent[2] <= right && extent[3] <= header_bottom,
            "lamp {} outside header: {extent:?}", light.id);
        let radius = measurement.corner_radius;
        let top_inset = extent[1] - top;
        for side_inset in [extent[0] - left, right - extent[2]] {
            let distance = (radius - side_inset).max(0.).hypot((radius - top_inset).max(0.));
            assert!(distance <= radius - 1., "lamp {} overlaps the cap outline: {extent:?}", light.id);
        }
    }
    measured
}

fn assert_detail_viewport(viewport: [f32; 4], shell: &ComposerBounds, editor_top: f32, detail: f32) {
    // Same text origin opening and closing; the viewport stays fully laid out.
    assert_eq!([viewport[1], viewport[3]], [editor_top - detail, editor_top - CAP_CLEARANCE]);
    let measurement = shell.borrow();
    let measurement = measurement.as_ref().unwrap();
    let [left, _, right, _] = edges(measurement.bounds);
    let radius = measurement.corner_radius;
    let inset = CAP_SIDE_RATIO * radius;
    // Taffy may snap fractional endpoints at 1×. Even after snapping,
    // the measured gutter should clear the inner edge of the top outline.
    for measured in [viewport[0] - left, right - viewport[2]] {
        assert!((measured - inset).abs() <= 1., "inset {measured}, expected {inset}");
        let distance = (radius - measured).max(0.).hypot((radius - CAP_CLEARANCE).max(0.));
        assert!(distance <= radius - 1., "inset {measured} overlaps the outline for radius {radius}");
    }
}

fn assert_drawer(
    frame: &ChatFrameState,
    shell: &ComposerBounds,
    footer: &RefCell<Bounds<Pixels>>,
    height: f32,
    shown: f32,
    lit: bool,
) {
    assert_eq!(edges(*footer.borrow()), [24., height - 24. - 174., 744., height - 24.]);
    let [left, _, right, _] = assert_shell(frame, shell, footer, HEADER_HEIGHT, shown);
    let snapshot = frame.borrow();
    if !lit {
        assert!(snapshot.status_lights.is_empty());
        return;
    }

    // The first right-hand gold chord starts at the measured marker. The
    // single-column track centers the marker and headline as a group, well
    // to the right of the first marker in the old four-column track.
    let mut markers = snapshot.status_lights.iter().filter(|l| l.id == 9105);
    let marker = markers.next().expect("expected a measured current activity marker");
    assert!(markers.next().is_none());
    let column = (marker.center[0] - left) / (right - left);
    assert!((0.24..0.5).contains(&column), "unexpected activity column: {column}");
}

#[test]
fn long_activity_drawer_preserves_scroll_extent_during_disclosure() {
    use pion_native_dev::chat_state::{ThinkingSummary, ThinkingSummarySource};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut chat = ChatView::default();
        chat.set_route(false, "long-drawer");
        chat.use_backend();
        chat.set_activity_owner(gpui::WeakEntity::new_invalid());
        let summary = reasoning_summary_view::Summary::new(Rc::new(reasoning_summary_view::Scope {
            epoch: 1, selection: 1, source: None, leaf: None,
        }), &ThinkingSummary { source: ThinkingSummarySource::CodexResponses, text: "summary".into(), partial: false });
        chat.backend.as_mut().unwrap().activities = (0..512).map(|key| BackendRow {
            render_key: Some(key), latest_page: true, sdk_id: None, user: false, text: String::new(),
            message_time: None, turn_time: None, turn_files: None, user_images: None,
            tool_group: None, reasoning_summary: summary.clone(),
        }).collect();
        let handle = cx.open_window(options(1280., 800.), |_, cx| cx.new(|_| FoldLayout {
            chat, header: HEADER_HEIGHT, editor: 102., frame: ChatFrameState::default(),
            shell: ComposerBounds::default(), footer: Rc::default(), forced: false, blocked: false,
            header_effects: true, drawer_effects: true, picker_detail: None,
        })).unwrap();
        AnyWindowHandle::from(handle).update(cx, |root, window, cx| {
            let view = root.downcast::<FoldLayout>().ok().unwrap();
            let mut full = None;
            for step in (1..=8).chain((1..8).rev()) {
                let start = std::time::Instant::now();
                let scroll = redraw(&view, window, cx, |layout| {
                    let route = layout.chat.view();
                    route.disclosure.open = true;
                    route.disclosure.amount = step as f32 / 8.;
                    route.detail.clone()
                });
                // The first slot holds the optional status label; the next owns the activity list.
                let height = scroll.bounds_for_item(1).unwrap().size.height;
                assert!(height > px(14000.));
                assert_eq!(*full.get_or_insert(height), height);
                eprintln!("drawer {step} height={height:?} elapsed={:?}", start.elapsed());
            }
            let offset = -(full.unwrap() / 512.) * 100.;
            let scroll = redraw(&view, window, cx, |layout| {
                let chat = &mut layout.chat;
                let states = chat.reasoning_summaries.borrow();
                assert!(states.contains_key(&0) && states.len() < 12, "only the visible headers are built");
                drop(states);
                let route = chat.view();
                route.disclosure.amount = 1.;
                route.detail.set_offset(point(px(0.), offset));
                route.detail.clone()
            });
            assert!(view.read(cx).chat.reasoning_summaries.borrow().contains_key(&100));
            redraw(&view, window, cx, |layout| {
                let chat = &mut layout.chat;
                chat.backend.as_mut().unwrap().status_label = "updated".into();
            });
            assert!(scroll.bounds_for_item(1).unwrap().size.height > full.unwrap());
            assert_eq!(scroll.offset().y, offset);
        }).unwrap();
        quit(cx);
    });
}

#[test]
fn empty_backend_drawer_has_a_focus_target_and_body_when_height_allows() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        for (width, height, header, detail) in [
            (768., 600., HEADER_HEIGHT, 288.),
            (96., 600., HEADER_HEIGHT, 288.),
            (768., 245., COMPACT_HEADER_HEIGHT, 0.),
        ] {
            let mut chat = ChatView::default();
            chat.set_route(false, "empty-backend");
            chat.use_backend();
            chat.set_session_controls("empty-backend", SessionControls::default());
            let frame = ChatFrameState::default();
            let shell = ComposerBounds::default();
            let footer = Rc::new(RefCell::new(Bounds::default()));
            let window = cx.open_window(options(width, height), |_, cx| cx.new(|_| FoldLayout {
                chat, header, editor: 102., frame: frame.clone(), shell: shell.clone(), footer: footer.clone(),
                forced: false, blocked: false, header_effects: true, drawer_effects: true, picker_detail: None,
            })).unwrap();
            AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                let view = root.downcast::<FoldLayout>().ok().unwrap();
                assert_shell(&frame, &shell, &footer, header, 0.);
                let editor_bounds = *footer.borrow();
                window.blur(cx);
                window.focus_next(cx);
                if detail == 0. {
                    assert!(window.focused(cx).is_none());
                    return;
                }
                let toggle = window.focused(cx).expect("empty drawer has an independent tab stop");
                view.update(cx, |layout, _| {
                    assert!(layout.chat.view().toggle_focus.as_ref().unwrap().is_focused(window));
                });
                let scroll = redraw(&view, window, cx, |layout| {
                    layout.chat.advance_status(0., false, true, None);
                    layout.action(StatusAction::Detail);
                    layout.chat.view().detail.clone()
                });
                assert_eq!(*footer.borrow(), editor_bounds);
                assert_shell(&frame, &shell, &footer, header, detail);
                assert_detail_viewport(edges(scroll.bounds()), &shell, editor_bounds.origin.y.as_f32(), detail);
                assert_eq!(scroll.bounds_for_item(0).unwrap().size.height, px(0.), "empty tools stay quiet without filler text");
                assert!(toggle.is_focused(window));
                redraw(&view, window, cx, |layout| layout.action(StatusAction::Detail));
                assert_shell(&frame, &shell, &footer, header, 0.);
            }).unwrap();
        }
        quit(cx);
    });
}

#[test]
fn picker_header_keeps_both_tab_stops_without_actual_drawer_room_or_effects() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut chat = ChatView::default();
        chat.set_route(false, "picker-header");
        chat.use_backend();
        chat.set_session_controls("picker-header", SessionControls { can_model: true, can_think: true, ..SessionControls::default() });
        chat.set_activity_owner(gpui::WeakEntity::new_invalid());
        chat.advance_status(0., false, true, None);
        chat.toggle_detail();
        let frame = ChatFrameState::default();
        let shell = ComposerBounds::default();
        let footer = Rc::new(RefCell::new(Bounds::default()));
        // Above the 138 px draft there are only 8 px; a 102 px row leaves 44 px.
        let window = cx.open_window(options(768., 313.), |_, cx| cx.new(|_| FoldLayout {
            chat, header: HEADER_HEIGHT, editor: 138., frame: frame.clone(), shell: shell.clone(), footer: footer.clone(),
            forced: false, blocked: false, header_effects: true, drawer_effects: false, picker_detail: Some(44.),
        })).unwrap();
        AnyWindowHandle::from(window).update(cx, |root, window, cx| {
            let view = root.downcast::<FoldLayout>().ok().unwrap();
            assert_shell(&frame, &shell, &footer, HEADER_HEIGHT, 0.);
            window.blur(cx);
            window.focus_next(cx);
            let first = window.focused(cx).expect("model header tab stop");
            window.focus_next(cx);
            let second = window.focused(cx).expect("thinking header tab stop");
            assert_ne!(first, second);
            window.focus_next(cx);
            assert!(first.is_focused(window), "ordinary detail adds no tab stop without actual room");

            redraw(&view, window, cx, |layout| layout.picker_detail = Some(0.));
            window.blur(cx);
            window.focus_next(cx);
            assert!(window.focused(cx).is_none());
            assert_shell(&frame, &shell, &footer, HEADER_HEIGHT, 0.);
        }).unwrap();
        quit(cx);
    });
}

#[test]
fn ordinary_activity_drawer_keeps_the_editor_and_list_position() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        assert_eq!(StatusSpace::session(COMPACT_HEADER_HEIGHT, 4.).detail, 0.);
        for (height, detail) in [(600., 259.), (385., 44.)] {
            let mut chat = ChatView::default();
            chat.set_route(false, "empty-session");
            assert_eq!(chat.advance_status(0., true, false, None), (false, false));
            let frame = ChatFrameState::default();
            let shell = ComposerBounds::default();
            let footer = Rc::new(RefCell::new(Bounds::default()));
            let window = cx.open_window(options(768., height), |_, cx| cx.new(|_| FoldLayout {
                chat, header: HEADER_HEIGHT, editor: 174., frame: frame.clone(), shell: shell.clone(), footer: footer.clone(),
                forced: false, blocked: false, header_effects: true, drawer_effects: true, picker_detail: None,
            })).unwrap();
            AnyWindowHandle::from(window).update(cx, |root, window, cx| {
                let view = root.downcast::<FoldLayout>().ok().unwrap();
                assert_drawer(&frame, &shell, &footer, height, 0., false);
                let empty = redraw(&view, window, cx, |layout| {
                    layout.chat.advance_status(0., false, true, None);
                    layout.action(StatusAction::Detail);
                    layout.chat.view().detail.clone()
                });
                assert_drawer(&frame, &shell, &footer, height, detail, false);
                assert_eq!(empty.bounds().size.height, px(detail - CAP_CLEARANCE));
                let empty_content = empty.bounds_for_item(0).unwrap().size.height;
                assert!(empty_content > px(0.));
                assert_eq!(empty.max_offset().y, px(0.));

                redraw(&view, window, cx, |layout| {
                    assert!(layout.chat.set_route(false, "10:/demo/pion/demo/sessions/glass"));
                    assert!(layout.chat.advance_status(0., true, false, None).1);
                });
                assert_drawer(&frame, &shell, &footer, height, 0., true);
                // The closed active strip has exactly the drawer toggle in its
                // tab order. A replay button would add another focus target.
                window.blur(cx);
                window.focus_next(cx);
                let toggle = window.focused(cx).expect("drawer toggle is focusable");
                window.focus_next(cx);
                assert!(toggle.is_focused(window));

                let list = redraw(&view, window, cx, |layout| {
                    layout.action(StatusAction::Detail);
                    layout.chat.advance_status(0., true, false, None);
                    layout.chat.view().detail.clone()
                });
                let mut viewport = None;
                for (time, fully_open) in [(0.09, false), (0.19, true)] {
                    let amount = redraw(&view, window, cx, |layout| {
                        layout.chat.advance_status(time, true, false, None);
                        layout.chat.view().disclosure.amount
                    });
                    if fully_open { assert_eq!(amount, 1.); } else { assert!(amount > 0. && amount < 1.); }
                    assert_drawer(&frame, &shell, &footer, height, detail * amount, true);
                    let bounds = list.bounds();
                    assert_eq!(bounds.size.height, px(detail - CAP_CLEARANCE));
                    let editor_top = footer.borrow().origin.y.as_f32();
                    assert_detail_viewport(edges(bounds), &shell, editor_top, detail);
                    assert_eq!(*viewport.get_or_insert(bounds), bounds);
                }

                assert!(list.bounds_for_item(0).unwrap().size.height > empty_content);
                // Native focus handles, with direct model activation and no OS input.
                assert!(toggle.is_focused(window));
                view.update(cx, |layout, cx| {
                    assert!(layout.chat.step_record("end", window, cx));
                    let row = window.focused(cx).unwrap();
                    let key = RecordKey::Sample(3); // oldest, regardless of the active headline
                    let event = ClickEvent::default(); // keyboard
                    assert!(layout.chat.activate_record(Some(key), &event, window, cx));
                    assert!(layout.chat.view().focus.back_handle(cx).is_focused(window));
                    assert!(layout.chat.activate_record(None, &event, window, cx));
                    assert!(row.is_focused(window));
                    toggle.focus(window, cx);
                });
                if detail == 44. {
                    let max = list.max_offset().y;
                    assert!(max > px(0.), "two sample rows should overflow the tight drawer");
                    list.set_offset(point(px(0.), px(-max.as_f32() / 2.)));
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let offset = list.offset();
                    assert!(offset.y < px(0.));
                    // Inspect the completed read while the current read is still active.
                    let record = redraw(&view, window, cx, |layout| {
                        layout.action(StatusAction::Record(RecordKey::Sample(3)));
                        layout.chat.view().record_scroll.clone()
                    });
                    assert_drawer(&frame, &shell, &footer, height, detail, true);
                    assert_eq!(record.bounds(), list.bounds());
                    assert_eq!(record.offset(), point(px(0.), px(0.)));
                    assert!(record.max_offset().y > px(0.));
                    record.set_offset(point(px(0.), -record.max_offset().y));
                    let restored = redraw(&view, window, cx, |layout| {
                        layout.action(StatusAction::Records);
                        layout.chat.view().detail.clone()
                    });
                    assert_drawer(&frame, &shell, &footer, height, detail, true);
                    assert_eq!(restored.bounds(), viewport.unwrap());
                    assert_eq!(restored.max_offset().y, max);
                    assert_eq!(restored.offset(), offset);

                    // Verify that each host gate removes previously published lights.
                    for (forced, blocked, effects) in [(true, false, true), (false, true, true), (false, false, false)] {
                        redraw(&view, window, cx, |layout| {
                            (layout.forced, layout.blocked, layout.header_effects, layout.drawer_effects) = (forced, blocked, effects, effects);
                        });
                        assert_drawer(&frame, &shell, &footer, height, detail, false);
                    }
                }

                redraw(&view, window, cx, |layout| {
                    layout.header_effects = true;
                    layout.drawer_effects = true;
                    layout.action(StatusAction::Detail);
                    layout.chat.advance_status(0.19, true, false, None);
                });
                for (time, closed) in [(0.245, false), (0.31, true)] {
                    let amount = redraw(&view, window, cx, |layout| {
                        layout.chat.advance_status(time, true, false, None);
                        layout.chat.view().disclosure.amount
                    });
                    if closed { assert_eq!(amount, 0.); } else { assert!(amount > 0. && amount < 1.); }
                    assert_drawer(&frame, &shell, &footer, height, detail * amount, true);
                    if !closed {
                        assert_eq!(list.bounds(), viewport.unwrap());
                        redraw(&view, window, cx, |layout| layout.forced = true);
                        assert_drawer(&frame, &shell, &footer, height, detail * amount, false);
                        assert_eq!(list.bounds(), viewport.unwrap());
                        redraw(&view, window, cx, |layout| layout.forced = false);
                        assert_drawer(&frame, &shell, &footer, height, detail * amount, true);
                    }
                }
                redraw(&view, window, cx, |layout| {
                    assert!(layout.chat.observe_session_picker("10:/demo/pion/demo/sessions/glass", (1, PickerPhase::Waiting)));
                    assert!(!layout.chat.advance_status(0.32, true, false, None).1);
                });
                assert_drawer(&frame, &shell, &footer, height, 0., false);
            }).unwrap();
        }
        quit(cx);
    });
}
