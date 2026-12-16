use super::*;
use gpui::ScrollHandle;
use gpui::{AnyWindowHandle, KeyDownEvent, KeyUpEvent, MouseDownEvent, MouseUpEvent, PlatformInput, Point, Render, ScrollDelta,
    ScrollSource, TouchPhase, WindowBounds, WindowOptions, canvas, size};
use std::cell::RefCell;
use ModelSearchKind::{Model, Thinking};

type PaintWitness = (Bounds<Pixels>, Bounds<Pixels>);

#[derive(Default)]
pub(crate) struct ModelLayouts(pub RefCell<Vec<(WorkspaceAction, Bounds<Pixels>)>>);
impl gpui::Global for ModelLayouts {}

pub(in crate::backend_interactions) fn record_model_layout(action: WorkspaceAction, bounds: Bounds<Pixels>, cx: &App) {
    if let Some(model) = cx.try_global::<ModelLayouts>() { model.0.borrow_mut().push((action, bounds)); }
}

struct Catalog {
    glass: crate::controls::content_glass::Frame,
    panel: Entity<InteractionPanel>,
}

impl Render for Catalog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.panel.read(cx);
        let pages = &panel.picker_presentation;
        let rows = div().w(px(300.)).h(px(124.)).flex().occlude()
            .child(pages.viewport(pages.motion.target.unwrap(), pages.scroll.as_ref().unwrap(),
                CommandDrawer { panel: self.panel.clone(), interactive: true, viewport_height: 124. }, true,
                |page| panel.picker_copy(page, 124.)));
        crate::controls::content_glass::collect(rows, self.glass.clone(), true)
    }
}

#[test]
fn long_catalog_lays_out_only_aperture_cards_and_ghost_has_no_input() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(ModelLayouts::default());
        const COUNT: usize = 4096;
        const JUMP: usize = 1024;
        const JUMP_ROW: usize = JUMP / 2;
        const TOKEN: u64 = 92;
        const REVISION: u64 = 7;
        let action = |position: usize| WorkspaceAction::Model(TOKEN, ModelAction::Choose(10_000 - 2 * position));
        let picker = ScrollHandle::new();
        let requests = Rc::new(RefCell::new(Vec::new()));
        let glass = crate::controls::content_glass::Frame::default();
        let mut panel = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(500.), px(400.))))),
            ..Default::default()
        }, |window, cx| {
            let catalog = cx.new(|cx| InteractionPanel::new(window, cx));
            catalog.update(cx, |panel, cx| {
                panel.headless_input = true;
                panel.bind_picker_scroll(SmoothScrollHandle::new(picker.clone()));
                panel.set_model_search("catalog", Some(ModelSearch { opening: 3, kind: Model }), cx);
                panel.advance_drawer(Some(DrawerPage::Model), true, 0., false);
                panel.set_controls(Some(WorkspaceControls {
                    revision: REVISION, auth_revision: 0, history_pending: false,
                    model_label: Some("Catalog".into()), model_actions_enabled: true, model_choices_enabled: true,
                    resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                    actions: std::iter::once((WorkspaceAction::Model(TOKEN, ModelAction::Close), "".into()))
                        .chain((0..COUNT).map(|i| (action(i), format!("Synthetic model {i}").into()))).collect(),
                }), cx);
            });
            let observed = requests.clone();
            cx.subscribe(&catalog, move |_, req: &WorkspaceRequest, _| observed.borrow_mut().push((req.revision, req.action))).detach();
            panel = Some(catalog.clone());
            let fixture = cx.new(|_| Catalog { panel: catalog, glass: glass.clone() });
            cx.new(|cx| gpui_base::Root::new(fixture, window, cx))
        }).unwrap();
        let panel = panel.unwrap();
        let win = AnyWindowHandle::from(win);
        let down = |position| PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() });
        let up = |position| PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() });
        win.update(cx, |_, window, cx| {
            let draw = |window: &mut Window, cx: &mut App| {
                cx.global::<ModelLayouts>().0.borrow_mut().clear();
                window.refresh();
                window.draw(cx).clear(cx);
                std::mem::take(&mut *cx.global::<ModelLayouts>().0.borrow_mut())
            };
            let initial = draw(window, cx);
            assert_eq!(initial.len(), 2, "only the first pair of {COUNT} cards");
            assert_eq!(initial[0].0, action(0));
            assert_eq!(glass.borrow().poses.len(), 2, "one graphite surface per visible model");
            for (face, pose) in &glass.borrow().poses {
                assert_eq!(*pose, pion_raytrace_lab::glass_surface::GlassPose::new([0.; 2], 0., true).selection_card());
                assert_eq!(face.surface.corner_radius, super::super::command_drawer::MODEL_CARD_RADIUS);
                assert!(face.clip[3] < face.surface.y + face.surface.height);
            }
            let mut first = initial[0].1.intersect(&picker.bounds()).center();
            let scale = window.scale_factor();
            let snap = |n: f32| (n * scale - 0.5).ceil() / scale;
            let left = initial[0].1;
            assert_eq!(left.size.width, left.size.height);
            assert_eq!(initial[1].0, action(1));
            assert_eq!(initial[1].1.top(), left.top());
            assert!(initial[1].1.left() > left.right());
            let stride = left.size.height.as_f32() + snap(8.);
            let height = picker.max_offset().y + picker.bounds().size.height;
            let expected = px((COUNT / 2) as f32 * stride - snap(8.) + snap(28.) + snap(6.) + 2. * snap(8.));
            assert!((height - expected).abs() <= px(1.));

            let move_to = |position| PlatformInput::MouseMove(gpui::MouseMoveEvent { position, ..Default::default() });
            let idle = glass.borrow().poses.clone();
            window.dispatch_event(move_to(first - point(px(38.), px(0.))), cx);
            draw(window, cx);
            let settle = |cx: &mut App| panel.update(cx, |panel, _| {
                panel.started -= std::time::Duration::from_millis(250);
            });
            settle(cx);
            assert_eq!(draw(window, cx), initial, "lifting glass keeps layout and input geometry");
            let lifted = glass.borrow().poses.clone();
            assert_ne!(lifted[0], idle[0]);
            assert_eq!(lifted[1], idle[1]);
            window.dispatch_event(move_to(first + point(px(38.), px(0.))), cx);
            draw(window, cx);
            assert!(glass.borrow().poses[0].0.surface.x > lifted[0].0.surface.x);
            window.dispatch_event(move_to(point(px(420.), px(260.))), cx);
            draw(window, cx);
            settle(cx);
            draw(window, cx);
            assert_eq!(glass.borrow().poses, idle);
            assert!(requests.borrow().is_empty());
            let first_id = initial[0].0.model_row_index().unwrap();
            panel.read(cx).model_row_focus[&first_id].clone().focus(window, cx);
            draw(window, cx);
            let patch = |change: &dyn Fn(&mut WorkspaceControls), cx: &mut App| panel.update(cx, |panel, cx| {
                let mut controls = panel.controls.clone().unwrap();
                change(&mut controls);
                panel.set_controls(Some(controls), cx);
            });
            // Real Button state survives stable publications for either input lane.
            window.dispatch_event(down(first), cx);
            patch(&|controls| controls.actions.push((action(COUNT), "Appended model".into())), cx);
            draw(window, cx);
            window.dispatch_event(up(first), cx);
            let enter = Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap();
            let key_down = || PlatformInput::KeyDown(KeyDownEvent { keystroke: enter.clone(), is_held: false, prefer_character_input: false });
            let key_up = || PlatformInput::KeyUp(KeyUpEvent { keystroke: enter.clone() });
            window.dispatch_event(key_down(), cx);
            patch(&|controls| controls.actions.push((WorkspaceAction::RetryDraft, "Unrelated".into())), cx);
            draw(window, cx);
            window.dispatch_event(key_up(), cx);

            // Query and content changes are checked even between paints (A→B→A).
            window.dispatch_event(down(first), cx);
            panel.update(cx, |panel, cx| {
                let search = ModelSearch { opening: 3, kind: Model };
                panel.set_model_query(search, "absent", cx);
                panel.set_model_query(search, "", cx);
            });
            draw(window, cx);
            window.dispatch_event(up(first), cx);
            window.dispatch_event(key_down(), cx);
            patch(&|controls| controls.actions[1].1 = "Different target content".into(), cx);
            patch(&|controls| controls.actions[1].1 = "Synthetic model 0".into(), cx);
            draw(window, cx);
            window.dispatch_event(key_up(), cx);

            window.dispatch_event(down(first), cx);
            picker.set_offset(point(px(0.), px(-stride * JUMP_ROW as f32)));
            let scrolled = draw(window, cx);
            assert!(scrolled.len() <= 4);
            assert!(panel.read(cx).model_row_focus[&first_id].is_focused(window));
            // Clipping retires a press independently of any catalog update;
            // the visible aperture still preserves the original focus handle.
            let focus = panel.read(cx).model_row_focus[&first_id].clone();
            draw(window, cx);
            assert_eq!(panel.read(cx).model_row_focus[&first_id], focus);
            assert!(focus.is_focused(window));
            assert_eq!(scrolled.iter().find(|(_, bounds)| bounds.contains(&first)).unwrap().0, action(JUMP));
            window.dispatch_event(up(first), cx);

            // Even returning to the old row and releasing must not reuse the
            // press that lost its hitbox. Its focus handle can still be reused.
            picker.set_offset(point(px(0.), px(0.)));
            let returned = draw(window, cx);
            first = returned[0].1.intersect(&picker.bounds()).center();
            assert!(panel.read(cx).model_row_focus[&first_id].is_focused(window));
            window.dispatch_event(up(first), cx);

            picker.set_offset(point(px(0.), px(-stride * JUMP_ROW as f32)));
            draw(window, cx);
            window.dispatch_event(down(first), cx);
            window.dispatch_event(up(first), cx);

            panel.update(cx, |panel, cx| {
                panel.set_model_search("catalog", Some(ModelSearch { opening: 4, kind: Thinking }), cx);
                assert_eq!(panel.advance_drawer(Some(DrawerPage::Thinking), true, 1., false), (true, true));
                panel.advance_drawer(Some(DrawerPage::Thinking), true, 1.08, false);
            });
            let ghost = draw(window, cx);
            assert!((1..=4).contains(&ghost.len()), "the outgoing model copy is also bounded");
            assert_eq!(picker.max_offset().y, px(0.), "outgoing content adds no scroll extent");
            let aperture = picker.bounds();
            let bounds = ghost.iter().find(|(row, _)| *row == action(JUMP)).unwrap().1;
            let target = bounds.intersect(&aperture).center();
            assert!(target.x < first.x && !bounds.intersect(&aperture).is_empty());
            window.dispatch_event(down(target), cx);
            window.dispatch_event(up(target), cx);

            panel.update(cx, |panel, cx| {
                let search = ModelSearch { opening: 5, kind: Model };
                panel.set_model_search("catalog", Some(search), cx);
                panel.set_model_query(search, "MODEL 4095", cx);
                panel.advance_drawer(Some(DrawerPage::Model), true, 2., true);
            });
            let filtered = draw(window, cx);
            assert_eq!(picker.offset().y, px(0.), "a new search starts on the first row, even when a single card overflows");
            assert_eq!(filtered.len(), 1);
            assert_eq!(filtered[0].0, action(COUNT - 1));
            let opening = ModelSearch { opening: 5, kind: Model };
            let key = |key, window: &mut Window, cx: &mut App| panel.update(cx, |panel, cx| {
                panel.model_grid_key(opening, key, window, cx);
                panel.picker_presentation.cursor
            });
            window.blur(cx);
            assert_eq!(key("enter", window, cx), action(COUNT - 1).model_row_index());
            panel.update(cx, |panel, cx| panel.set_model_query(opening, "", cx));
            draw(window, cx);
            for (stroke, index) in [("down", 0), ("right", 1), ("down", 3), ("left", 2), ("up", 0), ("down", 2)] {
                assert_eq!(key(stroke, window, cx), action(index).model_row_index());
            }
            assert!(picker.offset().y < px(0.));
            assert!(draw(window, cx).iter().any(|(item, _)| *item == action(2)));
            let cursor_lights = |cx: &App| panel.read(cx).command_hover.keys()
                .filter(|(_, _, id, _)| *id == crate::backend_interactions::MODEL_CURSOR).count();
            assert_eq!(cursor_lights(cx), 1);
            key("enter", window, cx);
            panel.update(cx, |panel, cx| panel.set_model_query(opening, "no matches", cx));
            assert_eq!(key("enter", window, cx), None);
            draw(window, cx);
            assert_eq!(cursor_lights(cx), 0);
        }).unwrap();
        assert_eq!(&*requests.borrow(), &[(REVISION, action(0)), (REVISION, action(0)), (REVISION, action(JUMP)),
            (REVISION, action(COUNT - 1)), (REVISION, action(2))]);
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

struct Probe {
    presentation: Presentation,
    transcript: ScrollHandle,
    painted: Rc<Cell<Option<PaintWitness>>>,
    open: bool,
    interactive: bool,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let painted = self.painted.clone();
        let page = canvas(
            |bounds, window, _| (bounds, window.content_mask().bounds),
            move |bounds, prepaint, window, _| {
                assert_eq!(prepaint, (bounds, window.content_mask().bounds));
                window.paint_quad(gpui::fill(bounds, rgb(0xffffff)));
                painted.set(Some(prepaint));
            },
        ).w_full().h(px(320.)).flex_none();
        let presentation = &self.presentation;
        let pages = presentation.viewport(presentation.motion.target.unwrap_or(DrawerPage::Model),
            presentation.scroll.as_ref().unwrap(), page, self.interactive, |_| Some((px(0.), div())));
        div().relative().size_full()
            .child(div().id("picker-test-transcript").size_full().overflow_y_scroll()
                .track_scroll(&self.transcript).child(div().h(px(1000.)).flex_none()))
            .when(self.open, |root| root.child(div().absolute().left(px(40.)).top(px(48.))
                .w(px(300.)).h(px(96.)).flex().occlude()
                .child(div().w(px(16.)).flex_none())
                .child(pages)
                .child(div().w(px(16.)).flex_none())))
    }
}

#[test]
fn picker_push_pull_paints_at_prepaint_pose_and_isolates_real_wheel_packets() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let picker = ScrollHandle::new();
        let transcript = ScrollHandle::new();
        let painted = Rc::new(Cell::new(None));
        let mut fixture = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(500.), px(400.))))),
            ..Default::default()
        }, |_, cx| {
            let mut presentation = Presentation::default();
            presentation.attach_scroll(SmoothScrollHandle::new(picker.clone()));
            presentation.last = Some((Model, PickerCopy::default()));
            presentation.advance(Some(Model.into()), true, 0., false);
            let view = cx.new(|_| Probe { presentation, transcript: transcript.clone(),
                painted: painted.clone(), open: true, interactive: true });
            fixture = Some(view.clone());
            view
        }).unwrap();
        let fixture = fixture.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let draw = |window: &mut Window, cx: &mut App| {
                painted.set(None);
                window.refresh();
                window.draw(cx).clear(cx);
                painted.get()
            };
            let switch = |page, now, cx: &mut App| fixture.update(cx, |view, cx| {
                view.presentation.change_page(Some(page));
                view.presentation.last = Some((page, PickerCopy::default()));
                assert_eq!(view.presentation.advance(Some(page.into()), true, now, false), (true, true));
                cx.notify();
            });
            let packet = |position: Point<Pixels>, delta, source| ScrollEvent { position, delta, source,
                touch_phase: TouchPhase::Moved, ..Default::default() };
            let send = |event, window: &mut Window, cx: &mut App| window.dispatch_event(PlatformInput::Scroll(event), cx).propagate;
            draw(window, cx).expect("initial destination paint");
            assert!(picker.max_offset().y > px(100.));
            let viewport = picker.bounds();
            let y = viewport.center().y;
            let side = point(viewport.left() - px(8.), y);
            let lines = ScrollDelta::Lines(point(0., -1.));
            let pixels = ScrollDelta::Pixels(point(px(0.), px(-12.)));

            // The headless platform withholds active-window writes. Dispatch receipts
            // distinguish the actual picker listener from a passive occlusion hit,
            // and the lower GPUI-native scroll handle detects any leak.
            let check = |target, ghost, window: &mut Window, cx: &mut App| {
                for (delta, source) in [(lines, ScrollSource::Pointer), (pixels, ScrollSource::Pointer),
                    (pixels, ScrollSource::Touch)] {
                    assert!(!send(packet(target, delta, source), window, cx), "destination owns the packet");
                    assert!(send(packet(ghost, delta, source), window, cx), "ghost has no wheel listener");
                    assert!(send(packet(side, delta, source), window, cx), "spacer occludes without scrolling");
                    assert_eq!(picker.offset().y, px(0.));
                    assert_eq!(transcript.offset().y, px(0.));
                }
            };

            switch(Thinking, 1., cx);
            fixture.update(cx, |view, _| { view.presentation.advance(Some(Thinking.into()), true, 1.08, false); });
            let (bounds, mask) = draw(window, cx).expect("nonzero push paint");
            assert!(viewport.left() < bounds.left() && bounds.left() < viewport.right());
            // Div prepaint snaps its origin to physical pixels; the aperture
            // keeps the host's continuous logical pose for its clip.
            let snap_tolerance = px(1. / window.scale_factor());
            assert!((mask.left() - bounds.left()).abs() <= snap_tolerance);
            let ghost = point((viewport.left() + mask.left()) * 0.5, y);
            check(mask.center(), ghost, window, cx);

            fixture.update(cx, |view, _| {
                // Blur retires old listeners immediately, before the next draw.
                view.presentation.retire_scroll();
                view.interactive = false;
                assert!(view.presentation.last.is_some() && view.presentation.ghost.is_some());
                assert_eq!(view.presentation.advance(Some(Thinking.into()), false, 1.08, false), (false, true));
            });
            assert!(!send(packet(mask.center(), pixels, ScrollSource::Touch), window, cx));
            assert_eq!(draw(window, cx), Some((bounds, mask)), "paused input keeps the painted pose");
            assert!(!send(packet(mask.center(), pixels, ScrollSource::Touch), window, cx));
            assert_eq!(picker.offset().y, px(0.));
            assert_eq!(transcript.offset().y, px(0.));
            fixture.update(cx, |view, _| {
                view.interactive = true;
                assert_eq!(view.presentation.advance(Some(Thinking.into()), true, 1.08, false), (false, true));
            });
            assert_eq!(draw(window, cx), Some((bounds, mask)), "refocus resumes the same pose");
            check(mask.center(), ghost, window, cx);

            switch(Model, 1.09, cx);
            let (bounds, mask) = draw(window, cx).expect("nonzero reversed pull paint");
            assert!(viewport.left() < bounds.right() && bounds.right() < viewport.right());
            assert!((mask.right() - bounds.right()).abs() <= snap_tolerance);
            let old_ghost = point((viewport.right() + mask.right()) * 0.5, y);
            check(mask.center(), old_ghost, window, cx);

            fixture.update(cx, |view, _| { view.presentation.advance(Some(Model.into()), true, 1.10, true); });
            let (_, mask) = draw(window, cx).expect("static picker paint");
            assert_eq!(mask, viewport);
            assert!(!send(packet(old_ghost, pixels, ScrollSource::Touch), window, cx));
            assert_eq!(transcript.offset().y, px(0.));

            fixture.update(cx, |view, cx| {
                view.presentation.advance(Some(Model.into()), true, 2., false);
                let smooth = view.presentation.scroll.as_ref().unwrap().clone();
                smooth.set_animation_enabled(true);
                assert!(smooth.host_wheel(&packet(old_ghost, lines, ScrollSource::Pointer), window));
                assert_eq!(view.presentation.advance(None, false, 2., false), (true, false));
                assert!(view.presentation.last.is_none() && view.presentation.ghost.is_none());
                assert_eq!(smooth.advance_host(true), (false, false));
                view.open = false;
                cx.notify();
            });
            assert!(!send(packet(old_ghost, pixels, ScrollSource::Pointer), window, cx), "retired painted lane still isolates");
            assert_eq!(picker.offset().y, px(0.));
            assert!(draw(window, cx).is_none());
            send(packet(old_ghost, pixels, ScrollSource::Pointer), window, cx);
            assert!(transcript.offset().y < px(0.), "hidden drawer returns the lane to the transcript");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
