//! Inline values on the existing Composer glass; no separate surface.
use gpui::{Div, ElementId, FontWeight, Toggled, div, prelude::*, px, relative, rgb};
use gpui_base::Button;
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
use pion_native_dev::conversation_state::ConversationMode;
use pion_ui::animation::ScalarTransition;

use crate::controls::{ControlIcon, StatusHint, control_icon};
use pion_native_dev::theme::NativePalette;
use super::{SessionControl, SessionControls, StatusAction, ink};

const FOREGROUND: u32 = 0xf1e9df;
const MUTED: u32 = 0xc6baac;
const COMPACT_CONTROL_WIDTH: f32 = 24.;
const VALUE_GAP: f32 = 2.;
const PROJECT_WIDTH: f32 = 124.;
const MODE_WIDTH: f32 = 46.;
const MODE_GROUP_WIDTH: f32 = 2. * MODE_WIDTH + VALUE_GAP + 6.; // 3px inset on each side
const YOLO_WIDTH: f32 = 24.;
const MODEL_WIDTH: f32 = 176.;
const THINKING_WIDTH: f32 = 84.;
const ROW_WIDTH: f32 = PROJECT_WIDTH + MODE_GROUP_WIDTH + 2. * YOLO_WIDTH + MODEL_WIDTH + THINKING_WIDTH + 5. * VALUE_GAP;
const CONTROL_COUNT: usize = SessionControl::ALL.len();

const MODES: [(SessionControl, ConversationMode, &str, &str); 2] = [
    (SessionControl::Build, ConversationMode::Build, "composer-build", "构建"),
    (SessionControl::Plan, ConversationMode::Plan, "composer-plan", "计划"),
];
const VALUES: [(SessionControl, &str, &str, f32); 2] = [
    (SessionControl::Model, "composer-model", "模型", MODEL_WIDTH),
    (SessionControl::Thinking, "composer-thinking", "思考等级", THINKING_WIDTH),
];

fn slot<T: Styled>(item: T, compact: f32, full: f32) -> T {
    // Share spare width between compact and full using only geometry. Below
    // the compact budget all action slots can shrink together without clipping off the last one.
    item.flex_basis(px(compact)).flex_grow(full - compact).flex_shrink_1()
        .min_w_0().max_w(px(full))
}

fn button_slot(button: Button, compact: f32, full: f32) -> Button {
    // Override the Button's flex item sizing and insets at its hitbox, so the
    // label participates only in its own layout.
    slot(button, compact, full).border_0().p(px(0.)).overflow_hidden()
}

#[derive(Default)]
pub(super) struct Feedback {
    transitions: [ScalarTransition; CONTROL_COUNT],
    levels: [f32; CONTROL_COUNT],
    targets: [f32; CONTROL_COUNT],
    keep_picker_entry: bool,
    lamp: ScalarTransition,
    lamp_level: Option<f32>,
    lamp_target: bool,
}

impl super::ChatView {
    /// Keep the Model/Thinking listeners in this render tree when window
    /// inactivity alone pauses the header. Effects still use the original gate.
    pub(crate) fn with_picker_entry<T>(&mut self, keep: bool, render: impl FnOnce(&mut Self) -> T) -> T {
        self.session_feedback.keep_picker_entry = keep;
        let rendered = render(self);
        self.session_feedback.keep_picker_entry = false;
        rendered
    }
}

impl Feedback {
    pub(super) fn aim(&mut self, control: SessionControl, hovered: bool, now: f64, immediate: bool) {
        let target = if hovered { 1. } else { 0. };
        let index = control.index();
        self.targets[index] = target;
        let transition = &mut self.transitions[index];
        if immediate {
            *transition = ScalarTransition::new(target);
        } else {
            transition.retarget(now, target, if hovered { 0.16 } else { 0.22 });
        }
    }

    pub(super) fn advance(&mut self, now: f64, immediate: bool, yolo: Option<bool>) -> (bool, bool) {
        let before = (self.levels, self.lamp_level);
        self.lamp_level = yolo.map(|on| {
            let target = if on { 1. } else { 0. };
            match self.lamp_level {
                None => self.lamp = ScalarTransition::new(target),
                Some(_) if immediate => self.lamp = ScalarTransition::new(target),
                Some(last) if self.lamp_target != on => {
                    self.lamp = ScalarTransition::new(last);
                    self.lamp.retarget(now, target, if on { 0.16 } else { 0.22 });
                }
                _ => {}
            }
            self.lamp_target = on;
            self.lamp.sample(now)
        });
        let mut moving = yolo.is_some() && self.lamp.active(now);
        for ((transition, level), target) in self.transitions.iter_mut().zip(&mut self.levels).zip(self.targets) {
            if immediate { *transition = ScalarTransition::new(target); }
            *level = transition.sample(now);
            moving |= transition.active(now);
        }
        (before != (self.levels, self.lamp_level), moving)
    }

    pub(super) fn retire(&mut self, control: SessionControl) {
        let index = control.index();
        self.transitions[index] = ScalarTransition::default();
        self.targets[index] = 0.;
        self.levels[index] = 0.;
    }

    pub(super) fn clear(&mut self) -> bool {
        let changed = self.levels != [0.; CONTROL_COUNT] || self.lamp_level.is_some();
        *self = Self::default();
        changed
    }
}

const YOLO_RADIUS: f32 = 4.;

fn yolo_indicator(selected: bool, glow: f32, hover: f32, lamps: Option<super::ChatFrameState>) -> impl IntoElement {
    use gpui::{Bounds, BoxShadow, Pixels, canvas, point, size};
    let red = rgb(0xff3029).blend(rgb(0xff7864).opacity(hover * 0.75));
    canvas(move |slot: Bounds<Pixels>, window, _| {
        let center = slot.center();
        if let Some(frame) = &lamps && glow > 0. && window.is_visible() && window.is_window_active() {
            let viewport = window.viewport_size();
            let clip = window.content_mask().bounds.intersect(&Bounds::new(point(px(0.), px(0.)), viewport));
            let lamp = UiLight {
                id: 12_670, center: [center.x.into(), center.y.into()],
                viewport: [viewport.width.into(), viewport.height.into()],
                color: [1., 0.025, 0.018], power: glow * (1. + hover * 0.35),
                shape: UiLightShape::Disc { radius: YOLO_RADIUS },
            };
            frame.borrow_mut().status_lights.extend(lamp.clipped_to([clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from)));
        }
        center
    }, move |_, center, window, _| {
        // The state stays legible even when the renderer's UI lights are off.
        let radius = px(YOLO_RADIUS);
        if glow > 0. {
            let disc = Bounds::centered_at(center, size(radius * 2., radius * 2.));
            window.paint_drop_shadows(disc, radius.into(), &[BoxShadow {
                color: rgb(0xff160c).opacity(glow * (0.72 + 0.22 * hover)).into(),
                offset: Default::default(), blur_radius: px(6.), spread_radius: px(1.), inset: false,
            }]);
        }
        let ring = rgb(0xbdbdbd).blend(rgb(0xffffff).opacity(hover));
        let (x, y) = (center.x.as_f32(), center.y.as_f32());
        let bezel = if selected { red } else { ring };
        super::chat_wave::circle(window, x, y, 8., rgb(0x080808).opacity(0.45), Some(bezel));
        let body = if selected { red.opacity(0.82 + 0.18 * glow) } else { ring.opacity(0.) };
        super::chat_wave::circle(window, x, y, YOLO_RADIUS, body, (!selected).then_some(ring));
        if selected {
            super::chat_wave::circle(window, x - 1., y - 1., 1.25, rgb(0xffd7d2), None);
        }
    }).size(px(20.))
}

fn subagent_icon(selected: bool, color: gpui::Rgba) -> impl IntoElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let center = bounds.center();
        let at = |x, y| point(center.x + px(x), center.y + px(y));
        let mut links = PathBuilder::stroke(px(1.5));
        for x in [-6., 6.] {
            links.move_to(at(0., -2.));
            links.line_to(at(0., 0.));
            links.line_to(at(x, 3.));
        }
        if let Ok(path) = links.build() { window.paint_path(path, color); }
        for (x, y, radius) in [(0., -5.5, 3.75), (-6., 5.5, 3.), (6., 5.5, 3.)] {
            let p = at(x, y);
            super::chat_wave::circle(window, p.x.as_f32(), p.y.as_f32(), radius,
                color.opacity(if selected { 1. } else { 0. }), Some(color));
        }
    }).size(px(20.)).flex_none()
}

pub(super) fn row(
    controls: &SessionControls, generations: &[u64; CONTROL_COUNT], feedback: &Feedback,
    active_picker: Option<SessionControl>, enabled: bool, forced: bool, immediate: bool,
    lamps: Option<super::ChatFrameState>,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
    hover: impl Fn(StatusAction, bool, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> Div {
    // Reserve the same budget for known, unknown and pending values. Leave the
    // remainder of the measured lane to the header's other content.
    let mark = NativePalette::TerracottaDark.selection_ink();
    let row = div().h_full().w(px(ROW_WIDTH)).max_w(relative(0.82)).min_w_0().flex_none()
        .flex().items_center().gap(px(VALUE_GAP)).overflow_hidden()
        .child(slot(div(), 0., PROJECT_WIDTH).truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(ink(forced, MUTED))
            .child(display(&controls.project).to_owned()))
        .child(slot(div(), MODE_GROUP_WIDTH, MODE_GROUP_WIDTH).flex().items_center().rounded_full().gap(px(VALUE_GAP)).p(px(3.))
            .when(forced, |group| group.p(px(2.)).border_1().border_color(ink(forced, FOREGROUND).opacity(0.8)))
            .children(MODES.map(|(control, mode, id, label)| {
                let enabled = enabled && controls.allows(control);
                let selected = controls.mode == Some(mode);
                let level = if enabled { feedback.levels[control.index()] } else { 0. };
                let generation = generations[control.index()];
                let accent = ink(forced, if mode == ConversationMode::Plan { mark } else { FOREGROUND });
                let color = if selected { accent } else { ink(forced, MUTED) };
                let fill = accent.opacity(if selected { 0.16 + 0.14 * level } else { 0.12 * level });
                let selected_contrast = forced && selected;
                let action = StatusAction::Session(control, generation);
                let hover = hover.clone();
                button_slot(button((id, generation).into(), action, enabled), MODE_WIDTH, MODE_WIDTH)
                    .h(px(26.)).rounded_full().text_size(px(14.))
                    .bg(if selected_contrast { rgb(0xffffff) } else { fill })
                    .text_color(if selected_contrast { rgb(0x000000) } else { color.blend(rgb(0xffffff).opacity(level)) })
                    .when(selected || (immediate && level > 0.), |b| b.font_weight(FontWeight::SEMIBOLD))
                    .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                    .aria_selected(selected)
                    .accessibility_label(if selected { format!("{label}模式（当前）") } else { format!("{label}模式") })
                    .child(div().w_full().min_w_0().truncate().text_center().child(label))
            })))
        .child({
            let selected = controls.yolo == Some(true);
            let control = SessionControl::Yolo;
            // The lamp indicates confirmed YOLO state even while a setter owns
            // the action slot. Hover and activation still require admission.
            let show_lamp = enabled && controls.yolo.is_some();
            let enabled = show_lamp && controls.allows(control);
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let target = if selected { 1. } else { 0. };
            let glow = if !show_lamp { 0. } else if immediate { target } else { feedback.lamp_level.unwrap_or(target) };
            let label = match controls.yolo { Some(true) => "YOLO 已开启", Some(false) => "YOLO 已关闭", None => "YOLO" };
            let hint = match (selected, enabled) {
                (true, true) => "YOLO 已开启 · 点击关闭",
                (false, true) => "YOLO 已关闭 · 点击开启",
                _ => label,
            };
            button_slot(button(("composer-yolo", generation).into(), action, enabled), YOLO_WIDTH, YOLO_WIDTH)
                .h(px(24.)).rounded_full()
                .flex().items_center().justify_center()
                .text_color(ink(forced, FOREGROUND))
                .when(immediate && level > 0., |b| b.font_weight(FontWeight::SEMIBOLD))
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .when(controls.yolo.is_some(), |b| b.aria_toggled(if selected { Toggled::True } else { Toggled::False }))
                .accessibility_label(label)
                .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.into(), forced)).into())
                .when(forced, |b| b.child(if selected { "●" } else { "○" }))
                .when(!forced, |b| b.child(yolo_indicator(selected, glow, level, lamps)))
        })
        .child({
            let control = SessionControl::Subagents;
            let selected = controls.subagents == Some(true);
            let enabled = enabled && controls.allows(control);
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let color = ink(forced, if selected { pion_native_dev::theme::SIGNAL_ORANGE } else { 0xbdbdbd })
                .blend(rgb(0xffffff).opacity(level * if selected { 0.4 } else { 1. }));
            let hint = match (controls.subagents, enabled) {
                (Some(true), true) => "关闭子代理并中止当前子任务，主对话继续",
                (Some(false), true) => "开启子代理 · 共享项目与权限，可能产生额外用量",
                (Some(true), _) => "子代理已开启",
                (Some(false), _) => "子代理已关闭 · 构建模式空闲时可开启",
                _ => "子代理 · 当前会话未就绪",
            };
            let hover = hover.clone();
            button_slot(button(("composer-subagents", generation).into(), action, enabled), YOLO_WIDTH, YOLO_WIDTH)
                .h(px(24.)).rounded_full().flex().items_center().justify_center()
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .when(controls.subagents.is_some(), |b| b.aria_toggled(if selected { Toggled::True } else { Toggled::False }))
                .accessibility_label(format!("子代理 · {hint}"))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.into(), forced)).into())
                .child(subagent_icon(selected, color.opacity(if forced || controls.subagents.is_some() { 1. } else { 0.55 })))
        })
        .children(VALUES.map(|(control, id, name, width)| {
            let enabled = enabled && controls.allows(control);
            let value = display(controls.value(control));
            let label: gpui::SharedString = format!("{name}：{value}").into();
            let compact = if control == SessionControl::Model { short_model(value) } else { value };
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let generation = generations[control.index()];
            let open = active_picker == Some(control);
            let color = ink(forced, if open { mark } else if controls.value(control).is_empty() { MUTED } else { FOREGROUND });
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let entry = enabled || feedback.keep_picker_entry && controls.allows(control);
            button_slot(button((id, generation).into(), action, entry), COMPACT_CONTROL_WIDTH, width)
                .h_full().justify_center().text_size(px(15.)).line_height(px(20.))
                .text_color(color.blend(rgb(0xffffff).opacity(level)))
                .aria_expanded(open)
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .accessibility_label(label.clone())
                .tooltip(move |_, cx| cx.new(|_| StatusHint(label.clone(), forced)).into())
                .child(div().w_full().min_w_0().flex().items_center().justify_center().gap(px(3.))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM)
                        .when(open || (immediate && level > 0.), |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(compact.to_owned()))
                    .child(div().flex_none().max_w(relative(0.18)).overflow_hidden()
                        .opacity(if forced { 1. } else { 0.62 + 0.38 * level })
                        .child(control_icon(px(12.), ControlIcon::ChevronDown))))
        }));
    #[cfg(all(test, target_os = "linux"))]
    let row = row.on_children_prepainted(|bounds, _, cx| {
        if let Some(probe) = cx.try_global::<PickerButtonBounds>() {
            probe.0.set(Some([bounds[4], bounds[5]]));
        }
    });
    row
}

#[cfg(all(test, target_os = "linux"))]
#[derive(Default)]
pub(crate) struct PickerButtonBounds(pub std::cell::Cell<Option<[gpui::Bounds<gpui::Pixels>; 2]>>);
#[cfg(all(test, target_os = "linux"))]
impl gpui::Global for PickerButtonBounds {}

fn short_model(label: &str) -> &str {
    let identity = crate::backend_models::model_identity(label);
    identity.split_once('/').map_or(identity, |(_, id)| id)
}

#[test]
fn yolo_lamp_follows_confirmed_state_and_reverses_at_displayed_brightness() {
    let mut feedback = Feedback::default();
    feedback.advance(0., false, Some(false));
    assert!(feedback.advance(0.1, false, Some(true)).1);
    feedback.advance(0.18, false, Some(true));
    let mid = feedback.lamp_level.unwrap();
    assert!(mid > 0. && mid < 1.);
    feedback.advance(0.20, false, Some(false));
    assert_eq!(feedback.lamp_level, Some(mid));
    assert!(!feedback.advance(0.5, false, Some(false)).1);
    assert_eq!(feedback.lamp_level, Some(0.));
    assert!(!feedback.advance(0.6, true, Some(true)).1);
    assert_eq!(feedback.lamp_level, Some(1.));
    feedback.advance(0.7, false, None);
    assert_eq!(feedback.lamp_level, None);
}

#[test]
fn compact_model_keeps_namespaced_ids() {
    assert_eq!(short_model("provider/family/model · transport"), "family/model");
    assert_eq!(short_model("local"), "local");
}

fn display(label: &str) -> &str {
    if label.is_empty() { "—" } else { label }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "session_status_controls/geometry_tests.rs"]
mod geometry_tests;
