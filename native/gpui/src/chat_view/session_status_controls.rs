//! Fixed status slots with local glass above the Composer replay.
use gpui::{Div, ElementId, FontWeight, Toggled, div, prelude::*, px, relative, rgb};
use gpui_base::Button;
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
use pion_native_dev::conversation_state::ConversationMode;
use pion_ui::animation::{ScalarTransition, SelectionFade};

use crate::backend_chat::SwitchPreview;
use crate::controls::{ControlIcon, StatusHint, control_icon, content_glass::floating};
use crate::p4_models::panel_style::{Projected, projected_icon};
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
pub(super) const ROW_WIDTH: f32 = PROJECT_WIDTH + MODE_GROUP_WIDTH + 2. * YOLO_WIDTH + MODEL_WIDTH + THINKING_WIDTH + 5. * VALUE_GAP;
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
    slot(button, compact, full).border_0().p(px(0.))
}

impl SessionControls {
    // Only paint reads the preview; session_request keeps the actual values.
    fn lit(&self, control: SessionControl) -> Option<bool> {
        use SessionControl::*;
        match (control, self.switch_preview) {
            (Yolo, Some(SwitchPreview::Yolo(on))) | (Subagents, Some(SwitchPreview::Subagents(on))) => Some(on),
            (Yolo, _) => self.yolo,
            (Subagents, Some(SwitchPreview::Plan(true))) => self.subagents.map(|_| false),
            (Subagents, _) => self.subagents,
            (Build | Plan, preview) => {
                let plan = if let Some(SwitchPreview::Plan(on)) = preview { on } else { self.mode? == ConversationMode::Plan };
                Some(plan == (control == Plan))
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Feedback {
    transitions: [ScalarTransition; CONTROL_COUNT],
    levels: [f32; CONTROL_COUNT],
    targets: [f32; CONTROL_COUNT],
    keep_picker_entry: bool,
    lights: [Option<SelectionFade>; CONTROL_COUNT],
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

    pub(super) fn advance(&mut self, now: f64, immediate: bool, hover: bool, controls: Option<&SessionControls>) -> (bool, bool) {
        let before = self.levels;
        let (mut changed, mut moving) = (false, false);
        for control in SessionControl::ALL {
            let i = control.index();
            if hover {
                if immediate { self.transitions[i] = ScalarTransition::new(self.targets[i]); }
                self.levels[i] = self.transitions[i].sample(now);
                moving |= self.transitions[i].active(now);
            } else { self.retire(control); }

            // Selection outlives hover and remains visible while the action slot is busy.
            let light = &mut self.lights[i];
            if let Some(on) = controls.and_then(|c| c.lit(control)) {
                let previous = light.as_ref().map(SelectionFade::displayed);
                let (value, active) = light.get_or_insert_default().advance(now, on, immediate || previous.is_none());
                changed |= previous != Some(value);
                moving |= active;
            } else { changed |= light.take().is_some(); }
        }
        (changed || before != self.levels, moving)
    }

    fn brightness(&self, control: SessionControl, selected: bool, immediate: bool) -> f32 {
        self.lights[control.index()].as_ref().filter(|_| !immediate)
            .map_or(if selected { 1. } else { 0. }, SelectionFade::displayed)
    }

    pub(super) fn retire(&mut self, control: SessionControl) {
        let index = control.index();
        self.transitions[index] = ScalarTransition::default();
        self.targets[index] = 0.;
        self.levels[index] = 0.;
    }

    pub(super) fn clear(&mut self) { *self = Self::default(); }
}

// The local Raised layer stays above Composer even under the topbar replay.
pub(super) fn face(button: Button, radius: f32, level: f32, permanent: bool, forced: bool, immediate: bool) -> Projected<Button> {
    let lift = if immediate { 0. } else { level };
    Projected(button.when(!forced && (permanent || lift > 0.), |b|
        b.relative().child(floating(radius, lift, true))))
}

const YOLO_RADIUS: f32 = 3.;

fn yolo_indicator(selected: bool, glow: f32, hover: f32, lamps: Option<super::ChatFrameState>) -> impl IntoElement {
    use gpui::{Bounds, BoxShadow, Pixels, canvas, point, size};
    let red = rgb(0xff3029).blend(rgb(0xff7864).opacity(hover * 0.75));
    canvas(move |slot: Bounds<Pixels>, window, _| {
        let center = projected_icon(slot).center();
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
        let ink = rgb(0xcac3ba).blend(rgb(0xffffff).opacity(hover)).blend(red.opacity(glow));
        let at = |x, y| point(center.x + px(x), center.y + px(y));
        let mut arc = gpui::PathBuilder::stroke(px(1.5));
        for start in [0., std::f32::consts::PI] {
            for i in 0..=16 {
                let a = start - 0.87 + i as f32 * 0.12;
                let p = at(9. * a.cos(), 9. * a.sin());
                if i == 0 { arc.move_to(p); } else { arc.line_to(p); }
            }
        }
        if let Ok(path) = arc.build() { window.paint_path(path, ink); }
        let mut bolt = gpui::PathBuilder::fill();
        bolt.add_polygon(&[at(2., -9.), at(-5., 1.), at(-0.8, 1.), at(-2., 9.),
            at(5., -1.), at(0.8, -1.)], true);
        if let Ok(path) = bolt.build() {
            window.paint_path(path, if selected { rgb(0xffe0bd) } else { ink });
        }
    }).size(px(20.)).flex_none()
}

pub(super) fn queue_icon(color: gpui::Rgba) -> impl IntoElement {
    use gpui::{bounds, canvas, fill, point, size};
    canvas(|_, _, _| (), move |slot, _, window, _| {
        let b = projected_icon(slot);
        let sx = b.size.width / 21.;
        let sy = b.size.height / 15.;
        for (i, width) in [15., 11., 7.].into_iter().enumerate() {
            let y = b.top() + sy * (6. * i as f32);
            let dot = bounds(point(b.left(), y), size(sx * 3., sy * 3.));
            let line = bounds(point(b.left() + sx * 6., y + sy * 0.5), size(sx * width, sy * 2.));
            window.paint_quad(fill(dot, color).corner_radii(sy * 1.5));
            window.paint_quad(fill(line, color).corner_radii(sy));
        }
    }).w(px(21.)).h(px(15.)).flex_none()
}

fn subagent_icon(glow: f32, color: gpui::Rgba) -> impl IntoElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = projected_icon(bounds);
        let at = |x: f32, y: f32| point(b.left() + b.size.width * (x / 20.), b.top() + b.size.height * (y / 20.));
        // Three small isometric cells, with a solid crown when enabled.
        let mut edges = PathBuilder::stroke(px(1.35));
        let mut tops = PathBuilder::fill();
        for (x, y) in [(10., 5.), (5., 14.), (15., 14.)] {
            let top = [at(x, y - 4.2), at(x + 3.8, y - 2.), at(x, y), at(x - 3.8, y - 2.)];
            tops.add_polygon(&top, true);
            edges.add_polygon(&[top[0], top[1], at(x + 3.8, y + 2.), at(x, y + 4.2),
                at(x - 3.8, y + 2.), top[3]], true);
            edges.move_to(top[3]);
            edges.line_to(top[2]);
            edges.line_to(top[1]);
            edges.move_to(top[2]);
            edges.line_to(at(x, y + 4.2));
        }
        if glow > 0. && let Ok(path) = tops.build() { window.paint_path(path, color.opacity(glow)); }
        if let Ok(path) = edges.build() { window.paint_path(path, color); }
    }).size(px(20.)).flex_none()
}

pub(super) fn row(
    controls: &SessionControls, generations: &[u64; CONTROL_COUNT], feedback: &Feedback,
    active_picker: Option<SessionControl>, enabled: bool, forced: bool, immediate: bool,
    lamps: Option<super::ChatFrameState>,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
    hover: impl Fn(StatusAction, bool, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> Div {
    // Reserve the same budget for known, unknown and pending values.
    let mark = NativePalette::DivisionDark.selection_ink();
    let row = div().h_full().w(px(ROW_WIDTH)).max_w(relative(0.82)).min_w_0().flex_none()
        .flex().items_center().gap(px(VALUE_GAP)).overflow_hidden()
        .child({
            let control = SessionControl::Project;
            let enabled = enabled && controls.allows(control);
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let (title, label) = match controls.bot_name.as_deref() {
                Some(name) => (name, format!("智能体配置 · {name}")),
                None => (project_name(&controls.project), format!("选择项目 · {}", controls.project)),
            };
            let label: gpui::SharedString = label.into();
            button_slot(button(("composer-project", generation).into(), action, enabled), COMPACT_CONTROL_WIDTH, PROJECT_WIDTH)
                .h(px(26.)).rounded_full().text_size(px(14.)).font_weight(FontWeight::MEDIUM)
                .when(forced, |b| b.relative().child(div().absolute().inset_0().rounded_full().border_1().border_color(rgb(0xffffff))))
                .text_color(ink(forced, FOREGROUND).blend(rgb(0xffffff).opacity(level)))
                .when(immediate && level > 0., |b| b.underline())
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .accessibility_label(label.clone())
                .tooltip(move |_, cx| cx.new(|_| StatusHint(label.clone(), forced)).into())
                .map(|b| face(b, 13., level, true, forced, immediate))
                .child(div().min_w_0().w_full().px(px(6.)).text_center().truncate().child(title.to_owned()))
        })
        .child(slot(div(), MODE_GROUP_WIDTH, MODE_GROUP_WIDTH).flex().items_center().rounded_full().gap(px(VALUE_GAP)).p(px(3.))
            .when(forced, |group| group.p(px(2.)).border_1().border_color(ink(forced, FOREGROUND).opacity(0.8)))
            .children(MODES.map(|(control, mode, id, label)| {
                let enabled = enabled && controls.allows(control);
                let selected = controls.lit(control) == Some(true);
                let level = if enabled { feedback.levels[control.index()] } else { 0. };
                let generation = generations[control.index()];
                let glow = feedback.brightness(control, selected, immediate);
                let color = ink(forced, MUTED).blend(ink(forced, mark).opacity(glow));
                let selected_contrast = forced && selected;
                let action = StatusAction::Session(control, generation);
                let hover = hover.clone();
                button_slot(button((id, generation).into(), action, enabled), MODE_WIDTH, MODE_WIDTH)
                    .h(px(26.)).rounded_full().text_size(px(14.))
                    .when(selected_contrast, |b| b.bg(rgb(0xffffff)))
                    .text_color(if selected_contrast { rgb(0x000000) } else { color.blend(rgb(0xffffff).opacity(level)) })
                    .when(selected || (immediate && level > 0.), |b| b.font_weight(FontWeight::SEMIBOLD))
                    .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                    .aria_selected(selected)
                    .accessibility_label(if selected && controls.mode == Some(mode) { format!("{label}模式（当前）") } else { format!("{label}模式") })
                    .map(|b| face(b, 13., level, true, forced, immediate))
                    .child(div().w_full().min_w_0().truncate().text_center().child(label))
            })))
        .child({
            let control = SessionControl::Yolo;
            let selected = controls.lit(control) == Some(true);
            let show_lamp = enabled && controls.yolo.is_some();
            let enabled = show_lamp && controls.allows(control);
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let glow = if show_lamp { feedback.brightness(control, selected, immediate) } else { 0. };
            let label = match controls.yolo {
                _ if matches!(controls.switch_preview, Some(SwitchPreview::Yolo(_))) => "YOLO",
                Some(true) => "YOLO 已开启", Some(false) => "YOLO 已关闭", None => "YOLO",
            };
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
                .map(|b| face(b, 12., level, false, forced, immediate))
                .when(forced, |b| b.child(if selected { "●" } else { "○" }))
                .when(!forced, |b| b.child(yolo_indicator(selected, glow, level, lamps)))
        })
        .child({
            let control = SessionControl::Subagents;
            let selected = controls.lit(control) == Some(true);
            let glow = feedback.brightness(control, selected, immediate);
            let enabled = enabled && controls.allows(control);
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let color = ink(forced, 0xbdbdbd).blend(ink(forced, pion_native_dev::theme::SIGNAL_ORANGE).opacity(glow))
                .blend(rgb(0xffffff).opacity(level * (1. - 0.6 * glow)));
            let hint = match (controls.subagents, enabled) {
                (Some(on), _) if on != selected => "子代理",
                (Some(true), true) => "关闭子代理并中止当前子任务，主对话继续",
                (Some(false), true) => "开启子代理 · 共享项目与权限，可能产生额外用量",
                (Some(true), _) => "子代理已开启",
                (Some(false), _) => "子代理已关闭 · 构建模式下可开启",
                _ => "子代理 · 当前会话未就绪",
            };
            let hover = hover.clone();
            button_slot(button(("composer-subagents", generation).into(), action, enabled), YOLO_WIDTH, YOLO_WIDTH)
                .h(px(24.)).rounded_full().flex().items_center().justify_center()
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .when(controls.subagents.is_some(), |b| b.aria_toggled(if selected { Toggled::True } else { Toggled::False }))
                .accessibility_label(format!("子代理 · {hint}"))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.into(), forced)).into())
                .map(|b| face(b, 12., level, false, forced, immediate))
                .child(subagent_icon(glow, color.opacity(if forced || controls.subagents.is_some() { 1. } else { 0.55 })))
        })
        .children(VALUES.map(|(control, id, name, width)| {
            let enabled = enabled && controls.allows(control);
            let value = controls.value(control);
            let value = if control == SessionControl::Model { value } else { display(value) };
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
                .h(px(26.)).rounded_full().justify_center().text_size(px(15.)).line_height(px(20.))
                .when(forced, |b| b.relative().child(div().absolute().inset_0().rounded_full().border_1().border_color(rgb(0xffffff))))
                .text_color(color.blend(rgb(0xffffff).opacity(level)))
                .aria_expanded(open)
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .accessibility_label(label.clone())
                .tooltip(move |_, cx| cx.new(|_| StatusHint(label.clone(), forced)).into())
                .map(|b| face(b, 13., level, true, forced, immediate))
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

fn project_name(cwd: &str) -> &str {
    std::path::Path::new(cwd).file_name().and_then(|name| name.to_str()).unwrap_or_else(|| display(cwd))
}

#[test]
fn project_slot_shows_only_the_directory_name() {
    assert_eq!(project_name("/work/示例/"), "示例");
    assert_eq!(project_name("/"), "/");
    assert_eq!(project_name(""), "—");
}

fn short_model(label: &str) -> &str {
    let identity = crate::backend_models::model_identity(label);
    identity.split_once('/').map_or(identity, |(_, id)| id)
}

#[test]
fn switch_preview_fades_before_ack_and_reverses_from_the_displayed_brightness() {
    for (control, target) in [
        (SessionControl::Yolo, SwitchPreview::Yolo(true)),
        (SessionControl::Subagents, SwitchPreview::Subagents(true)),
        (SessionControl::Plan, SwitchPreview::Plan(true)),
    ] {
        let mut feedback = Feedback::default();
        let mut controls = SessionControls { mode: Some(ConversationMode::Build), yolo: Some(false),
            subagents: Some(false), ..Default::default() };
        feedback.advance(0., false, true, Some(&controls));
        controls.switch_preview = Some(target);
        assert!(feedback.advance(0.1, false, true, Some(&controls)).1);
        feedback.advance(0.18, false, false, Some(&controls));
        let mid = feedback.brightness(control, true, false);
        assert!((mid - 0.5).abs() < 1e-6);
        controls.switch_preview = None;
        feedback.advance(0.20, false, false, Some(&controls));
        assert_eq!(feedback.brightness(control, false, false), mid);
        assert!(!feedback.advance(0.5, false, false, Some(&controls)).1);
        assert_eq!(feedback.brightness(control, false, false), 0.);
        controls.switch_preview = Some(target);
        assert!(!feedback.advance(0.6, true, true, Some(&controls)).1);
        assert_eq!(feedback.brightness(control, true, false), 1.);
        feedback.advance(0.7, false, true, None);
        assert!(feedback.lights[control.index()].is_none());
    }
}

#[test]
fn switch_preview_keeps_the_curve_on_success_and_drops_it_on_reselection() {
    let mut chat = super::ChatView::default();
    chat.set_route(false, "a");
    let off = SessionControls { revision: 1, yolo: Some(false), can_yolo: true, ..Default::default() };
    let brightness = |chat: &super::ChatView| chat.session_feedback.brightness(SessionControl::Yolo, false, false);
    chat.set_session_controls("a", off.clone());
    chat.advance_session_feedback(0., false, false);
    chat.set_session_controls("a", SessionControls {
        switch_preview: Some(SwitchPreview::Yolo(true)), can_yolo: false, ..off.clone()
    });
    chat.advance_session_feedback(0.1, false, false);
    chat.advance_session_feedback(0.18, false, false);
    assert!((brightness(&chat) - 0.5).abs() < 1e-6);
    chat.set_session_controls("a", SessionControls { yolo: Some(true), ..off.clone() });
    chat.advance_session_feedback(0.22, false, false);
    assert!(brightness(&chat) > 0.5 && brightness(&chat) < 1.);
    assert!(!chat.advance_session_feedback(0.27, false, false).1);
    assert_eq!(brightness(&chat), 1.);
    chat.set_session_controls("a", SessionControls { revision: 3, ..off });
    assert!(!chat.advance_session_feedback(0.28, false, false).1);
    assert_eq!(brightness(&chat), 0.);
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
mod geometry_tests;
