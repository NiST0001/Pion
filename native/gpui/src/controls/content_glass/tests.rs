use std::{cell::Cell, panic::{AssertUnwindSafe, catch_unwind}};

use super::*;
use gpui::{AnyWindowHandle, Entity, Render, WindowBounds, WindowOptions, div, point, prelude::*, px, size};
use crate::{
    backend_interactions::{CommandDrawer, InteractionPanel, WorkspaceAction, WorkspaceControls},
    backend_models::{ModelAction, ThinkingScale},
    chat_view::{BackendHistory, BackendRow, ChatGlassFrame, ChatView},
};
use gpui_base::Popup;

fn face(x: f32, side: f32) -> ChatGlassSurface {
    ChatGlassSurface { surface: GlassSurface { x, y: 0., width: side, height: side,
        viewport_width: 1200., viewport_height: 800., corner_radius: 2. }, clip: [0., 0., 1200., 800.] }
}

#[test]
fn full_capacity_keeps_every_measured_class_clip_and_order() {
    assert_eq!(MAX_LAYERS, 256);
    let mut snapshot = Snapshot::default();
    let levels = [SurfaceLevel::Base, SurfaceLevel::Raised, SurfaceLevel::BodyRaised,
        SurfaceLevel::TranscriptRaised, SurfaceLevel::BodyTranscriptRaised];
    let original: Vec<_> = (0..MAX_LAYERS).map(|i| {
        let patch = face(i as f32 * 3., 4.);
        (ChatGlassSurface { clip: [patch.surface.x + 0.5, 0., 1200., 800.], ..patch }, levels[i % levels.len()])
    }).collect();
    for &(face, level) in &original { snapshot.push(face, level); }
    assert_eq!(snapshot.scratch, original);
}

#[test]
fn over_capacity_fallback_keeps_parents_and_large_visible_layers_in_order() {
    let mut snapshot = Snapshot::default();
    let original: Vec<_> = (0..MAX_LAYERS).map(|i| {
        let side = match i { 11 => 1., 23 => 2., _ => 4. };
        let level = if i % 2 == 0 { SurfaceLevel::Raised } else { SurfaceLevel::TranscriptRaised };
        (face(i as f32 * 3., side), level)
    }).collect();
    for &(face, level) in &original { snapshot.push(face, level); }
    let base = (face(0., 320.), SurfaceLevel::Base);
    let large = (face(24., 160.), SurfaceLevel::Raised);
    snapshot.push(base.0, base.1);
    snapshot.push(large.0, large.1);
    snapshot.push(base.0, base.1);
    snapshot.push(face(500., 1.), SurfaceLevel::Raised);
    let expected: Vec<_> = original.into_iter().enumerate()
        .filter_map(|(i, face)| (!matches!(i, 11 | 23)).then_some(face))
        .chain([base, large]).collect();
    assert_eq!(snapshot.scratch, expected);
    assert_eq!(SurfaceLevel::Raised.depth(), Some(0.36));
    assert_eq!(SurfaceLevel::TranscriptRaised.depth(), SurfaceLevel::Raised.depth());
}

struct Conversation {
    chat: ChatView,
    frame: Frame,
    drawers: [Entity<InteractionPanel>; 2],
    show_transcript: bool,
    forced: bool,
}

impl Render for Conversation {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.chat.present_history_layout_for_test();
        let history = self.show_transcript.then(|| self.chat.transcript(
            &ChatGlassFrame::new(false), self.forced, false, gpui::WeakEntity::new_invalid(),
        ));
        let drawers = div().w_full().flex().gap_2().flex_none().children(self.drawers.iter().map(|panel|
            div().w(px(260.)).child(CommandDrawer { panel: panel.clone(), interactive: false })));
        collect(div().size_full().flex().flex_col().children(history).child(drawers), self.frame.clone(), !self.forced)
    }
}

#[test]
fn real_history_code_is_scoped_but_model_and_thinking_keep_ordinary_raised() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let frame = Frame::default();
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)), size(px(780.), px(640.)),
        ))), ..Default::default() };
        let win = cx.open_window(options, |window, cx| {
            let drawers = [false, true].map(|thinking| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                panel.update(cx, |panel, cx| {
                    panel.set_controls(Some(WorkspaceControls { revision: 1, auth_revision: 0, history_pending: false,
                        model_label: Some(if thinking { "Thinking" } else { "Model" }.into()),
                        model_actions_enabled: true, model_choices_enabled: true,
                        resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                        actions: vec![(WorkspaceAction::Model(1, ModelAction::Close), "".into()),
                            (WorkspaceAction::Model(1, ModelAction::Choose(0)), "Option".into())],
                    }), cx);
                    if thinking {
                        panel.set_thinking_scale(Some(ThinkingScale { token: 1, snapshot: "fixture".into(),
                            levels: vec![(0, "Low".into()), (1, "High".into())], current: Some(0), desired: None,
                        }), cx);
                    }
                });
                panel
            });
            let mut chat = ChatView::default();
            chat.set_quiet_status(true);
            chat.set_route(false, "fixture");
            chat.set_backend_chat(false, "fixture", vec![], BackendHistory::Loading, String::new(), false);
            cx.new(|_| Conversation { chat, frame: frame.clone(), drawers, show_transcript: true, forced: false })
        }).unwrap();
        let radii = |level| {
            let mut radii: Vec<_> = frame.borrow().surfaces.iter().filter_map(|(patch, kind)|
                (*kind == level).then_some(patch.surface.corner_radius)).collect();
            radii.sort_by(f32::total_cmp);
            radii
        };
        AnyWindowHandle::from(win).update(cx, |view, window, cx| {
            let view = view.downcast::<Conversation>().ok().unwrap();
            let draw = |window: &mut Window, cx: &mut App| {
                // Actual rows first replace estimated heights; let the parent
                // admit those measurements before checking the painted tree.
                for _ in 0..4 { window.refresh(); window.draw(cx).clear(cx); }
            };
            draw(window, cx);
            assert!(radii(SurfaceLevel::TranscriptRaised).is_empty(), "cold loading has no history glass");
            assert_eq!(radii(SurfaceLevel::Raised), [10., 10.]);
            view.update(cx, |fixture, cx| {
                fixture.chat.set_backend_chat(false, "fixture", vec![BackendRow {
                    render_key: Some(1), sdk_id: Some("assistant".into()), latest_page: true, user: false,
                    text: "Use `value`.\n\n```rust\nlet value = 1;\n```".into(), message_time: None, turn_time: None,
                    turn_files: None, user_images: None, tool_group: None, reasoning_summary: None,
                }], BackendHistory::Ready, String::new(), false);
                cx.notify();
            });
            draw(window, cx);
            assert_eq!(radii(SurfaceLevel::TranscriptRaised), [4., 8.], "inline registration and real Markdown block");
            assert_eq!(radii(SurfaceLevel::Raised), [10., 10.], "actual model card and thinking slider");

            for (show_transcript, forced) in [(false, false), (true, true), (true, false)] {
                view.update(cx, |fixture, cx| {
                    fixture.show_transcript = show_transcript;
                    fixture.forced = forced;
                    for panel in &fixture.drawers { panel.update(cx, |panel, cx| panel.set_forced_colors(forced, cx)); }
                    cx.notify();
                });
                draw(window, cx);
                assert_eq!(radii(SurfaceLevel::TranscriptRaised).as_slice(), if show_transcript && !forced { &[4., 8.][..] } else { &[] });
                assert_eq!(radii(SurfaceLevel::Raised).as_slice(), if !forced { &[10., 10.][..] } else { &[] });
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[derive(Default)]
struct Observations {
    current: RefCell<Option<Lease>>,
    untrusted: RefCell<Option<Lease>>,
    popup_paints: Cell<usize>,
    placement: Cell<Option<Bounds<Pixels>>>,
    retire_during_prepaint: Cell<bool>,
}

struct Probe { frame: Frame, enabled: bool, open: bool, observations: Rc<Observations> }
impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let observations = self.observations.clone();
        let mut popup = Popup::new("picker", div().size(px(24.))).absolute().left(px(44.)).top(px(25.));
        if self.open {
            let seen = observations.clone();
            popup = popup.content(div().relative().w(px(100.)).h(px(48.)).overflow_hidden()
                .child(surface(SurfaceLevel::Raised, 7.))
                .child(surface(SurfaceLevel::Raised, 7.))
                .child(canvas(move |bounds, window, _| {
                    assert!(current(window).is_none(), "real Popup prepaints after root scope exits");
                    if let Some(lease) = seen.untrusted.borrow().as_ref() {
                        lease.register(bounds, SurfaceLevel::Raised, 3., window);
                    }
                }, move |_, _, _, _| observations.popup_paints.set(observations.popup_paints.get() + 1))
                    .absolute().inset_0().size_full())
                .child(transcript(canvas(|bounds, window, _| {
                    register(bounds, SurfaceLevel::Raised, 6., window);
                }, |_, _, _, _| {}).absolute().inset_0().size_full())));
        }
        let seen = self.observations.clone();
        let frame = self.frame.clone();
        let popup = popup.on_position(move |position, _| {
            seen.placement.set(Some(position.bounds));
            if seen.retire_during_prepaint.get() { frame.borrow_mut().retire(); }
        });
        collect(div().relative().size_full()
            .child(transcript(div().relative().w(px(180.)).h(px(120.)).child(surface(SurfaceLevel::Base, 8.))))
            .child(transcript(popup))
            .child(canvas({
                let seen = self.observations.clone();
                move |_, window, _| *seen.current.borrow_mut() = current(window)
            }, |_, _, _, _| {}).absolute().inset_0().size_full()), self.frame.clone(), self.enabled)
    }
}

#[test]
fn popup_deferred_draw_publishes_same_window_snapshot_and_retires_hidden_or_stale_faces() {
    gpui_platform::headless().run(|cx| {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(220.), px(180.)));
        let options = || WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let open = |cx: &mut App| {
            let frame = Frame::default();
            let seen = Rc::new(Observations::default());
            let win = cx.open_window(options(), |_, cx| cx.new(|_| Probe {
                frame: frame.clone(), enabled: true, open: true, observations: seen.clone(),
            })).unwrap();
            (win, frame, seen)
        };
        let (win, frame, seen) = open(cx);
        let (other, other_frame, other_seen) = open(cx);
        let draw = |window: &mut Window, cx: &mut App| { window.draw(cx).clear(cx); };
        let radii = |frame: &Frame| frame.borrow().surfaces.iter().map(|(patch, _)| patch.surface.corner_radius).collect::<Vec<_>>();
        AnyWindowHandle::from(win).update(cx, |probe, window, cx| {
            let probe = probe.downcast::<Probe>().ok().unwrap();
            // `open_window` already drew once, letting Popup capture its trigger.
            draw(window, cx);
            assert_eq!(radii(&frame), [8., 7., 6.], "deduplicate actual clipped deferred glass");
            assert_eq!(frame.borrow().surfaces.iter().map(|(_, level)| *level).collect::<Vec<_>>(),
                [SurfaceLevel::Base, SurfaceLevel::TranscriptRaised, SurfaceLevel::TranscriptRaised]);
            let (raised, _) = frame.borrow().surfaces[1];
            let placed_y: f32 = seen.placement.get().unwrap().origin.y.into();
            assert!(placed_y > 25. && (raised.surface.y - placed_y).abs() <= 1.);
            assert!(raised.clip[0] >= raised.surface.x);
            assert!(raised.clip[2] <= raised.surface.x + raised.surface.width);
            assert_eq!(seen.popup_paints.get(), 1);
            let old_lease = seen.current.borrow().clone().unwrap();
            assert!(!old_lease.transcript, "scope unwinds before the next sibling");
            *seen.untrusted.borrow_mut() = Some(Lease { transcript: true, ..old_lease });
            draw(window, cx);
            assert_eq!(radii(&frame), [8., 7., 6.], "a prior lease cannot join the new frame");

            // A foreign Window runs a real popup prepaint while the first
            // Window has a valid, accepting lease. Same frame and generation
            // alone would allow the foreign patch into the first Window.
            let active = Lease::new(&frame, window);
            frame.borrow_mut().accepting = true;
            *other_seen.untrusted.borrow_mut() = Some(Lease { transcript: true, ..active });
            AnyWindowHandle::from(other).update(cx, |_, other_window, cx| draw(other_window, cx)).unwrap();
            assert_eq!(radii(&other_frame), [8., 7., 6.]);
            assert!(frame.borrow().scratch.is_empty());
            frame.borrow_mut().retire();

            seen.retire_during_prepaint.set(true);
            draw(window, cx);
            assert!(frame.borrow().surfaces.is_empty(), "retiring even inside deferred prepaint wins");
            seen.retire_during_prepaint.set(false);
            draw(window, cx);
            assert_eq!(radii(&frame), [8., 7., 6.]);
            probe.update(cx, |view, cx| { view.open = false; cx.notify(); });
            draw(window, cx);
            assert_eq!(radii(&frame), [8.], "closing the real Popup retires just its surface");
            probe.update(cx, |view, cx| { view.enabled = false; view.open = true; cx.notify(); });
            draw(window, cx);
            assert!(frame.borrow().surfaces.is_empty(), "host visibility gate retires both surfaces");
            assert!(current(window).is_none());

            let outer = Lease::new(&frame, window);
            let _outer = ScopeGuard::enter(Some(outer.clone()));
            let inner_frame = Frame::default();
            let inner = Lease::new(&inner_frame, window);
            inner_frame.borrow_mut().accepting = true;
            assert!(catch_unwind(AssertUnwindSafe(|| {
                let _inner = ScopeGuard::enter(Some(inner));
                panic!("failed scoped prepaint");
            })).is_err());
            assert!(!inner_frame.borrow().accepting);
            assert!(current(window).unwrap().frame.ptr_eq(&outer.frame));
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
