//! Measured session-row rings shared by hover and selection.
use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, BorderStyle, Bounds, Context, Hitbox, HitboxBehavior, Pixels, Point, Rgba,
    SharedString, Window, bounds, canvas, point, prelude::*, px, quad, rgb, rgba, size,
};
use gpui_base::Button;
use pion_ui::sidebar::SidebarMode;

use crate::controls::{ControlIcon, paint_icon};

use super::{
    SidebarView,
    session_orbit::{
        HOVER_RING_IDS, HOVER_RING_RADIUS, HOVER_RING_STROKE, MARK_BOX,
        session_ring_light, radial_support_visible,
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
    shown_gold: f32,
    next_gold: f32,
    target_gold: f32,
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
    selected: Option<(SharedString, Geometry)>,
    immediate_hover: Option<SharedString>,
    immediate_selected: Option<SharedString>,
}

#[derive(Default)]
struct Fades {
    slots: [Option<Fade>; 4],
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
            fade.next_gold = if immediate {
                fade.target_gold
            } else {
                let duration = if fade.target_gold > fade.next_gold { FADE_IN } else { FADE_OUT };
                let step = (dt.max(0.) / duration) as f32;
                fade.next_gold + (fade.target_gold - fade.next_gold).clamp(-step, step)
            };
            changed |= fade.next != fade.shown || fade.next_gold != fade.shown_gold;
        }
        changed
    }

    pub(super) fn moving(&self) -> bool {
        self.0
            .borrow()
            .slots
            .iter()
            .flatten()
            .any(|fade| fade.measured && (fade.shown != fade.target()
                || fade.shown_gold != fade.target_gold))
    }

    fn measure(&self, id: &SharedString, geometry: Geometry, hit: Option<Hitbox>, selected: bool) {
        let mut fades = self.0.borrow_mut();
        for fade in fades.slots.iter_mut().flatten() {
            if &fade.id == id && (fade.geometry == geometry || selected) {
                // The selected owner follows scrolling/disclosure geometry without
                // restarting its displayed colour or brightness on every frame.
                fade.geometry = geometry;
                fade.measured = true;
            }
        }
        if selected {
            fades.frame.selected = Some((id.clone(), geometry));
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
    ) -> (u64, f32, f32, bool) {
        let mut fades = self.0.borrow_mut();
        if !fades.frame.ready {
            fades.frame.ready = true;
            // GPUI resolves hitboxes between prepaint and paint. Rechecking the
            // measured whole button also handles a stationary pointer after unblock.
            let candidate = fades.frame.candidate.take();
            let occluded = candidate
                .as_ref()
                .is_some_and(|(_, _, hit)| !hit.is_hovered(window));
            let selected = fades.frame.selected.take();
            if immediate {
                fades.slots = Default::default();
            } else if !admitted || occluded {
                // Input ownership changes retire plain hover immediately. Current
                // and outgoing selection colors keep their measured fade ownership.
                for slot in &mut fades.slots {
                    if slot.as_ref().is_some_and(|fade| {
                        fade.target_gold == 0. && fade.shown_gold == 0.
                            && !selected.as_ref().is_some_and(|(id, _)| id == &fade.id)
                    }) {
                        *slot = None;
                    }
                }
            }
            let target = candidate.filter(|(_, _, hit)| {
                admitted
                    && window.is_window_hovered()
                    && hit.bounds.contains(&window.mouse_position())
                    && hit.is_hovered(window)
            });
            if immediate {
                fades.frame.immediate_hover = target.map(|(id, _, _)| id);
                fades.frame.immediate_selected = selected.map(|(id, _)| id);
            } else {
                fades.retarget(selected, target.map(|(id, geometry, _)| (id, geometry)));
            }
        }
        for (i, fade) in fades.slots.iter().enumerate() {
            if let Some(fade) = fade.as_ref().filter(|fade| &fade.id == id) {
                return (HOVER_RING_IDS[i], fade.gain(), fade.shown_gold, false);
            }
        }
        (
            HOVER_RING_IDS[if fades.frame.immediate_selected.as_ref() == Some(id) { 0 } else { 1 }],
            0.,
            if fades.frame.immediate_selected.as_ref() == Some(id) { 1. } else { 0. },
            fades.frame.immediate_hover.as_ref() == Some(id)
                || fades.frame.immediate_selected.as_ref() == Some(id),
        )
    }
}

impl Fades {
    fn retarget(
        &mut self,
        selected: Option<(SharedString, Geometry)>,
        hover: Option<(SharedString, Geometry)>,
    ) {
        for slot in &mut self.slots {
            let Some(fade) = slot.as_mut().filter(|fade| fade.measured) else {
                *slot = None;
                continue;
            };
            let gold = selected.as_ref().is_some_and(|(id, geometry)| {
                id == &fade.id && geometry == &fade.geometry
            });
            let entering = gold || hover.as_ref().is_some_and(|(id, geometry)| {
                id == &fade.id && geometry == &fade.geometry
            });
            // Outgoing rows freeze their last painted color while dimming.
            let target_gold = if entering { if gold { 1. } else { 0. } } else { fade.shown_gold };
            if fade.entering == entering {
                fade.shown = fade.next;
            } else {
                fade.next = fade.shown;
                fade.entering = entering;
            }
            if fade.target_gold == target_gold {
                fade.shown_gold = fade.next_gold;
            } else {
                fade.next_gold = fade.shown_gold;
                fade.target_gold = target_gold;
            }
            if !entering && fade.shown == 0. {
                *slot = None;
            }
        }
        for (target, gold) in [(selected, 1.), (hover, 0.)] {
            let Some((id, geometry)) = target else { continue };
            if self.slots.iter().flatten().any(|fade| fade.id == id && fade.geometry == geometry) {
                continue;
            }
            // Four unique source slots cover old/new selection and hover. Under
            // rapid changes, retire the dimmest outgoing row before reusing its ID.
            let i = self.slots.iter().position(Option::is_none).unwrap_or_else(|| {
                self.slots.iter().enumerate()
                    .filter(|(_, slot)| !slot.as_ref().unwrap().entering)
                    .min_by(|(_, a), (_, b)| a.as_ref().unwrap().shown.total_cmp(&b.as_ref().unwrap().shown))
                    .map(|(i, _)| i)
                    .expect("at most two active ring targets")
            });
            self.slots[i] = Some(Fade {
                id,
                geometry,
                measured: true,
                entering: true,
                shown: 0.,
                next: 0.,
                shown_gold: gold,
                next_gold: gold,
                target_gold: gold,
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
                // Session titles are outside this button: its overflow mask
                // measures only the marker action slot. Groups keep their row.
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
                let allowed = ordinary
                    && !view.panel_open
                    && !view.session_marks_blocked
                    && !view.width.clone().active(view.now)
                    && view.shared.borrow().settings_request != Some(true);
                let animate = window.is_window_active() && view.running;
                let forced = view.forced_colors;
                let immediate = view.reduced || forced || !animate;
                let geometry = Geometry { mask: row, center: slot.center() };
                // Selection remains a static state cue while inactive; pointer
                // feedback keeps the original input admission.
                let ring_enabled = allowed && (selected || (enabled && animate)) && hover_ring_visible(geometry);
                let selection_visible = selected && ring_enabled;
                if ring_enabled {
                    let hit = (enabled && animate && mouse_hover_allowed(window, cx)
                        && window.is_window_hovered()
                        && row.contains(&window.mouse_position()))
                    .then(|| window.insert_hitbox(row, HitboxBehavior::Normal));
                    fades.measure(&mark_id, geometry, hit, selection_visible);
                }
                Some(MarkFrame {
                    ring_enabled,
                    selection_visible,
                    forced,
                    immediate,
                    geometry,
                    fades: fades.clone(),
                    shared: view.shared.clone(),
                })
            },
            move |slot, frame, window, cx| {
                let Some(frame) = frame else {
                    return;
                };
                let (ring_id, gain, gold_mix, static_ring) = frame.fades.sample(
                    &id, window, mouse_hover_allowed(window, cx), frame.immediate,
                );
                let static_ring = frame.ring_enabled && static_ring;
                if !frame.forced {
                    let center = xy(frame.geometry.center);
                    let viewport = window.viewport_size();
                    let viewport = [viewport.width.into(), viewport.height.into()];
                    let mut shared = frame.shared.borrow_mut();
                    if frame.ring_enabled {
                        let gain = if static_ring { 1. } else { gain };
                        shared.lights.extend(session_ring_light(
                            ring_id, center, viewport, edges(frame.geometry.mask), gain, gold_mix,
                        ));
                        if !frame.immediate {
                            shared.session_hover_tick |= frame.fades.moving();
                        }
                    }
                }

                if let Some(open) = disclosure {
                    let rotation = (open.clamp(0., 1.) - 1.) * std::f32::consts::FRAC_PI_2;
                    paint_icon(ControlIcon::ChevronDown, slot, rotation, [1., 1.], window);
                } else if frame.forced && !frame.selection_visible && !static_ring {
                    paint_mark_outline(window, slot, HOVER_RING_RADIUS, 1., rgb(0xbbbbbb));
                }
                if frame.forced {
                    if static_ring || frame.selection_visible {
                        paint_mark_outline(window, slot, HOVER_RING_RADIUS, HOVER_RING_STROKE + 1., rgb(0xffffff));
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
    ring_enabled: bool,
    selection_visible: bool,
    forced: bool,
    immediate: bool,
    geometry: Geometry,
    fades: HoverFades,
    shared: super::SidebarState,
}

fn xy(center: Point<Pixels>) -> [f32; 2] {
    [center.x.into(), center.y.into()]
}

fn edges(mask: Bounds<Pixels>) -> [f32; 4] {
    [mask.left(), mask.top(), mask.right(), mask.bottom()].map(f32::from)
}

fn paint_mark_outline(window: &mut Window, slot: Bounds<Pixels>, radius: f32, stroke: f32, color: Rgba) {
    let center = slot.center();
    let outer = px(radius + stroke * 0.5);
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
    fn ring_visibility_uses_its_annulus_instead_of_a_filled_circle() {
        let center = point(px(20.), px(20.));
        let geometry = |x, y, w, h| Geometry {
            mask: bounds(point(px(x), px(y)), size(px(w), px(h))), center,
        };
        assert!(!hover_ring_visible(geometry(19., 19., 2., 2.)));
        assert!(!hover_ring_visible(geometry(11.5, 11.5, 1., 1.)));
        assert!(hover_ring_visible(geometry(12., 19., 1., 2.)));
    }

    #[test]
    fn a_reversal_starts_at_the_last_painted_level_and_settles() {
        let mut fades = HoverFades::default();
        let set = |fades: &HoverFades, id| fades.0.borrow_mut().retarget(None, id);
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

    fn set(fades: &HoverFades, selected: Option<&'static str>, hover: Option<&'static str>) {
        fades.0.borrow_mut().retarget(selected.map(target), hover.map(target));
    }

    fn sample(fades: &HoverFades, id: &str) -> (f32, f32) {
        let fades = fades.0.borrow();
        let fade = fades.slots.iter().flatten().find(|fade| fade.id.as_ref() == id).unwrap();
        (fade.gain(), fade.shown_gold)
    }

    #[test]
    fn selected_ring_follows_geometry_without_restarting_its_fade() {
        let mut fades = HoverFades::default();
        set(&fades, Some("a"), None);
        fades.advance(FADE_IN, false);
        set(&fades, Some("a"), None);
        let (id, mut geometry) = target("a");
        geometry.center.y += px(10.);
        fades.begin_prepaint();
        fades.measure(&id, geometry, None, true);
        fades.0.borrow_mut().retarget(Some((id, geometry)), None);
        assert_eq!(sample(&fades, "a"), (1., 1.));
        assert_eq!(fades.0.borrow().slots[0].as_ref().unwrap().geometry.center, geometry.center);
        assert!(!fades.moving());
    }

    #[test]
    fn selected_hover_is_one_steady_gold_ring_without_continuous_ticks() {
        let mut fades = HoverFades::default();
        set(&fades, Some("a"), Some("a"));
        assert_eq!(sample(&fades, "a"), (0., 1.));
        fades.advance(FADE_IN, false);
        set(&fades, Some("a"), Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 1.));
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 1);
        assert!(!fades.moving());
        assert!(!fades.advance(FADE_IN, false));
        set(&fades, Some("a"), None);
        assert_eq!(sample(&fades, "a"), (1., 1.));
        assert!(!fades.moving());
    }

    #[test]
    fn blue_gold_reversals_discard_unpainted_steps_and_freeze_outgoing_color() {
        let mut fades = HoverFades::default();
        set(&fades, None, Some("a"));
        fades.advance(FADE_IN, false);
        set(&fades, None, Some("a"));
        set(&fades, Some("a"), Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 0.));
        fades.advance(FADE_IN / 2., false);
        set(&fades, Some("a"), Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 0.5));
        fades.advance(FADE_IN / 4., false);
        set(&fades, None, Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 0.5));
        fades.advance(FADE_OUT / 4., false);
        set(&fades, None, Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 0.25));
        fades.advance(FADE_IN / 8., false);
        set(&fades, Some("a"), Some("a"));
        assert_eq!(sample(&fades, "a"), (1., 0.25));
        set(&fades, None, None);
        fades.advance(FADE_OUT / 2., false);
        set(&fades, None, None);
        assert_eq!(sample(&fades, "a"), (0.5, 0.25));
    }

    #[test]
    fn crossing_selection_and_hover_preserves_four_unique_source_slots() {
        let mut fades = HoverFades::default();
        set(&fades, Some("a"), Some("b"));
        fades.advance(FADE_IN, false);
        set(&fades, Some("a"), Some("b"));
        set(&fades, Some("c"), Some("d"));
        assert_eq!(sample(&fades, "a"), (1., 1.));
        assert_eq!(sample(&fades, "b"), (1., 0.));
        assert_eq!(sample(&fades, "c"), (0., 1.));
        assert_eq!(sample(&fades, "d"), (0., 0.));
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 4);
        fades.advance(FADE_IN / 2., false);
        set(&fades, Some("c"), Some("d"));
        assert!(sample(&fades, "a").0 < 1.);
        assert_eq!(sample(&fades, "c"), (0.5, 1.));
        // Rapid crossings reuse only an outgoing slot, preserving both new targets.
        set(&fades, Some("e"), Some("f"));
        assert_eq!(sample(&fades, "e"), (0., 1.));
        assert_eq!(sample(&fades, "f"), (0., 0.));
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 4);
    }

    #[test]
    fn hidden_blocked_and_hover_geometry_changes_retire_without_a_fade() {
        let mut fades = HoverFades::default();
        set(&fades, Some("a"), Some("b"));
        fades.advance(FADE_IN, false);
        set(&fades, Some("a"), Some("b"));
        fades.begin_prepaint();
        // Hidden/blocked rows never remeasure. The first paint retires their slots.
        set(&fades, None, None);
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 0);
        assert!(!fades.moving());
        set(&fades, None, Some("a"));
        fades.advance(FADE_IN, false);
        set(&fades, None, Some("a"));
        fades.begin_prepaint();
        let (id, mut geometry) = target("a");
        geometry.center.x += px(1.);
        fades.measure(&id, geometry, None, false);
        fades.0.borrow_mut().retarget(None, Some((id, geometry)));
        assert_eq!(sample(&fades, "a"), (0., 0.));
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 1);
        fades.begin_prepaint();
        fades.begin_prepaint();
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 0);
        fades.clear();
        assert!(!fades.moving());
    }
}
