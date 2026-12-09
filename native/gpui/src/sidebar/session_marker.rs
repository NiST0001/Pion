//! Measured session feedback and shared bounded hover/selection ownership.
use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, Bounds, Hitbox, HitboxBehavior, Pixels, Point,
    SharedString, Window, bounds, canvas, fill, linear_color_stop, linear_gradient,
    point, prelude::*, px, rgb, rgba, size,
};
use gpui_base::Button;
use pion_ui::sidebar::SidebarMode;

use crate::controls::{ControlIcon, paint_icon};

use super::{SidebarView, session_list::card::CardFace};

pub(super) const MARK_BOX: f32 = 20.;
pub(super) const ROW_INSET: f32 = 3.;

const FADE_IN: f64 = 0.16;
const FADE_OUT: f64 = 0.22;

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    mask: Bounds<Pixels>,
    center: Point<Pixels>,
    corner_light: bool,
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

    pub(super) fn retire_corner_lights(&mut self) {
        let mut fades = self.0.borrow_mut();
        for slot in &mut fades.slots {
            if slot.as_ref().is_some_and(|fade| fade.geometry.corner_light) {
                *slot = None;
            }
        }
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
    ) -> (usize, f32, f32, bool) {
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
        for (slot, fade) in fades.slots.iter().enumerate() {
            if let Some(fade) = fade.as_ref().filter(|fade| &fade.id == id) {
                return (slot, fade.gain(), fade.shown_gold, false);
            }
        }
        let selected = fades.frame.immediate_selected.as_ref() == Some(id);
        (
            if selected { 0 } else { 1 }, // Separate immediate selection and hover IDs.
            0.,
            if selected { 1. } else { 0. },
            selected || fades.frame.immediate_hover.as_ref() == Some(id),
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
            // Four slots cover old/new selection and hover. Rapid changes
            // reuse the dimmest outgoing slot.
            let i = self.slots.iter().position(Option::is_none).unwrap_or_else(|| {
                self.slots.iter().enumerate()
                    .filter(|(_, slot)| !slot.as_ref().unwrap().entering)
                    .min_by(|(_, a), (_, b)| a.as_ref().unwrap().shown.total_cmp(&b.as_ref().unwrap().shown))
                    .map(|(i, _)| i)
                    .expect("at most two active marker targets")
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
        session: bool,
        selected: bool,
        enabled: bool,
        group_inset: Option<f32>,
        sidebar: gpui::WeakEntity<Self>,
    ) -> Button {
        let hover_owner = sidebar.clone();
        let mark_id = id.clone();
        let fades = self.session_fades.clone();
        let selected = selected && session && disclosure.is_none();
        let oneiron_card = self.oneiron && session;
        let corner_light = oneiron_card && !self.forced_colors;
        let show_marker = !corner_light || self.ui_lights;
        let marker = canvas(
            move |slot, window, cx| {
                let viewport = window.viewport_size();
                // The absolute canvas measures the full button. Scrolling and
                // disclosure crop its visible support without moving the cuts.
                let row = window
                    .content_mask()
                    .bounds
                    .intersect(&bounds(point(px(0.), px(0.)), viewport));
                let row = row.intersect(&slot);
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
                    && view.mounted
                    && view.shared.borrow().settings_request != Some(true);
                let animate = window.is_window_active() && view.running;
                let forced = view.forced_colors;
                let immediate = view.reduced || forced || !animate;
                let geometry = Geometry { mask: row, center: slot.center(), corner_light };
                // Selection remains a static state cue while inactive; pointer
                // feedback keeps the original input admission.
                let card = oneiron_card.then(|| CardFace::new(slot))
                    .and_then(|face| face.visible_clip(row).map(|clip| (face, clip)));
                let group_wash = group_inset.map(|inset| group_hover_wash(slot, inset));
                let mark_visible = if oneiron_card { card.is_some() }
                    else if let Some(wash) = group_wash { !wash.intersect(&row).is_empty() }
                    else { session_wash_visible(slot, row) };
                let mark_enabled = allowed && (selected || (enabled && animate)) && mark_visible;
                let selection_visible = selected && mark_enabled;
                if mark_enabled {
                    let hit = (enabled && animate && mouse_hover_allowed(window, cx)
                        && window.is_window_hovered()
                        && row.contains(&window.mouse_position()))
                    .then(|| window.insert_hitbox(row, HitboxBehavior::Normal));
                    fades.measure(&mark_id, geometry, hit, selection_visible);
                }
                Some(MarkFrame {
                    mark_enabled,
                    selection_visible,
                    card,
                    group_wash,
                    forced,
                    immediate,
                    fades: fades.clone(),
                    shared: view.shared.clone(),
                })
            },
            move |slot, frame, window, cx| {
                let Some(frame) = frame else {
                    return;
                };
                let (fade_slot, gain, selected_mix, static_mark) = frame.fades.sample(
                    &id, window, mouse_hover_allowed(window, cx), frame.immediate,
                );
                if !frame.mark_enabled { return; }
                let gain = if static_mark { 1. } else { gain };
                if let Some((card, clip)) = frame.card {
                    if frame.forced {
                        if static_mark || frame.selection_visible {
                            card.paint_forced(clip, frame.selection_visible, window);
                        }
                    } else if gain > 0. {
                        // Publish only after GPUI resolves the measured hover hitbox.
                        frame.shared.borrow_mut().lights.extend(card.corner_lights(
                            fade_slot, clip, window.viewport_size(), gain, selected_mix,
                        ));
                    }
                } else if frame.forced {
                    if static_mark || frame.selection_visible {
                        window.paint_quad(fill(session_strip(slot), rgb(0xffffff)));
                    }
                } else if let Some(wash) = frame.group_wash {
                    if gain > 0. {
                        let ink = rgb(0xd4c9bb);
                        window.paint_quad(fill(wash, linear_gradient(90.,
                            linear_color_stop(ink.opacity(0.16 * gain), 0.),
                            linear_color_stop(ink.opacity(0.), 1.))));
                    }
                } else {
                    paint_session_wash(window, slot, gain, selected_mix);
                }
                if !frame.immediate {
                    frame.shared.borrow_mut().session_hover_tick |= frame.fades.moving();
                }
            },
        );
        let ink = rgb(if self.forced_colors { 0xffffff } else { 0xd3c7be });
        let label_mark = canvas(|_, _, _| (), move |slot, _, window, _| {
            if let Some(open) = disclosure {
                let rotation = (open.clamp(0., 1.) - 1.) * std::f32::consts::FRAC_PI_2;
                let scale = if group_inset.is_some() { 0.85 } else { 1. };
                paint_icon(ControlIcon::ChevronDown, slot, rotation, [scale; 2], window);
            } else if session {
                let center = slot.center() + point(px(2.), px(0.));
                let rect = |x, y, w, h| bounds(center + point(px(x), px(y)), size(px(w), px(h)));
                // A small document glyph, separate from the selection cue.
                for (x, y, w, h) in [(-5., -6., 10., 1.), (-5., -5., 1., 10.), (4., -5., 1., 10.),
                    (-5., 5., 10., 1.), (-2., -2., 4., 1.), (-2., 1., 4., 1.)] {
                    window.paint_quad(fill(rect(x, y, w, h), ink));
                }
            }
        }).size(px(MARK_BOX)).flex_none();
        // With corner lights off, skip this card's measure, paint and hover wakeup.
        // The button and its label still follow the normal input and selection path.
        button.relative().when(show_marker, |button| button
            .child(marker.absolute().inset_0().size_full())
            // Repaint on native entry/exit; the callback grants no hover admission.
            .on_hover(move |_, _, cx| { let _ = hover_owner.update(cx, |_, cx| cx.notify()); }))
            .child(label_mark)
    }
}

pub(super) fn session_card_arrow(forced: bool) -> impl IntoElement {
    canvas(|_, _, _| (), |slot, _, window, _| {
        paint_icon(ControlIcon::ChevronDown, slot, -std::f32::consts::FRAC_PI_2, [1., 1.], window);
    }).size(px(14.)).flex_none().opacity(if forced { 1. } else { 0.52 })
}

fn mouse_hover_allowed(window: &Window, cx: &App) -> bool {
    !window.last_input_was_keyboard() && !window.last_input_was_touch() && !cx.has_active_drag()
}

// Only the leading label area catches a neutral hover tint. Measure it in the
// fixed row bounds so an entering scroll clip never moves the gradient.
fn group_hover_wash(slot: Bounds<Pixels>, inset: f32) -> Bounds<Pixels> {
    let left = px((inset - 4.).max(0.)).min(slot.size.width);
    let height = slot.size.height.min(px(28.));
    bounds(
        point(slot.left() + left, slot.center().y - height / 2.),
        size((slot.size.width - left).min(px(120.)), height),
    )
}

const SESSION_WASH_WIDTH: f32 = 144.;
const SESSION_STRIP_WIDTH: f32 = 3.;

fn session_wash(slot: Bounds<Pixels>) -> Bounds<Pixels> {
    bounds(
        point(slot.left(), slot.top() + px(ROW_INSET)),
        size(slot.size.width.min(px(SESSION_WASH_WIDTH)),
            (slot.size.height - px(ROW_INSET * 2.)).max(px(0.))),
    )
}

fn session_strip(slot: Bounds<Pixels>) -> Bounds<Pixels> {
    let wash = session_wash(slot);
    Bounds { size: size(wash.size.width.min(px(SESSION_STRIP_WIDTH)), wash.size.height), ..wash }
}

fn session_wash_visible(slot: Bounds<Pixels>, mask: Bounds<Pixels>) -> bool {
    let visible = session_wash(slot).intersect(&mask);
    visible.size.width > px(0.) && visible.size.height > px(0.)
}

fn paint_session_wash(window: &mut Window, slot: Bounds<Pixels>, gain: f32, selected_mix: f32) {
    let gain = gain.clamp(0., 1.) * (0.38 + 0.62 * selected_mix.clamp(0., 1.));
    if gain <= 0. { return; }
    let color = |rgb: u32, alpha: f32| rgba((rgb << 8) | (alpha * gain * 255.).round() as u32);
    let wash = session_wash(slot);
    // Concentrate the bright orange shoulder beside the core; the longer,
    // dark saturated wash leaves the label readable. Both retain the row's
    // content mask and full canvas geometry, including at clip edges.
    window.paint_quad(fill(wash, linear_gradient(90.,
        linear_color_stop(color(0xc94b00, 0.48), 0.),
        linear_color_stop(color(0xc94b00, 0.), 1.))));
    let shoulder = Bounds {
        size: size(wash.size.width.min(px(32.)), wash.size.height), ..wash
    };
    window.paint_quad(fill(shoulder, linear_gradient(90.,
        linear_color_stop(color(0xff7908, 0.50), 0.),
        linear_color_stop(color(0xff7908, 0.), 1.))));
    window.paint_quad(fill(session_strip(slot), color(0xff8a16, 1.)));
}

struct MarkFrame {
    mark_enabled: bool,
    selection_visible: bool,
    card: Option<(CardFace, Bounds<Pixels>)>,
    group_wash: Option<Bounds<Pixels>>,
    forced: bool,
    immediate: bool,
    fades: HoverFades,
    shared: super::SidebarState,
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
                corner_light: false,
            },
        )
    }

    #[test]
    fn group_hover_is_inset_centered_and_bounded_at_rail_width() {
        let slot = bounds(point(px(10.), px(20.)), size(px(117.), px(52.)));
        assert_eq!(group_hover_wash(slot, 16.),
            bounds(point(px(22.), px(32.)), size(px(105.), px(28.))));
        let wide = Bounds { size: size(px(416.), px(52.)), ..slot };
        assert_eq!(group_hover_wash(wide, 16.).size.width, px(120.));
    }

    #[test]
    fn session_wash_keeps_full_row_geometry_under_partial_clipping() {
        let slot = bounds(point(px(12.), px(20.)), size(px(300.), px(64.)));
        let wash = session_wash(slot);
        assert_eq!(wash, bounds(point(px(12.), px(23.)), size(px(144.), px(58.))));
        assert_eq!(session_strip(slot).size.width, px(3.));
        assert!(session_wash_visible(slot,
            bounds(point(px(30.), px(40.)), size(px(30.), px(10.)))));
        assert!(!session_wash_visible(slot,
            bounds(point(px(160.), px(40.)), size(px(30.), px(10.)))));
        assert!(!session_wash_visible(slot,
            bounds(point(px(12.), px(20.)), size(px(300.), px(3.)))));
        assert_eq!(session_wash(slot), wash);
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
    fn selected_feedback_follows_geometry_without_restarting_its_fade() {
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
    fn selected_hover_shares_one_fade_slot_without_continuous_ticks() {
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
    fn selection_reversals_discard_unpainted_steps_and_freeze_outgoing_strength() {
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
    fn switching_off_corner_lights_retires_only_the_card_fade_and_its_tick() {
        let mut fades = HoverFades::default();
        let (id, mut geometry) = target("card");
        geometry.corner_light = true;
        let card = (id, geometry);
        let group = target("group");
        let retarget = |fades: &HoverFades| fades.0.borrow_mut().retarget(Some(card.clone()), Some(group.clone()));
        retarget(&fades);
        fades.advance(FADE_IN / 2., false);
        retarget(&fades);
        fades.retire_corner_lights();
        assert!(fades.0.borrow().slots.iter().flatten().all(|fade| fade.id != card.0));
        assert_eq!(sample(&fades, "group"), (0.5, 0.));
        assert!(fades.moving());
        fades.advance(FADE_IN, false);
        fades.0.borrow_mut().retarget(None, Some(group));
        assert_eq!(sample(&fades, "group"), (1., 0.));
        assert!(!fades.moving());
    }

    #[test]
    fn crossing_selection_and_hover_preserves_four_distinct_row_slots() {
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
