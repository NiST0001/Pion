//! Measured session feedback and shared bounded hover/selection ownership.
use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, Bounds, Hitbox, HitboxBehavior, Pixels, Point,
    SharedString, Window, bounds, canvas, fill, linear_color_stop, linear_gradient,
    point, prelude::*, px, rgb, size,
};
use gpui_base::Button;

use crate::controls::{ControlIcon, content_glass, ember, paint_icon};

use super::{SidebarView, session_list::card::CardFace};

pub(super) const MARK_BOX: f32 = 20.;
pub(super) const ROW_INSET: f32 = 3.;
pub(super) const UNREAD_INK: u32 = 0x79dcff;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DocumentSignal { Pending, Unread, Running }

const FADE_IN: f64 = 0.16;
const FADE_OUT: f64 = 0.085;
// The card recipe includes a 9% hover floor. Offset it so secondary
// selections settle at 5% of the active card, including while hovered.
const SECONDARY_MIX: f32 = (0.05 - 0.09) / 0.91;
type Target = (SharedString, Geometry, f32);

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
    gold_span: f32,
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
    targets: Vec<Target>,
}

#[derive(Default)]
struct Fades {
    slots: Vec<Option<Fade>>,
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
        fades.frame.ready = false;
        fades.frame.candidate = None;
        fades.frame.targets.clear();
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
                let step = (dt.max(0.) / duration) as f32 * fade.gold_span;
                let remaining = fade.target_gold - fade.next_gold;
                if remaining.abs() <= step { fade.target_gold } else { fade.next_gold + step.copysign(remaining) }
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

    fn measure(&self, id: &SharedString, geometry: Geometry, hit: Option<Hitbox>, selected: Option<f32>) {
        let mut fades = self.0.borrow_mut();
        for fade in fades.slots.iter_mut().flatten() {
            if &fade.id == id && (fade.geometry == geometry || selected.is_some()) {
                // The selected owner follows scrolling/disclosure geometry without
                // restarting its displayed colour or brightness on every frame.
                fade.geometry = geometry;
                fade.measured = true;
            }
        }
        if let Some(mix) = selected {
            fades.frame.targets.push((id.clone(), geometry, mix));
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
            let mut targets = std::mem::take(&mut fades.frame.targets);
            if immediate {
                fades.slots.clear();
            } else if !admitted || occluded {
                // Input ownership changes retire plain hover immediately. Current
                // and outgoing selection colors keep their measured fade ownership.
                for slot in &mut fades.slots {
                    if slot.as_ref().is_some_and(|fade| {
                        fade.target_gold == 0. && fade.shown_gold == 0.
                            && !targets.iter().any(|(id, _, _)| id == &fade.id)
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
            if let Some((id, geometry, _)) = target
                && !targets.iter().any(|(key, _, _)| *key == id)
            {
                targets.push((id, geometry, 0.));
            }
            if !immediate { fades.retarget(&targets); }
            fades.frame.targets = targets;
        }
        for (slot, fade) in fades.slots.iter().enumerate() {
            if let Some(fade) = fade.as_ref().filter(|fade| &fade.id == id) {
                return (slot, fade.gain(), fade.shown_gold, false);
            }
        }
        if immediate && let Some((slot, (_, _, mix))) = fades.frame.targets.iter().enumerate()
            .find(|(_, (key, _, _))| key == id)
        {
            return (slot, 0., *mix, true);
        }
        (0, 0., 0., false)
    }
}

impl Fades {
    fn retarget(&mut self, targets: &[Target]) {
        // Reserve space for every visible selection plus outgoing feedback.
        let capacity = (targets.len() + 2).max(4);
        if self.slots.len() < capacity { self.slots.resize_with(capacity, || None); }
        for slot in &mut self.slots {
            let Some(fade) = slot.as_mut().filter(|fade| fade.measured) else {
                *slot = None;
                continue;
            };
            let target = targets.iter().find(|(id, geometry, _)| id == &fade.id && geometry == &fade.geometry);
            let entering = target.is_some();
            // Outgoing rows freeze their last painted color while dimming.
            let target_gold = target.map_or(fade.shown_gold, |t| t.2);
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
                // Secondary → active spans more than the hover → active interval.
                fade.gold_span = (target_gold - fade.shown_gold).abs().max(1.);
            }
            if !entering && fade.shown == 0. {
                *slot = None;
            }
        }
        for (id, geometry, gold) in targets {
            if self.slots.iter().flatten().any(|fade| &fade.id == id && &fade.geometry == geometry) {
                continue;
            }
            // Rapid changes reuse the dimmest outgoing slot.
            let i = self.slots.iter().position(Option::is_none).unwrap_or_else(|| {
                self.slots.iter().enumerate()
                    .filter(|(_, slot)| !slot.as_ref().unwrap().entering)
                    .min_by(|(_, a), (_, b)| a.as_ref().unwrap().shown.total_cmp(&b.as_ref().unwrap().shown))
                    .map(|(i, _)| i)
                    .expect("slots cover all visible targets")
            });
            self.slots[i] = Some(Fade {
                id: id.clone(),
                geometry: *geometry,
                measured: true,
                entering: true,
                shown: 0.,
                next: 0.,
                shown_gold: *gold,
                next_gold: *gold,
                target_gold: *gold,
                gold_span: 1.,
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
        selection: Option<bool>,
        dragging: bool,
        enabled: bool,
        group_inset: Option<f32>,
        cards: Option<crate::glass_window::SessionCards>,
        sidebar: gpui::WeakEntity<Self>,
        window: &mut Window, cx: &mut App,
    ) -> Button {
        let hover_owner = sidebar.clone();
        let mark_id = id.clone();
        let fades = self.session_fades.clone();
        // A drag source owns a normal fade slot even when it was unselected,
        // keeping its four light IDs distinct from the active card.
        let selection = if dragging { Some(1.) }
            else { selection.map(|active| if active { 1. } else { SECONDARY_MIX }) };
        let oneiron_card = self.oneiron && session;
        let corner_light = oneiron_card && !self.forced_colors;
        let show_marker = !corner_light || self.ui_lights;
        let tilt = cards.is_some() && !self.reduced && !cx.reduce_motion();
        let (button, lift) = if tilt {
            crate::p4_models::panel_style::feedback(button, id.clone().into(), 0,
                enabled && self.running && !self.panel_open && !self.session_marks_blocked,
                crate::theme::NativePalette::DivisionDark, window, cx)
        } else { (button, 0.) };
        let measure = show_marker || cards.is_some();
        let marker = canvas(
            move |slot, window, cx| {
                let viewport = window.viewport_size();
                // The absolute canvas measures the full button. Scrolling and
                // disclosure crop its visible support without moving the cuts.
                let row = window
                    .content_mask()
                    .bounds
                    .intersect(&bounds(point(px(0.), px(0.)), viewport));
                let mask = row;
                let row = mask.intersect(&slot);
                if row.size.width <= px(0.) || row.size.height <= px(0.) {
                    return None;
                }
                let sidebar = sidebar.upgrade()?;
                let view = sidebar.read(cx);
                let ordinary = window.is_visible() && view.show_sessions();
                let exposed = super::below_topbar(mask, view.top_inset);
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
                // The hitbox stays in the layout slot. Glass, ink and lamps use the same projected cut.
                let card = if let Some(cards) = &cards {
                    if !ordinary { return None; }
                    let (face, patch, pose) = CardFace::new(slot).projected(mask, viewport, window.mouse_position(), lift)?;
                    if pose.lifted() {
                        crate::p4_models::panel_style::project_label(slot, face.bounds());
                    }
                    cards.borrow_mut().push((patch, pose));
                    if !show_marker { return None; }
                    face.visible_clip(exposed).map(|clip| (face, clip))
                } else {
                    oneiron_card.then(|| CardFace::new(slot))
                        .and_then(|face| face.visible_clip(row).map(|clip| (face, clip)))
                };
                let group_glass = group_inset.map(|inset| {
                    let area = group_glass_bounds(slot, inset);
                    let lift = if allowed && enabled && !immediate {
                        fades.0.borrow().slots.iter().flatten()
                            .find(|f| f.id == mark_id && f.geometry == geometry)
                            .map_or(0., |f| f.next * f.next * (3. - 2. * f.next))
                    } else { 0. };
                    content_glass::register_floating(area, 8., lift, window);
                    area
                });
                let mark_visible = if oneiron_card { card.is_some() }
                    else if let Some(area) = group_glass { !area.intersect(&row).is_empty() }
                    else { session_wash_visible(slot, row) };
                let mark_enabled = allowed && (selection.is_some() || (enabled && animate)) && mark_visible;
                let selection_visible = (selection.is_some() || dragging) && mark_enabled;
                let drag_gain = (dragging && mark_enabled && card.is_some() && !forced)
                    .then(|| if animate { view.sort_pulse() } else { 1. });
                if mark_enabled {
                    let hit = (enabled && animate && mouse_hover_allowed(window, cx)
                        && window.is_window_hovered()
                        && row.contains(&window.mouse_position()))
                    .then(|| window.insert_hitbox(row, HitboxBehavior::Normal));
                    fades.measure(&mark_id, geometry, hit, selection);
                }
                Some(MarkFrame {
                    mark_enabled,
                    selection_visible,
                    drag_gain,
                    card,
                    group_glass,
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
                let gain = if static_mark { 1. } else { gain };
                if let Some(area) = frame.group_glass {
                    if frame.mark_enabled && gain > 0. {
                        if frame.immediate {
                            window.paint_quad(fill(gpui::Bounds::new(area.origin, gpui::size(px(2.), area.size.height)), rgb(crate::theme::SIGNAL_ORANGE)));
                        } else { content_glass::paint_lift(area, 8., gain, window); }
                    }
                } else if !frame.mark_enabled {
                    return;
                } else if let Some((card, clip)) = frame.card {
                    if frame.forced {
                        if static_mark || frame.selection_visible {
                            card.paint_forced(clip, frame.selection_visible, window);
                        }
                    } else if gain > 0. || frame.drag_gain.is_some() {
                        // The live drag uses this same four-corner recipe for every
                        // selection state; unrelated rows keep their usual feedback.
                        let (gain, mix) = frame.drag_gain.map_or((gain, selected_mix), |pulse| (pulse, 1.));
                        frame.shared.borrow_mut().lights.extend(card.corner_lights(
                            fade_slot, clip, window.viewport_size(), gain, mix,
                        ));
                    }
                } else if frame.forced {
                    if static_mark || frame.selection_visible {
                        window.paint_quad(fill(session_strip(slot), rgb(0xffffff)));
                    }
                } else {
                    paint_session_wash(window, slot, gain, selected_mix);
                }
                if !frame.immediate {
                    frame.shared.borrow_mut().session_hover_tick |= frame.fades.moving();
                }
            },
        );
        button.relative().when(measure, |button| button.child(marker.absolute().inset_0().size_full()))
            .when(show_marker && !tilt, |button| button.on_hover(move |_, _, cx| {
                let _ = hover_owner.update(cx, |_, cx| cx.notify());
            }))
            .when_some(disclosure, |button, open| button.child(canvas(|_, _, _| (), move |slot, _, window, _| {
                let rotation = (open.clamp(0., 1.) - 1.) * std::f32::consts::FRAC_PI_2;
                let scale = if group_inset.is_some() { 0.85 } else { 1. };
                paint_icon(ControlIcon::ChevronDown, slot, rotation, [scale; 2], window);
            }).size(px(MARK_BOX)).flex_none()))
    }

    pub(super) fn session_document(&self, signal: Option<DocumentSignal>, in_target: bool) -> impl IntoElement + use<> {
        use DocumentSignal::*;
        let forced = self.forced_colors;
        let (color, light) = match signal {
            Some(Pending) => (0xff3730, Some([1., 0.013, 0.008])),
            Some(Unread) => (UNREAD_INK, Some([0.14, 0.66, 1.])),
            Some(Running) => (ember::RUNNING_INK, Some(ember::RUNNING_LIGHT)),
            None => (0xd3c7be, None),
        };
        let inset = self.top_inset;
        let light = light.filter(|_| in_target && self.ui_lights && !forced);
        let tick = (signal == Some(Running) && light.is_some() && self.running && !self.reduced && !self.session_marks_blocked)
            .then(|| self.shared.clone());
        let power = if tick.is_some() { 0.7 + 1.1 * ember::RUNNING_PULSE.sample(self.now) } else { 1.65 };
        let ink = rgb(if forced { 0xffffff } else { color }).opacity(if light.is_some() { 0.6 } else { 1. });
        // In monochrome, emphasize the outline, the text, or both using just the six strokes.
        let outline = px(if forced && matches!(signal, Some(Pending | Running)) { 1. } else { 0.5 });
        let lines = px(if forced && matches!(signal, Some(Unread | Running)) { 1. } else { 0.5 });
        canvas(move |slot, window, _| {
            // One set of projected centerlines for both the sharp ink and the finite lamps.
            let strokes = document_strokes(slot, outline, lines);
            let clip = super::below_topbar(window.content_mask().bounds, inset);
            if let Some(light) = light && !clip.is_empty() && strokes.iter().any(|&(a, b, half)|
                Bounds::from_corners(a, b).dilate(half).intersects(&clip)) {
                window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
                    for (start, end, _) in strokes {
                        content_glass::light(window, start, Some(end), 1.4, power, light);
                    }
                });
                if let Some(shared) = &tick { shared.borrow_mut().session_hover_tick = true; }
            }
            strokes
        }, move |_, strokes, window, _| {
            for (start, end, half) in strokes {
                window.paint_quad(fill(Bounds::from_corners(start, end).dilate(half), ink));
            }
        }).size(px(MARK_BOX)).flex_none()
    }
}

fn document_strokes(slot: Bounds<Pixels>, outline: Pixels, lines: Pixels) -> [(Point<Pixels>, Point<Pixels>, Pixels); 6] {
    let b = crate::p4_models::panel_style::projected_icon(slot);
    let at = |x: f32, y: f32| b.origin + point(b.size.width * (x / MARK_BOX), b.size.height * (y / MARK_BOX));
    [(7.5, 4.5, 16.5, 4.5, outline), (7.5, 5.5, 7.5, 14.5, outline), (16.5, 5.5, 16.5, 14.5, outline),
        (7.5, 15.5, 16.5, 15.5, outline), (10.5, 8.5, 13.5, 8.5, lines), (10.5, 11.5, 13.5, 11.5, lines)]
        .map(|(x, y, u, v, half)| (at(x, y), at(u, v), half))
}

pub(super) fn file_icon() -> impl IntoElement + gpui::Styled {
    canvas(|slot, _, _| document_strokes(slot, px(0.5), px(0.5)), |_, strokes, window, _| {
        for (start, end, half) in strokes {
            window.paint_quad(fill(Bounds::from_corners(start, end).dilate(half), rgb(0xeff5f8)));
        }
    }).size(px(MARK_BOX)).flex_none()
}

pub(super) fn session_card_arrow(forced: bool) -> impl IntoElement {
    canvas(|_, _, _| (), |slot, _, window, _| {
        paint_icon(ControlIcon::ChevronDown, slot, -std::f32::consts::FRAC_PI_2, [1., 1.], window);
    }).size(px(14.)).flex_none().opacity(if forced { 1. } else { 0.52 })
}

fn mouse_hover_allowed(window: &Window, cx: &App) -> bool {
    !window.last_input_was_keyboard() && !window.last_input_was_touch() && !cx.has_active_drag()
}

pub(super) fn group_left(inset: f32) -> f32 { (inset - 6.).max(0.) }

// Measure the whole strip before applying the scroll and disclosure masks.
fn group_glass_bounds(slot: Bounds<Pixels>, inset: f32) -> Bounds<Pixels> {
    let left = px(group_left(inset)).min(slot.size.width);
    let height = slot.size.height.min(px(34.));
    bounds(
        point(slot.left() + left, slot.center().y - height / 2.),
        size((slot.size.width - left - px(10.)).max(px(0.)), height),
    )
}

fn fade_right(window: &mut Window, area: Bounds<Pixels>, color: gpui::Rgba, alpha: f32) {
    window.paint_quad(fill(area, linear_gradient(90.,
        linear_color_stop(color.alpha(alpha), 0.),
        linear_color_stop(color.alpha(0.), 1.))));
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
    let wash = session_wash(slot);
    // Concentrate the bright orange shoulder beside the core; the longer,
    // dark saturated wash leaves the label readable. Both retain the row's
    // content mask and full canvas geometry, including at clip edges.
    fade_right(window, wash, rgb(0xc94b00), 0.48 * gain);
    let shoulder = Bounds {
        size: size(wash.size.width.min(px(32.)), wash.size.height), ..wash
    };
    fade_right(window, shoulder, rgb(0xff7908), 0.50 * gain);
    window.paint_quad(fill(session_strip(slot), rgb(0xff8a16).opacity(gain)));
}

struct MarkFrame {
    mark_enabled: bool,
    selection_visible: bool,
    drag_gain: Option<f32>,
    card: Option<(CardFace, Bounds<Pixels>)>,
    group_glass: Option<Bounds<Pixels>>,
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
    fn group_glass_follows_indent_and_ends_at_the_card_inset() {
        let slot = bounds(point(px(10.), px(20.)), size(px(117.), px(52.)));
        assert_eq!(group_glass_bounds(slot, 16.),
            bounds(point(px(20.), px(29.)), size(px(97.), px(34.))));
        let wide = Bounds { size: size(px(416.), px(52.)), ..slot };
        assert_eq!(group_glass_bounds(wide, 16.).right(), wide.right() - px(10.));
        assert_eq!(group_glass_bounds(slot, 6.).left(), slot.left());
        assert!(group_glass_bounds(slot, 130.).is_empty());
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
        let set = |fades: &HoverFades, id| retarget(fades, None, id);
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
        retarget(fades, selected.map(target), hover.map(target));
    }

    fn retarget(fades: &HoverFades, selected: Option<(SharedString, Geometry)>, hover: Option<(SharedString, Geometry)>) {
        let targets: Vec<_> = selected.into_iter().map(|(id, g)| (id, g, 1.))
            .chain(hover.map(|(id, g)| (id, g, 0.))).collect();
        fades.0.borrow_mut().retarget(&targets);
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
        fades.measure(&id, geometry, None, Some(1.));
        retarget(&fades, Some((id, geometry)), None);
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
        let retarget = |fades: &HoverFades| retarget(fades, Some(card.clone()), Some(group.clone()));
        retarget(&fades);
        fades.advance(FADE_IN / 2., false);
        retarget(&fades);
        fades.retire_corner_lights();
        assert!(fades.0.borrow().slots.iter().flatten().all(|fade| fade.id != card.0));
        assert_eq!(sample(&fades, "group"), (0.5, 0.));
        assert!(fades.moving());
        fades.advance(FADE_IN, false);
        fades.0.borrow_mut().retarget(&[(group.0, group.1, 0.)]);
        assert_eq!(sample(&fades, "group"), (1., 0.));
        assert!(!fades.moving());
    }

    #[test]
    fn visible_selections_share_the_active_light_recipe_at_distinct_strengths() {
        let mut fades = HoverFades::default();
        let mut targets: Vec<_> = ["a", "b", "c", "d", "e", "f"].into_iter().map(|name| {
            let (id, geometry) = target(name);
            (id, geometry, if name == "f" { 1. } else { SECONDARY_MIX })
        }).collect();
        fades.0.borrow_mut().retarget(&targets);
        fades.advance(FADE_IN, false);
        fades.0.borrow_mut().retarget(&targets);
        assert!(!fades.moving());
        let viewport = size(px(800.), px(600.));
        let face = bounds(point(px(10.), px(10.)), size(px(320.), px(60.)));
        let card = CardFace::new(face);
        let mut ids = std::collections::HashSet::new();
        let power = |mix| card.corner_lights(0, face, viewport, 1., mix).next().unwrap().power;
        for (slot, fade) in fades.0.borrow().slots.iter().flatten().enumerate() {
            for light in card.corner_lights(slot, face, viewport, fade.gain(), fade.shown_gold) {
                assert!(ids.insert(light.id));
                if fade.id.as_ref() == "f" { assert_eq!(light.power, power(1.)); }
                else {
                    assert!((light.power / power(1.) - 0.05).abs() < 1e-6);
                    assert!(light.power < power(0.));
                }
            }
        }
        assert_eq!(ids.len(), targets.len() * 4);
        targets[0].2 = 1.;
        targets[5].2 = SECONDARY_MIX;
        fades.0.borrow_mut().retarget(&targets);
        assert_eq!(sample(&fades, "a"), (1., SECONDARY_MIX));
        fades.advance(FADE_IN.max(FADE_OUT), false);
        fades.0.borrow_mut().retarget(&targets);
        assert_eq!(sample(&fades, "a"), (1., 1.));
        assert!((sample(&fades, "f").1 - SECONDARY_MIX).abs() < 1e-6);
        assert!(!fades.moving());
    }

    #[test]
    fn secondary_hover_keeps_five_percent_and_an_unselected_drag_gets_its_own_corner_ids() {
        let mut fades = HoverFades::default();
        let targets: Vec<_> = [("active", 1.), ("secondary", SECONDARY_MIX), ("drag", 1.), ("secondary", 0.)]
            .into_iter().map(|(name, mix)| {
                let (id, geometry) = target(name);
                (id, geometry, mix)
            }).collect();
        fades.0.borrow_mut().retarget(&targets);
        fades.advance(FADE_IN, false);
        fades.0.borrow_mut().retarget(&targets);
        assert_eq!(sample(&fades, "secondary"), (1., SECONDARY_MIX));
        assert!(!fades.moving());
        let face = bounds(point(px(10.), px(10.)), size(px(320.), px(60.)));
        let card = CardFace::new(face);
        let viewport = size(px(800.), px(600.));
        let mut ids = std::collections::HashSet::new();
        for (slot, fade) in fades.0.borrow().slots.iter().flatten().enumerate() {
            let pulse = if fade.id.as_ref() == "drag" { 0.2 } else { fade.gain() };
            let lights: Vec<_> = card.corner_lights(slot, face, viewport, pulse, fade.shown_gold).collect();
            assert_eq!(lights.len(), 4);
            assert!(lights.iter().all(|light| ids.insert(light.id)));
            assert!(lights.iter().all(|light| light.power == lights[0].power));
        }
        assert_eq!(ids.len(), 12);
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
        fades.measure(&id, geometry, None, None);
        retarget(&fades, None, Some((id, geometry)));
        assert_eq!(sample(&fades, "a"), (0., 0.));
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 1);
        fades.begin_prepaint();
        fades.begin_prepaint();
        assert_eq!(fades.0.borrow().slots.iter().flatten().count(), 0);
        fades.clear();
        assert!(!fades.moving());
    }
}
