use std::cell::RefCell;

use gpui::{
    ContentMask, FocusHandle, KeyDownEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions,
    canvas, prelude::*,
};
use gpui_base::Button;

use super::*;
use crate::sidebar::{
    session_list::measured_row::MeasuredRow,
    tree::{Row, SessionKey, Tree},
};

struct ClipFixture {
    plan: Rc<RowPlan>,
    projection: SlotProjection,
    focus: [FocusHandle; 2],
    routed: Rc<RefCell<Vec<SessionKey>>>,
}

impl Render for ClipFixture {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let (plan, projection, focus, routed) = (
            self.plan.clone(),
            self.projection,
            self.focus.clone(),
            self.routed.clone(),
        );
        canvas(
            move |band, window, cx| {
                let clip = Bounds::new(point(px(0.), px(24.)), size(px(200.), px(556.)));
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    projection
                        .candidates(&plan.slots, clip, 0.)
                        .iter()
                        .filter_map(|slot| {
                            let row = &plan.rows[slot.index].row;
                            let bounds = projection.bounds(slot, band);
                            let height = face_height(row);
                            if !(10..=11).contains(&slot.index)
                                || !has_visible_area(bounds, height, [0., 0.], clip, slot.partial)
                            {
                                return None;
                            }
                            let Row::Session { key, .. } = row else {
                                unreachable!()
                            };
                            let routed = routed.clone();
                            let key = key.clone();
                            let button = Button::new(("session-test", slot.index))
                                .h(px(height))
                                .track_focus(&focus[slot.index - 10])
                                .accessibility_label("Same title")
                                .on_key_down(move |_: &KeyDownEvent, _, _| {
                                    routed.borrow_mut().push(key.clone())
                                });
                            Some(
                                MeasuredRow {
                                    button,
                                    presentation: None,
                                    button_x: 0.,
                                    button_width: None,
                                    glass: None,
                                    action: None,
                                    height,
                                    offset: [0., 0.],
                                    enabled: true,
                                }
                                .prepaint(
                                    bounds,
                                    slot.partial,
                                    window,
                                    cx,
                                ),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            },
            |_, mut rows, window, cx| {
                for row in &mut rows {
                    row.paint(window, cx);
                }
            },
        )
        .size_full()
    }
}

#[test]
fn fractional_clip_contact_yields_no_tab_stop_but_one_device_pixel_routes_to_the_exact_session() {
    let scale = 1.25;
    let mut tree = Tree::demo();
    tree.set_backend_sessions(
        "/fixture",
        (0..12)
            .map(|i| (format!("/fixture/{i}"), "Same title".into()))
            .collect(),
    );
    let plan = Rc::new(RowPlan::new(tree.display_rows(), scale));
    let edge = &plan.slots[11];
    assert_eq!(edge.device_top, 705.);
    let projection = SlotProjection {
        device_origin: 426.,
        offset_y: px(-406. / scale),
        scale,
    };
    assert_eq!(projection.edge(edge.device_top), px(580.));
    let one_pixel = SlotProjection {
        offset_y: px(-407. / scale),
        ..projection
    };
    assert_eq!(
        (one_pixel.edge(edge.device_top).as_f32() * scale).round(),
        724.
    );
    let band = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(plan.height)));
    let aperture = Slot {
        title: Default::default(),
        device_bottom: edge.device_top + 3.,
        partial: true,
        ..*edge
    };
    assert_eq!(
        one_pixel.bounds(&aperture, band).size.height,
        px(3. / scale)
    );

    // Inject fractional layout geometry into a headless Button fixture with
    // row interaction enabled. No platform keyboard or compositor is needed.
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        let focus = [(); 2].map(|_| cx.focus_handle());
        let routed = Rc::new(RefCell::new(Vec::new()));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                band.origin,
                size(px(200.), px(640.)),
            ))),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |_, cx| {
                cx.new(|_| ClipFixture {
                    plan,
                    projection,
                    focus: focus.clone(),
                    routed: routed.clone(),
                })
            })
            .unwrap();
        for (visible, projection) in [(false, projection), (true, one_pixel), (false, projection)] {
            window
                .update(cx, |fixture, _, _| fixture.projection = projection)
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                window.focus(&focus[0], cx);
                window.refresh();
                window.draw(cx).clear(cx);
                window.focus_next(cx);
                assert_eq!(focus[1].is_focused(window), visible);
                window.draw(cx).clear(cx);
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse_with_os("enter", cx.platform_info().os)
                            .unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            })
            .unwrap();
        }
        assert_eq!(
            *routed.borrow(),
            [9, 10, 9].map(|i| SessionKey::Backend {
                project: "/fixture".into(),
                route: format!("/fixture/{i}").into(),
            })
        );
        cx.to_async()
            .spawn(async |cx| cx.update(|cx| cx.quit()))
            .detach();
    });
}
