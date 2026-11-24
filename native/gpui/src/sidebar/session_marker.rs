//! Measured session-row hover lamps and mounted selection glass.
use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, BorderStyle, Bounds, Context, Hitbox, HitboxBehavior, PathBuilder, Pixels, Point, Rgba,
    SharedString, Window, bounds, canvas, point, prelude::*, px, quad, rgb, rgba, size,
};
use gpui_base::Button;
use pion_ui::sidebar::SidebarMode;

use crate::{chat_view::measure_local_glass, controls::{ControlIcon, paint_icon}};

use super::{
    SidebarView,
    session_orbit::{
        HOVER_RING_IDS, HOVER_RING_RADIUS, HOVER_RING_STROKE, MARK_BOX, ORBIT_STROKE,
        SELECTED_GLASS_RADIUS, hover_ring_light, orbit_may_be_visible, radial_support_visible,
        visit_orbit, visit_orbit_lights,
    },
};

const FADE_IN: f64 = 0.16;
const FADE_OUT: f64 = 0.22;

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    mask: Bounds<Pixels>,
    center: Point<Pixels>,
}

struct Fade {
    id: SharedString,
    geometry: Geometry,
    measured: bool,
    entering: bool,
    // Retargeting discards any host step that has not actually been painted.
    shown: f32,
    next: f32,
}

impl Fade {
    fn target(&self) -> f32 {
        if self.entering { 1. } else { 0. }
    }

    fn gain(&self) -> f32 {
        let t = self.shown;
        t * t * (3. - 2. * t)
    }
}

#[derive(Default)]
struct Frame {
    ready: bool,
    candidate: Option<(SharedString, Geometry, Hitbox)>,
    immediate_hover: Option<SharedString>,
}

#[derive(Default)]
struct Fades {
    slots: [Option<Fade>; 2],
    frame: Frame,
}

/// The host advances time; the render callbacks only validate and display samples.
#[derive(Clone, Default)]
pub(super) struct HoverFades(Rc<RefCell<Fades>>);

impl HoverFades {
    pub(super) fn clear(&mut self) {
        *self.0.borrow_mut() = Fades::default();
    }

    /// Call from the sidebar's first prepaint, with the light/tick reset.
    pub(super) fn begin_prepaint(&self) {
        let mut fades = self.0.borrow_mut();
        fades.frame = Frame::default();
        for slot in &mut fades.slots {
            if let Some(fade) = slot.as_mut().filter(|fade| fade.measured) {
                fade.measured = false;
            } else {
                *slot = None;
            }
        }
    }

    /// True when a new displayed sample is due, including the final zero.
    pub(super) fn advance(&mut self, dt: f64, immediate: bool) -> bool {
        let mut fades = self.0.borrow_mut();
        let mut changed = false;
        for fade in fades
            .slots
            .iter_mut()
            .flatten()
            .filter(|fade| fade.measured)
        {
            let duration = if fade.entering { FADE_IN } else { FADE_OUT };
            let step = (dt.max(0.) / duration) as f32;
            fade.next = if immediate {
                fade.target()
            } else if fade.entering {
                (fade.next + step).min(1.)
            } else {
                (fade.next - step).max(0.)
            };
            changed |= fade.next != fade.shown;
        }
        changed
    }

    pub(super) fn moving(&self) -> bool {
        self.0
            .borrow()
            .slots
            .iter()
            .flatten()
            .any(|fade| fade.measured && fade.shown != fade.target())
    }

    fn measure(&self, id: &SharedString, geometry: Geometry, hit: Option<Hitbox>) {
        let mut fades = self.0.borrow_mut();
        for fade in fades.slots.iter_mut().flatten() {
            if &fade.id == id && fade.geometry == geometry {
                fade.measured = true;
            }
        }
        if let Some(hit) = hit {
            fades.frame.candidate = Some((id.clone(), geometry, hit));
        }
    }

    fn sample(
        &self,
        id: &SharedString,
        window: &Window,
        admitted: bool,
        immediate: bool,
    ) -> (u64, f32, bool) {
        let mut fades = self.0.borrow_mut();
        if !fades.frame.ready {
            fades.frame.ready = true;
            // GPUI resolves hitboxes between prepaint and paint. Rechecking the
            // measured whole button also handles a stationary pointer after unblock.
            let candidate = fades.frame.candidate.take();
            let occluded = candidate
                .as_ref()
                .is_some_and(|(_, _, hit)| !hit.is_hovered(window));
            if !admitted || occluded || immediate {
                fades.slots = Default::default();
            }
            let target = candidate.filter(|(_, _, hit)| {
                admitted
                    && window.is_window_hovered()
                    && hit.bounds.contains(&window.mouse_position())
                    && hit.is_hovered(window)
            });
            if immediate {
                fades.frame.immediate_hover = target.map(|(id, _, _)| id);
            } else if admitted && !occluded {
                fades.retarget(target.map(|(id, geometry, _)| (id, geometry)));
            }
        }
        for (i, fade) in fades.slots.iter().enumerate() {
            if let Some(fade) = fade.as_ref().filter(|fade| &fade.id == id) {
                return (HOVER_RING_IDS[i], fade.gain(), false);
            }
        }
        (
            HOVER_RING_IDS[0],
            0.,
            fades.frame.immediate_hover.as_ref() == Some(id),
        )
    }
}

impl Fades {
    fn retarget(&mut self, target: Option<(SharedString, Geometry)>) {
        let mut existing = false;
        let mut previous_hover = None;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let Some(fade) = slot.as_mut().filter(|fade| fade.measured) else {
                *slot = None;
                continue;
            };
            if fade.entering {
                previous_hover = Some(i);
            }
            let entering = target.as_ref().is_some_and(|(id, _)| *id == fade.id);
            existing |= entering;
            if fade.entering == entering {
                fade.shown = fade.next;
            } else {
                fade.next = fade.shown;
                fade.entering = entering;
            }
            if !entering && fade.shown == 0. {
                *slot = None;
            }
        }
        if let Some((id, geometry)) = target.filter(|_| !existing) {
            // Preserve the row just exited if both slots were occupied.
            let i = self
                .slots
                .iter()
                .position(Option::is_none)
                .unwrap_or_else(|| 1 - previous_hover.unwrap_or(1));
            self.slots[i] = Some(Fade {
                id,
                geometry,
                measured: true,
                entering: true,
                shown: 0.,
                next: 0.,
            });
        }
    }
}

impl SidebarView {
    pub(super) fn session_marker_button(
        &self,
        button: Button,
        id: SharedString,
        disclosure: Option<f32>,
        selected: bool,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        let sidebar = cx.weak_entity();
        let mark_id = id.clone();
        let fades = self.session_fades.clone();
        let selected = selected && disclosure.is_none();
        let marker = canvas(
            move |slot, window, cx| {
                let viewport = window.viewport_size();
                // The inherited button mask includes its labels, clipped to the scroller.
                let row = window
                    .content_mask()
                    .bounds
                    .intersect(&bounds(point(px(0.), px(0.)), viewport));
                if row.size.width <= px(0.) || row.size.height <= px(0.) {
                    return None;
                }
                let sidebar = sidebar.upgrade()?;
                let view = sidebar.read(cx);
                let ordinary = window.is_visible()
                    && view.motion.mode() == SidebarMode::Sessions
                    && view.motion.target() == SidebarMode::Sessions
                    && !view.motion.is_animating();
                let animate = ordinary
                    && window.is_window_active()
                    && view.running
                    && !view.panel_open
                    && !view.session_marks_blocked
                    && !view.width.clone().active(view.now)
                    && view.shared.borrow().settings_request != Some(true);
                let hover_enabled = enabled && animate;
                let forced = view.forced_colors;
                let immediate = view.reduced || forced;
                let geometry = Geometry { mask: row, center: slot.center() };
                let center = xy(geometry.center);
                let clip = edges(row);
                let selection_visible = selected && ordinary
                    && radial_support_visible(center, clip, 0., SELECTED_GLASS_RADIUS);
                let mut orbit_clip = None;
                if selection_visible && !forced {
                    if let Some(surface) = measure_local_glass(
                        selected_circle(geometry.center), window, |w, h| w.min(h) * 0.5,
                    ) {
                        orbit_clip = Some(surface.clip);
                        let mut shared = view.shared.borrow_mut();
                        debug_assert!(shared.selected_glass.is_none());
                        shared.selected_glass = Some(surface);
                        shared.session_orbit_tick = animate && !immediate
                            && orbit_may_be_visible(center, clip);
                    }
                }
                if hover_enabled && mouse_hover_allowed(window, cx) && hover_ring_visible(geometry) {
                    let hit = (window.is_window_hovered()
                        && row.contains(&window.mouse_position()))
                    .then(|| window.insert_hitbox(row, HitboxBehavior::Normal));
                    fades.measure(&mark_id, geometry, hit);
                }
                Some(MarkFrame {
                    hover_enabled,
                    selection_visible,
                    orbit_clip,
                    forced,
                    immediate,
                    geometry,
                    time: if immediate { 0. } else { view.orbit_seconds },
                    fades: fades.clone(),
                    shared: view.shared.clone(),
                })
            },
            move |slot, frame, window, cx| {
                let Some(frame) = frame else {
                    return;
                };
                let (hover_id, gain, hovered) = frame.fades.sample(
                    &id, window, mouse_hover_allowed(window, cx), frame.immediate,
                );
                let hovered = frame.hover_enabled && hovered;
                if !frame.forced {
                    let center = xy(frame.geometry.center);
                    let viewport = window.viewport_size();
                    let viewport = [viewport.width.into(), viewport.height.into()];
                    let mut shared = frame.shared.borrow_mut();
                    if frame.hover_enabled {
                        let gain = if hovered { 1. } else { gain };
                        shared.lights.extend(hover_ring_light(
                            hover_id, center, viewport, edges(frame.geometry.mask), gain,
                        ));
                        if !frame.immediate {
                            shared.session_hover_tick |= frame.fades.moving();
                        }
                    }
                    if let Some(clip) = frame.orbit_clip {
                        visit_orbit_lights(center, viewport, clip, frame.time, |light| shared.lights.push(light));
                    }
                }

                if let Some(open) = disclosure {
                    let rotation = (open.clamp(0., 1.) - 1.) * std::f32::consts::FRAC_PI_2;
                    paint_icon(ControlIcon::ChevronDown, slot, rotation, [1., 1.], window);
                } else if frame.forced && !frame.selection_visible && !hovered {
                    paint_hover_outline(window, slot, 1., rgb(0xbbbbbb));
                }
                if frame.forced {
                    if hovered {
                        paint_hover_outline(window, slot, HOVER_RING_STROKE + 1., rgb(0xffffff));
                    }
                    if frame.selection_visible {
                        paint_static_orbit(window, slot, rgb(0xffffff));
                    }
                }
            },
        )
        .size(px(MARK_BOX))
        .flex_none();

        // Repaint on native entry/exit, even when this was the only idle row.
        // The callback carries no authority to admit a stale or blocked row.
        button
            .child(marker)
            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
    }
}

fn mouse_hover_allowed(window: &Window, cx: &App) -> bool {
    !window.last_input_was_keyboard() && !window.last_input_was_touch() && !cx.has_active_drag()
}

fn hover_ring_visible(Geometry { mask, center }: Geometry) -> bool {
    let half_stroke = HOVER_RING_STROKE * 0.5;
    radial_support_visible(
        xy(center), edges(mask), HOVER_RING_RADIUS - half_stroke, HOVER_RING_RADIUS + half_stroke,
    )
}

struct MarkFrame {
    hover_enabled: bool,
    selection_visible: bool,
    orbit_clip: Option<[f32; 4]>,
    forced: bool,
    immediate: bool,
    geometry: Geometry,
    time: f64,
    fades: HoverFades,
    shared: super::SidebarState,
}

fn xy(center: Point<Pixels>) -> [f32; 2] {
    [center.x.into(), center.y.into()]
}

fn edges(mask: Bounds<Pixels>) -> [f32; 4] {
    [mask.left(), mask.top(), mask.right(), mask.bottom()].map(f32::from)
}

fn selected_circle(center: Point<Pixels>) -> Bounds<Pixels> {
    let radius = px(SELECTED_GLASS_RADIUS);
    bounds(point(center.x - radius, center.y - radius), size(radius * 2., radius * 2.))
}

fn paint_hover_outline(window: &mut Window, slot: Bounds<Pixels>, stroke: f32, color: Rgba) {
    let center = slot.center();
    let outer = px(HOVER_RING_RADIUS + stroke * 0.5);
    window.paint_quad(quad(
        bounds(
            point(center.x - outer, center.y - outer),
            size(outer * 2., outer * 2.),
        ),
        outer,
        rgba(0),
        px(stroke),
        color,
        BorderStyle::Solid,
    ));
}

fn paint_static_orbit(window: &mut Window, slot: Bounds<Pixels>, color: Rgba) {
    let mut path = PathBuilder::stroke(px(ORBIT_STROKE));
    let mut first = None;
    visit_orbit(0., xy(slot.center()), |[x0, y0], end, _| {
        if first.is_none() {
            first = Some([x0, y0]);
            path.move_to(point(px(x0), px(y0)));
        }
        if Some(end) != first {
            path.line_to(point(px(end[0]), px(end[1])));
        }
    });
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &'static str) -> (SharedString, Geometry) {
        let mask = bounds(point(px(0.), px(0.)), size(px(60.), px(30.)));
        (
            id.into(),
            Geometry {
                mask,
                center: mask.center(),
            },
        )
    }

    #[test]
    fn mounted_circle_uses_the_slot_center_and_has_no_corner_only_visibility() {
        let center = point(px(41.25), px(58.75));
        let circle = selected_circle(center);
        assert_eq!(circle.center(), center);
        let [left, top, right, bottom] = edges(circle);
        assert_eq!((right - left, bottom - top), (36., 36.));
        assert!(!radial_support_visible(xy(center), [left, top, left + 1., top + 1.], 0., SELECTED_GLASS_RADIUS));
        assert!(radial_support_visible(xy(center), [left, 58.0, left + 1., 59.0], 0., SELECTED_GLASS_RADIUS));
    }

    #[test]
    fn a_reversal_starts_at_the_last_painted_level_and_settles() {
        let mut fades = HoverFades::default();
        let set = |fades: &HoverFades, id| fades.0.borrow_mut().retarget(id);
        let gain = |fades: &HoverFades| fades.0.borrow().slots[0].as_ref().unwrap().gain();
        set(&fades, Some(target("a")));
        assert_eq!(gain(&fades), 0.);
        assert!(fades.moving());
        assert!(fades.advance(FADE_IN / 2., false));
        set(&fades, Some(target("a")));
        assert_eq!(gain(&fades), 0.5);
        assert!(fades.advance(FADE_IN / 4., false));
        set(&fades, None);
        assert_eq!(gain(&fades), 0.5);
        assert!(fades.advance(FADE_OUT / 4., false));
        set(&fades, None);
        let leaving = gain(&fades);
        assert!(leaving > 0. && leaving < 0.5);
        set(&fades, Some(target("a")));
        assert_eq!(gain(&fades), leaving);
        assert!(fades.advance(FADE_IN, false));
        set(&fades, Some(target("a")));
        assert_eq!(gain(&fades), 1.);
        assert!(!fades.moving());
    }

    #[test]
    fn crossing_keeps_two_stable_slots_and_unmeasured_rows_retire() {
        let mut fades = HoverFades::default();
        let set = |fades: &HoverFades, id| fades.0.borrow_mut().retarget(Some(target(id)));
        set(&fades, "a");
        fades.advance(FADE_IN, false);
        set(&fades, "a");
        set(&fades, "b");
        fades.advance(FADE_IN / 2., false);
        set(&fades, "b");
        set(&fades, "c");
        assert_eq!(
            fades
                .0
                .borrow()
                .slots
                .each_ref()
                .map(|slot| slot.as_ref().unwrap().id.clone()),
            [SharedString::from("c"), SharedString::from("b")]
        );
        fades.begin_prepaint();
        set(&fades, "a");
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 1);
        fades.clear();
        assert!(!fades.moving());
    }
}
