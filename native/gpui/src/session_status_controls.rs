//! Inline values on the existing Composer glass; no separate surface.
use gpui::{Div, ElementId, FontWeight, div, prelude::*, px, relative, rgb};
use gpui_base::Button;
use pion_native_dev::conversation_state::ConversationMode;
use pion_ui::animation::ScalarTransition;

use super::{ACCENT, FOREGROUND, MUTED, SessionControl, SessionControls, StatusAction, ink};

const CONTROL_MIN_WIDTH: f32 = 24.;
const VALUE_GAP: f32 = 2.;
const MODE_WIDTH: f32 = 46.;
const MODE_GROUP_WIDTH: f32 = 2. * MODE_WIDTH + 8.; // gap, two insets and two borders
pub(super) const MIN_ROW_WIDTH: f32 = MODE_GROUP_WIDTH + 2. * CONTROL_MIN_WIDTH + 3. * VALUE_GAP;
const CONTROL_COUNT: usize = 4;

const MODES: [(SessionControl, ConversationMode, &str, &str); 2] = [
    (SessionControl::Build, ConversationMode::Build, "composer-build", "构建"),
    (SessionControl::Plan, ConversationMode::Plan, "composer-plan", "计划"),
];
const VALUES: [(SessionControl, &str, &str, f32); 2] = [
    (SessionControl::Model, "composer-model", "模型", 176.),
    (SessionControl::Thinking, "composer-thinking", "思考等级", 84.),
];

fn feedback_index(control: SessionControl) -> usize {
    match control {
        SessionControl::Build => 0,
        SessionControl::Plan => 1,
        SessionControl::Model => 2,
        SessionControl::Thinking => 3,
    }
}

#[derive(Default)]
pub(super) struct Feedback {
    transitions: [ScalarTransition; CONTROL_COUNT],
    levels: [f32; CONTROL_COUNT],
    targets: [f32; CONTROL_COUNT],
}

impl Feedback {
    pub(super) fn aim(&mut self, control: SessionControl, hovered: bool, now: f64, immediate: bool) {
        let target = if hovered { 1. } else { 0. };
        let index = feedback_index(control);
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

    pub(super) fn clear(&mut self) -> bool {
        let changed = self.levels != [0.; CONTROL_COUNT];
        *self = Self::default();
        changed
    }
}

pub(super) fn row(
    controls: &SessionControls, generation: u64, feedback: &Feedback,
    enabled: bool, forced: bool, immediate: bool,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
    hover: impl Fn(StatusAction, bool, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> Div {
    // Let the project and long labels yield before losing any action's hit area.
    div().h_full().w(px(124. + MODE_GROUP_WIDTH + 176. + 84. + 3. * VALUE_GAP))
        .max_w(relative(0.72)).min_w(px(MIN_ROW_WIDTH)).flex_shrink_1().flex().items_center()
        .gap(px(VALUE_GAP)).overflow_hidden()
        .child(div().w(px(124.)).min_w_0().truncate().text_color(ink(forced, MUTED))
            .child(display(&controls.project).to_owned()))
        .child(div().flex().flex_none().items_center().rounded_full().border_1()
            .border_color(ink(forced, FOREGROUND).opacity(if forced { 0.8 } else { 0.24 }))
            .gap(px(2.)).p(px(2.))
            .children(MODES.map(|(control, mode, id, label)| {
                let enabled = enabled && controls.allows(control);
                let selected = controls.mode == Some(mode);
                let level = if enabled { feedback.levels[feedback_index(control)] } else { 0. };
                let accent = ink(forced, if mode == ConversationMode::Plan { ACCENT } else { FOREGROUND });
                let color = if selected { accent } else { ink(forced, MUTED) };
                let fill = accent.opacity(if selected { 0.23 + 0.12 * level } else { 0.12 * level });
                let selected_contrast = forced && selected;
                let action = StatusAction::Session(control, generation);
                let hover = hover.clone();
                button((id, generation).into(), action, enabled)
                    .w(px(MODE_WIDTH)).h(px(24.)).flex_none().rounded_full()
                    .bg(if selected_contrast { rgb(0xffffff) } else { fill })
                    .text_color(if selected_contrast { rgb(0x000000) } else { color.blend(rgb(0xffffff).opacity(level)) })
                    .when(selected || (immediate && level > 0.), |b| b.font_weight(FontWeight::SEMIBOLD))
                    .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                    .aria_selected(selected)
                    .accessibility_label(if selected { format!("{label}模式（当前）") } else { format!("{label}模式") })
                    .child(label)
            })))
        .children(VALUES.map(|(control, id, name, width)| {
            let enabled = enabled && controls.allows(control);
            let value = display(controls.value(control));
            let level = if enabled { feedback.levels[feedback_index(control)] } else { 0. };
            let color = ink(forced, if enabled { FOREGROUND } else { MUTED });
            let action = StatusAction::Session(control, generation);
            let hover = hover.clone();
            button((id, generation).into(), action, enabled)
                .w(px(width)).min_w(px(CONTROL_MIN_WIDTH)).flex_shrink_1().h_full().overflow_hidden().justify_start().gap(px(2.))
                .text_color(color.blend(rgb(0xffffff).opacity(level)))
                .when(immediate && level > 0., |b| b.font_weight(FontWeight::SEMIBOLD))
                .when(enabled, |b| b.on_hover(move |over, window, cx| hover(action, *over, window, cx)))
                .accessibility_label(format!("{name}：{value}"))
                .child(div().min_w_0().truncate().child(value.to_owned()))
                .when(enabled, |b| b.child(div().flex_none().child("⌄")))
        }))
}

fn display(label: &str) -> &str {
    if label.is_empty() { "—" } else { label }
}
