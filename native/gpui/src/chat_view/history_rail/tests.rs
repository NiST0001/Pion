use super::*;

#[test]
fn display_preferences_bound_the_viewport_and_keep_full_index_scrollable() {
    let preferences = pion_native_dev::p7_display::Preferences {
        history_nav_gap: Some(16.), history_nav_max_visible: Some(8), ..Default::default()
    };
    let layout = TrackLayout::fit_preferences(60., 900., 663, &preferences).unwrap();
    assert_eq!((layout.limit, layout.gap), (8, 16.));
    let max_start = 663 - layout.limit;
    assert_eq!(max_start, 655);
    let dense = TrackLayout::fit_preferences(60., 5000., 663, &pion_native_dev::p7_display::Preferences {
        history_nav_gap: Some(1.), history_nav_max_visible: Some(120), ..Default::default()
    }).unwrap();
    assert_eq!((dense.limit, dense.gap), (120, 1.));
    let mut state = State::default();
    assert!(state.set_preferences(&preferences));
    state.reset();
    assert_eq!(state.preferences, preferences);
    assert_eq!(GUTTER_WIDTH, 60.);
}

#[test]
fn transcript_width_wrapper_retains_content_height_for_scrolling() {
    let mut column = transcript_column(div());
    assert_eq!(column.style().flex_shrink, Some(0.));
}

#[test]
fn rail_uses_spare_vertical_room_without_expanding_its_hit_slots_or_gutter() {
    assert_eq!(GUTTER_WIDTH, 60.);
    assert_eq!(GAP + TRACK_WIDTH + GAP, GUTTER_WIDTH);
    assert_eq!(PREVIEW_LEFT, GUTTER_WIDTH);
    // The brightest and widest face leaves room for keyboard focus.
    assert_eq!(MarkPose::new(1., 1.).width + 2. * (SLOT_PAD_X + 1.), TRACK_WIDTH);
    assert!(MarkPose::new(0., hover_profile(0)).width > 2. * MARK_WIDTH);
    assert!(hover_profile(1) < 0.5 && hover_profile(4) > hover_profile(5));
    let compact = TrackLayout::fit(96., 90., 9).unwrap();
    assert_eq!((compact.height, compact.limit, compact.gap, compact.top), (90., 3, 0., GAP));
    let roomy = TrackLayout::fit(96., 120., 3).unwrap();
    assert_eq!((roomy.limit, roomy.gap), (3, 4.));
    assert_eq!(roomy.top + 3. * PITCH + 2. * roomy.gap, roomy.height - roomy.top);
    assert!(TrackLayout::fit(96., 63., 9).is_none());
}

#[test]
fn rail_scroll_is_fractional_bounded_and_reverses_from_displayed_offset() {
    use std::time::Duration;
    let now = Instant::now();
    let mut scroll = TrackScroll::default();
    let geometry = TrackMetrics { size: (96., 120.), scale: 1., stride: 30., max_start: 97, display_ticket: 1 };
    scroll.sync(geometry, "source", 0, now, false);
    assert!(scroll.wheel(-120., false, now));
    assert_eq!(scroll.spring.position(), 0.);
    scroll.advance(now + Duration::from_millis(16), false);
    let shown = scroll.spring.position();
    assert!(shown > 0. && shown < 120.);
    let (start, end, partial) = scroll.visible(30., 86., 100);
    assert!(end - start <= 4 && partial > 0. && partial < 30.);
    assert!(scroll.wheel(10., false, now + Duration::from_millis(16)));
    assert_eq!(scroll.spring.target(), (shown - 10.).max(0.));
    scroll.advance(now + Duration::from_millis(32), false);
    assert!(scroll.spring.position() < shown);
    let before = scroll.spring.position();
    scroll.wheel(-0.75, true, now);
    assert_eq!(scroll.spring.position(), before + 0.75);
    assert!(!scroll.spring.is_animating());
    scroll.wheel(-10000., true, now);
    assert_eq!(scroll.visible(30., 86., 100), (97, 100, 0.));
    scroll.wheel(10000., true, now);
    assert_eq!(scroll.visible(30., 86., 100), (0, 3, 0.));
    scroll.sync(geometry, "source", 50, now, false);
    assert_eq!((scroll.spring.position(), scroll.spring.target()), (0., 1500.));
    scroll.advance(now + Duration::from_millis(16), false);
    assert!(scroll.spring.position() > 0. && scroll.spring.position() < 1500.);
}

#[test]
fn rail_scroll_retires_on_source_geometry_and_input_loss_or_static_mode() {
    use std::time::Duration;
    let now = Instant::now();
    let mut scroll = TrackScroll::default();
    let geometry = TrackMetrics { size: (96., 120.), scale: 1., stride: 30., max_start: 97, display_ticket: 1 };
    scroll.sync(geometry, "source", 4, now, false);
    scroll.wheel(-90., false, now);
    scroll.advance(now + Duration::from_millis(16), false);
    scroll.cancel();
    let shown = scroll.spring.position();
    scroll.advance(now + Duration::from_secs(1), false);
    assert_eq!(scroll.spring.position(), shown);
    scroll.wheel(-90., false, now);
    scroll.sync(geometry, "replacement", 4, now, false);
    assert_eq!(scroll.spring.position(), 120.);
    assert!(!scroll.spring.is_animating());
    scroll.wheel(-90., false, now);
    scroll.sync(TrackMetrics { scale: 2., ..geometry }, "replacement", 4, now, false);
    assert!(!scroll.spring.is_animating());
    scroll.wheel(-90., false, now);
    scroll.advance(now, true);
    assert_eq!(scroll.spring.position(), 210.);
    assert!(!scroll.spring.is_animating());
    let mut state = State { scroll, ..State::default() };
    state.scroll.wheel(-30., false, now);
    state.retire();
    assert!(!state.scroll.spring.is_animating());
}

#[test]
fn preview_retirement_preserves_the_bound_same_frame_cell() {
    let glass = OverlayGlass::default();
    let mut state = State::default();
    state.bind_preview_glass(glass.clone());
    let allowed = state.preview_allowed();
    allowed.set(true);
    let face = ChatGlassSurface { surface: pion_raytrace_lab::glass_surface::GlassSurface {
        x: 66., y: 120., width: 280., height: 112., corner_radius: 6., viewport_width: 900., viewport_height: 680.,
    }, clip: [0., 91., 900., 620.] };
    glass.set(Some(face));
    state.retire_effects();
    assert_eq!(glass.get(), None);
    glass.set(Some(face));
    state.reset();
    assert_eq!(glass.get(), None);
    assert!(Rc::ptr_eq(&glass, &state.preview_glass));
    assert!(Rc::ptr_eq(&allowed, &state.preview_allowed()));
    glass.set(Some(face));
    assert_eq!(state.preview_glass.get(), Some(face));
}

#[test]
fn rail_group_separator_uses_full_index_and_omits_global_last() {
    assert_eq!((0..16).filter(|&i| group_separator(i, 16)).collect::<Vec<_>>(), vec![4, 9, 14]);
    assert_eq!((7..15).filter(|&i| group_separator(i, 15)).collect::<Vec<_>>(), vec![9]);
    assert!(!(0..5).any(|i| group_separator(i, 5)));
    assert!(!group_separator(0, 0));
}

#[test]
fn neighbor_lights_fade_three_marks_each_way_and_reverse_from_the_visible_level() {
    let levels = |active| std::array::from_fn(|index| neighbor_profile(active, index));
    assert_eq!(levels(Some(4)), [0., 0.03, 0.08, 0.18, 0., 0.18, 0.08, 0.03, 0.]);
    assert_eq!(levels(Some(0)), [0., 0.18, 0.08, 0.03, 0., 0., 0., 0., 0.]);
    assert_eq!(levels(None), [0.; 9]);

    let start = Instant::now();
    let mut motion = MarkMotion::new(start, false);
    let mut light = |ms, active| motion.neighbor.sample(start + std::time::Duration::from_millis(ms),
        neighbor_profile(Some(active), 5), 0.14, ms == 0);
    assert_eq!(light(0, 2), (0.03, false));
    light(10, 4);
    let (shown, moving) = light(80, 4);
    assert!(moving && (0.03..0.18).contains(&shown));
    assert_eq!(light(85, 2), (shown, true));
    assert_eq!(light(230, 2), (0.03, false));
}

#[test]
fn pending_reading_preserves_current_light_and_reversal_within_its_index() {
    use pion_native_dev::history_index::Landmark;
    use std::time::Duration;
    let mut index = HistoryIndex {
        landmarks: ["a", "b"].into_iter().enumerate().map(|(i, id)| Landmark {
            entry_id: id.into(), entry_index: i as u64, ordinal: i as u64 + 1, snippet: String::new(), message_timestamp: None,
        }).collect(),
        total: 2, leaf_id: None, source_revision: "fixture".into(),
    };
    let mut state = State::default();
    assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("a".into())), &index), Some(0));
    for _ in 0..4 { assert_eq!(state.sample_active(1, &ActiveEntry::Pending, &index), Some(0)); }
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut a = MarkMotion::new(start, true);
    let mut b = MarkMotion::new(start, false);
    assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("b".into())), &index), Some(1));
    a.sample(at(0), 0., false, false, false);
    b.sample(at(0), 0., true, false, false);
    a.sample(at(64), 0., false, false, false);
    b.sample(at(64), 0., true, false, false);
    assert_eq!(state.sample_active(1, &ActiveEntry::Pending, &index), Some(1));
    assert_eq!(state.sample_active(1, &ActiveEntry::SourcePending, &index), Some(1));
    let (a_shown, _) = a.sample(at(90), 0., false, false, false);
    let (b_shown, _) = b.sample(at(90), 0., true, false, false);
    assert!(a_shown.power > 0. && b_shown.power > 0.);
    assert!((a_shown.power + b_shown.power - CURRENT_POWER).abs() < 0.001);
    assert_eq!(state.sample_active(1, &ActiveEntry::Measured(Some("a".into())), &index), Some(0));
    let (a_reversed, _) = a.sample(at(95), 0., true, false, false);
    let (b_reversed, _) = b.sample(at(95), 0., false, false, false);
    assert_eq!((a_reversed.width, a_reversed.power), (a_shown.width, a_shown.power));
    assert_eq!((b_reversed.width, b_reversed.power), (b_shown.width, b_shown.power));
    assert!(!a.sample(at(300), 0., true, false, false).1);
    assert!(!b.sample(at(300), 0., false, false, false).1);
    assert_eq!(state.sample_active(2, &ActiveEntry::SourcePending, &index), None, "new index has no display receipt");
    state.sample_active(2, &ActiveEntry::Measured(Some("a".into())), &index);
    Arc::make_mut(&mut index.landmarks)[0].entry_id = "replacement".into();
    assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "removed landmarks retire");
    state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
    assert_eq!(state.sample_active(2, &ActiveEntry::Measured(None), &index), None);
    state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
    assert_eq!(state.sample_active(2, &ActiveEntry::Retired, &index), None);
    assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None);
    state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
    state.size = (96., 40.);
    assert!(state.track_layout(2).is_none());
    state.size = (96., 100.);
    assert!(state.track_layout(2).is_some());
    assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "hidden controls retire their display receipt");
    state.sample_active(2, &ActiveEntry::Measured(Some("b".into())), &index);
    state.retire();
    assert_eq!(state.sample_active(2, &ActiveEntry::Pending, &index), None, "host retirement also clears the position");
}

#[test]
fn finite_lamp_shares_the_actual_glass_clip() {
    use pion_raytrace_lab::glass_surface::GlassSurface;
    let surface = GlassSurface { x: 18., y: 10., width: 24., height: 6.,
        viewport_width: 96., viewport_height: 100., corner_radius: 3. };
    let clip = [25., 0., 96., 13.];
    let mark = ChatGlassSurface { surface, clip };
    let light = mark_light(mark, 7, CURRENT_POWER).unwrap();
    assert_eq!(light.center, [21., 13.]);
    assert_eq!(light.color, ORANGE);
    assert_eq!(light.shape, UiLightShape::ClippedSegment {
        end: [39., 13.], stroke: 1.8, faded: false, clip,
    });
    assert!(mark_light(mark, 7, 0.).is_none());
    assert!(mark_light(ChatGlassSurface { surface, clip: [0., 0., 96., 12.] }, 7, CURRENT_POWER).is_none());
}

#[test]
fn hover_and_current_resume_from_displayed_power_on_reversal() {
    use std::time::Duration;
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut motion = MarkMotion::new(start, false);
    let (dark, _) = motion.sample(at(0), 1., true, false, false);
    let (shown, moving) = motion.sample(at(64), 1., true, false, false);
    assert!(moving && dark.power == 0. && shown.power > 0. && shown.power < CURRENT_POWER + HOVER_POWER);
    let (reversed, moving) = motion.sample(at(95), 0., false, false, false);
    assert!(moving);
    assert_eq!((reversed.power, reversed.width), (shown.power, shown.width));
    let (dark, moving) = motion.sample(at(280), 0., false, false, false);
    assert!(!moving && dark.power == 0.);
    let (static_pose, moving) = motion.sample(at(281), 0., true, true, false);
    assert!(!moving && static_pose.power == CURRENT_POWER);
    assert_eq!(static_pose.without_light().width, MARK_WIDTH + CURRENT_EXTRA);
}

#[cfg(target_os = "linux")]
#[test]
fn rail_paints_clipped_marks_and_owns_pointer_input_without_stealing_focus() {
    use crate::chat_view::ChatFrameState;
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollHandle,
        WindowBounds, WindowOptions, bounds, point, size};
    use pion_native_dev::history_index::Landmark;
    use std::cell::Cell;

    struct Probe {
        frame: ChatFrameState,
        state: Rc<RefCell<State>>,
        jump: Rc<RefCell<Option<Jump>>>,
        gesture: Rc<Cell<Option<HistoryReadingGesture>>>,
        editor_focus: FocusHandle,
        transcript: ScrollHandle,
        pending: bool,
    }
    impl gpui::Render for Probe {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let frame = ChatGlassFrame::new(true);
            let index = Arc::new(HistoryIndex {
                landmarks: (1..=4).map(|i| Landmark {
                    entry_id: i.to_string(), entry_index: i - 1, ordinal: i,
                    snippet: String::new(), message_timestamp: None,
                }).collect(),
                total: 4, leaf_id: None, source_revision: "fixture".into(),
            });
            let active = if self.pending { ActiveEntry::SourcePending } else { ActiveEntry::Measured(Some("2".into())) };
            let projection = Projection { selection: 1, ticket: 2, display_ticket: 1, index, active,
                busy: self.pending, jump: self.jump.clone() };
            let gesture = self.gesture.clone();
            let rail = Rail { projection, state: self.state.clone(), forced: false, frame: frame.clone(),
                gesture: Rc::new(move |_, _| gesture.get()) };
            // Headless has no active/visible platform window; synthesize only that gate.
            let rail = rail.render_rail(window, cx, |_, _| true);
            // Clip through the second face and exclude the third entirely.
            let pane = div().w(px(96.)).h(px(50.)).overflow_hidden()
                .child(div().absolute().size_full().id("rail-probe-transcript").track_focus(&self.editor_focus)
                    .overflow_y_scroll().track_scroll(&self.transcript).child(div().h(px(200.)).flex_none()))
                .child(div().absolute().top_0().left_0().w(px(96.)).h(px(100.)).child(rail));
            frame.finish(div().size_full().child(pane), self.frame.clone())
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let snapshot = ChatFrameState::default();
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
            point(px(0.), px(0.)), size(px(400.), px(300.)),
        ))), ..Default::default() };
        let win = cx.open_window(options, |_, cx| cx.new(|cx| Probe {
            frame: snapshot.clone(), state: Rc::new(RefCell::new(State {
                owner: Some(1), size: (96., 100.), ..State::default()
            })), jump: Default::default(), gesture: Rc::new(Cell::new(Some(HistoryReadingGesture::default()))),
            editor_focus: cx.focus_handle(), transcript: ScrollHandle::new(), pending: false,
        })).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
            let view = root.downcast::<Probe>().ok().unwrap();
            let (editor, jump, gesture, state, transcript) = {
                let probe = view.read(cx);
                (probe.editor_focus.clone(), probe.jump.clone(), probe.gesture.clone(), probe.state.clone(), probe.transcript.clone())
            };
            let (first, second) = {
                let snapshot = snapshot.borrow();
                assert!(snapshot.glass.is_empty(), "the rail has no shared backing");
                let [first, second] = snapshot.history_marks.as_slice() else { panic!("expected two visible faces"); };
                assert_eq!((first.surface.width, second.surface.width), (18., 24.));
                for mark in [first, second] {
                    assert_eq!((mark.surface.height, mark.surface.corner_radius), (6., 3.));
                    assert_eq!(mark.surface.x, GAP + SLOT_PAD_X);
                    let top = TrackLayout::fit(96., 100., 4).unwrap().top;
                    assert_eq!(mark.clip, [GAP, top, GAP + TRACK_WIDTH, 50.]);
                }
                assert_eq!(second.surface.y - first.surface.y, PITCH + MAX_SLOT_GAP);
                assert!(second.surface.y < 50. && second.surface.y + second.surface.height > 50.);
                (point(px(30.), px(first.surface.y + 3.)), point(px(30.), px(second.surface.y - 3.)))
            };
            let click = |position, window: &mut Window, cx: &mut App| {
                let down = window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default()
                }), cx);
                assert!(down.default_prevented);
                assert!(editor.is_focused(window));
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default()
                }), cx);
            };
            editor.focus(window, cx);
            let current_jump = || jump.borrow().as_ref().map(|j| (j.selection, j.ticket, j.entry_id.clone(), j.gesture));
            click(first, window, cx);
            assert_eq!(current_jump().unwrap().2, "1");
            let newer = HistoryReadingGesture { scope: 3, generation: 2 };
            gesture.set(Some(newer));
            click(second, window, cx);
            assert_eq!(current_jump(), Some((1, 2, "2".into(), newer)), "last explicit activation replaces the waiting jump");
            gesture.set(None);
            click(first, window, cx);
            assert_eq!(current_jump(), Some((1, 2, "2".into(), newer)), "a rejected activation leaves the slot alone");

            let wheel = |position, dy, window: &mut Window, cx: &mut App| window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                position, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), ..Default::default()
            }), cx).propagate;
            let draw = |window: &mut Window, cx: &mut App| {
                window.refresh();
                window.draw(cx).clear(cx);
            };
            view.update(cx, |probe, _| probe.pending = true);
            draw(window, cx);
            assert_eq!(snapshot.borrow().history_marks[1].surface.width, 24., "retained current mark stays visible");
            assert!(!wheel(first, -36., window, cx));
            assert_eq!(state.borrow().start, Some(0));
            assert_eq!(transcript.offset().y, px(0.));
            view.update(cx, |probe, _| probe.pending = false);
            draw(window, cx);
            assert!(!wheel(first, -36., window, cx));
            assert_eq!(state.borrow().start, Some(1));
            draw(window, cx);
            assert!(!wheel(first, 9., window, cx));
            draw(window, cx);
            // The first face is now row 2, nine pixels below row 1's old
            // position; the previous row is clipped out of paint and hit.
            let center = px(snapshot.borrow().history_marks[0].surface.y + 3.);
            assert_eq!(center, first.y + px(9.));
            gesture.set(Some(newer));
            click(point(first.x, center), window, cx);
            assert_eq!(current_jump().unwrap().2, "2");
            assert_eq!(transcript.offset().y, px(0.));
            wheel(point(px(80.), first.y), -36., window, cx);
            assert!(transcript.offset().y < px(0.), "wheel outside the track still reaches the transcript");
        }).unwrap();            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
