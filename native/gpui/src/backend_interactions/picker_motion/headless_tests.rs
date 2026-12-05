use super::*;
use crate::backend_interactions::PickerSurface;
use gpui::{AnyWindowHandle, PlatformInput, Point, Render, ScrollDelta, ScrollSource, TouchPhase,
    WindowBounds, WindowOptions, canvas, size};
use ModelSearchKind::{Model, Thinking};

type PaintWitness = (Bounds<Pixels>, Bounds<Pixels>);

struct Probe {
    presentation: Presentation,
    picker: ScrollHandle,
    transcript: ScrollHandle,
    painted: Rc<Cell<Option<PaintWitness>>>,
    open: bool,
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
        let pages = self.presentation.render(page.into_any_element(), NativePalette::default(), false);
        div().relative().size_full()
            .child(div().id("picker-test-transcript").size_full().overflow_y_scroll()
                .track_scroll(&self.transcript).child(div().h(px(1000.)).flex_none()))
            .when(self.open, |root| root.child(div().absolute().left(px(40.)).top(px(48.))
                .w(px(300.)).h(px(96.)).flex().occlude()
                .child(div().w(px(16.)).flex_none())
                .child(PickerSurface::viewport("picker-test-viewport", &self.picker, pages, true))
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
            presentation.attach_scroll(picker.clone());
            presentation.last = Some((Model, PickerCopy::default()));
            presentation.advance(Some(Model), true, 0., false);
            let view = cx.new(|_| Probe { presentation, picker: picker.clone(), transcript: transcript.clone(),
                painted: painted.clone(), open: true });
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
                assert_eq!(view.presentation.advance(Some(page), true, now, false), (true, true));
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
            fixture.update(cx, |view, _| { view.presentation.advance(Some(Thinking), true, 1.08, false); });
            let (bounds, mask) = draw(window, cx).expect("nonzero push paint");
            assert!(viewport.left() < bounds.left() && bounds.left() < viewport.right());
            // Div prepaint snaps its origin to physical pixels; the aperture
            // keeps the host's continuous logical pose for its clip.
            let snap_tolerance = px(1. / window.scale_factor());
            assert!((mask.left() - bounds.left()).abs() <= snap_tolerance);
            check(mask.center(), point((viewport.left() + mask.left()) * 0.5, y), window, cx);

            switch(Model, 1.09, cx);
            let (bounds, mask) = draw(window, cx).expect("nonzero reversed pull paint");
            assert!(viewport.left() < bounds.right() && bounds.right() < viewport.right());
            assert!((mask.right() - bounds.right()).abs() <= snap_tolerance);
            let old_ghost = point((viewport.right() + mask.right()) * 0.5, y);
            check(mask.center(), old_ghost, window, cx);

            fixture.update(cx, |view, _| { view.presentation.advance(Some(Model), true, 1.10, true); });
            let (_, mask) = draw(window, cx).expect("static picker paint");
            assert_eq!(mask, viewport);
            assert!(!send(packet(old_ghost, pixels, ScrollSource::Touch), window, cx));
            assert_eq!(transcript.offset().y, px(0.));

            fixture.update(cx, |view, cx| {
                view.presentation.advance(Some(Model), true, 2., false);
                let smooth = view.presentation.scroll.as_ref().unwrap().clone();
                assert!(smooth.stage_host_wheel(&packet(old_ghost, lines, ScrollSource::Pointer), window));
                view.presentation.suspend();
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
