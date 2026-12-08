//! Inline values on the existing Composer glass; no separate surface.
use gpui::{Div, ElementId, FontWeight, Toggled, div, prelude::*, px, relative, rgb};
use gpui_base::{Button, Tooltip};
use pion_native_dev::conversation_state::ConversationMode;
use pion_ui::animation::ScalarTransition;

use super::{ACCENT, FOREGROUND, MUTED, SessionControl, SessionControls, StatusAction, ink};

const COMPACT_CONTROL_WIDTH: f32 = 24.;
const VALUE_GAP: f32 = 2.;
const PROJECT_WIDTH: f32 = 124.;
const MODE_WIDTH: f32 = 46.;
const MODE_GROUP_WIDTH: f32 = 2. * MODE_WIDTH + VALUE_GAP + 6.; // 3px inset on each side
const YOLO_WIDTH: f32 = 24.;
const MODEL_WIDTH: f32 = 176.;
const THINKING_WIDTH: f32 = 84.;
const ROW_WIDTH: f32 = PROJECT_WIDTH + MODE_GROUP_WIDTH + YOLO_WIDTH + MODEL_WIDTH + THINKING_WIDTH + 4. * VALUE_GAP;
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


// GPUI's hover callback needs an entity; the popup itself is the shared Tooltip.
struct YoloHint(&'static str, bool);
impl gpui::Render for YoloHint {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        Tooltip::new("composer-yolo-tooltip").rounded(px(4.)).px(px(8.)).py(px(4.))
            .bg(if self.1 { rgb(0x000000) } else { rgb(0x242321) })
            .text_color(ink(self.1, FOREGROUND)).text_size(px(12.)).child(self.0)
    }
}

#[derive(Default)]
pub(super) struct Feedback {
    transitions: [ScalarTransition; CONTROL_COUNT],
    levels: [f32; CONTROL_COUNT],
    targets: [f32; CONTROL_COUNT],
    keep_picker_entry: bool,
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

    pub(super) fn advance(&mut self, now: f64, immediate: bool) -> (bool, bool) {
        let before = self.levels;
        let mut moving = false;
        for ((transition, level), target) in self.transitions.iter_mut().zip(&mut self.levels).zip(self.targets) {
            if immediate { *transition = ScalarTransition::new(target); }
            *level = transition.sample(now);
            moving |= transition.active(now);
        }
        (before != self.levels, moving)
    }

    pub(super) fn retire(&mut self, control: SessionControl) {
        let index = control.index();
        self.transitions[index] = ScalarTransition::default();
        self.targets[index] = 0.;
        self.levels[index] = 0.;
    }

    pub(super) fn clear(&mut self) -> bool {
        let changed = self.levels != [0.; CONTROL_COUNT];
        *self = Self::default();
        changed
    }
}

pub(super) fn row(
    controls: &SessionControls, generations: &[u64; CONTROL_COUNT], feedback: &Feedback,
    enabled: bool, forced: bool, immediate: bool,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
    hover: impl Fn(StatusAction, bool, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> Div {
    // Reserve the same budget for known, unknown and pending values. Leave the
    // remainder of the measured lane to the header's other content.
    let row = div().h_full().w(px(ROW_WIDTH)).max_w(relative(0.72)).min_w_0().flex_none()
        .flex().items_center().gap(px(VALUE_GAP)).overflow_hidden()
        .child(slot(div(), 0., PROJECT_WIDTH).truncate().text_color(ink(forced, MUTED))
            .child(display(&controls.project).to_owned()))
        .child(slot(div(), MODE_GROUP_WIDTH, MODE_GROUP_WIDTH).flex().items_center().rounded_full().gap(px(VALUE_GAP)).p(px(3.))
            .when(forced, |group| group.p(px(2.)).border_1().border_color(ink(forced, FOREGROUND).opacity(0.8)))
            .children(MODES.map(|(control, mode, id, label)| {
                let enabled = enabled && controls.allows(control);
                let selected = controls.mode == Some(mode);
                let level = if enabled { feedback.levels[control.index()] } else { 0. };
                let generation = generations[control.index()];
                let accent = ink(forced, if mode == ConversationMode::Plan { ACCENT } else { FOREGROUND });
                let color = if selected { accent } else { ink(forced, MUTED) };
                let fill = accent.opacity(if selected { 0.23 + 0.12 * level } else { 0.12 * level });
                let selected_contrast = forced && selected;
                let action = StatusAction::Session(control, generation);
                let hover = hover.clone();
                button_slot(button((id, generation).into(), action, enabled), MODE_WIDTH, MODE_WIDTH)
                    .h(px(24.)).rounded_full()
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
            let enabled = enabled && controls.allows(control) && controls.yolo.is_some();
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let generation = generations[control.index()];
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let color = ink(forced, if selected { ACCENT } else { MUTED });
            let label = match controls.yolo { Some(true) => "YOLO 已开启", Some(false) => "YOLO 已关闭", None => "YOLO" };
            let hint = match (selected, enabled) {
                (true, true) => "YOLO 已开启 · 点击关闭",
                (false, true) => "YOLO 已关闭 · 点击开启",
                _ => label,
            };
            button_slot(button(("composer-yolo", generation).into(), action, enabled), YOLO_WIDTH, YOLO_WIDTH)
                .h(px(24.)).rounded_full()
                .text_color(color.blend(rgb(0xffffff).opacity(level)))
                .when(immediate && level > 0., |b| b.font_weight(FontWeight::SEMIBOLD))
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .when(controls.yolo.is_some(), |b| b.aria_toggled(if selected { Toggled::True } else { Toggled::False }))
                .accessibility_label(label)
                .tooltip(move |_, cx| cx.new(|_| YoloHint(hint, forced)).into())
                .child(if selected { "●" } else { "○" })
        })
        .children(VALUES.map(|(control, id, name, width)| {
            let enabled = enabled && controls.allows(control);
            let value = display(controls.value(control));
            let level = if enabled { feedback.levels[control.index()] } else { 0. };
            let generation = generations[control.index()];
            let color = ink(forced, if controls.value(control).is_empty() { MUTED } else { FOREGROUND });
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            let entry = enabled || feedback.keep_picker_entry && controls.allows(control);
            button_slot(button((id, generation).into(), action, entry), COMPACT_CONTROL_WIDTH, width)
                .h_full().justify_start()
                .text_color(color.blend(rgb(0xffffff).opacity(level)))
                .when(immediate && level > 0., |b| b.font_weight(FontWeight::SEMIBOLD))
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .accessibility_label(format!("{name}：{value}"))
                .child(div().w_full().min_w_0().truncate().child(value.to_owned()))
        }));
    #[cfg(all(test, target_os = "linux"))]
    let row = row.on_children_prepainted(|bounds, _, cx| {
        if let Some(probe) = cx.try_global::<PickerButtonBounds>() {
            probe.0.set(Some([bounds[3], bounds[4]]));
        }
    });
    row
}

#[cfg(all(test, target_os = "linux"))]
#[derive(Default)]
pub(crate) struct PickerButtonBounds(pub std::cell::Cell<Option<[gpui::Bounds<gpui::Pixels>; 2]>>);
#[cfg(all(test, target_os = "linux"))]
impl gpui::Global for PickerButtonBounds {}

fn display(label: &str) -> &str {
    if label.is_empty() { "—" } else { label }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "session_status_controls/geometry_tests.rs"]
mod geometry_tests;
